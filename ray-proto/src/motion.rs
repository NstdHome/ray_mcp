// How ships move. The server steps it on ticks (authoritative), and every client repeats the same steps bit for bit
// (mirror.rs): the server tells a ship's state once, then only what changes it — an order, a warp begun, its top speed —
// and the client counts the rest itself, as the server does.
//
// Bit for bit: nothing here takes std's exp, hypot or trigonometry (each platform has its own) — detmath.rs instead; and
// a substep (fly_substep) first takes every ship's ordered velocity from where all of them are, then moves them all, so
// the order the ships come in does not matter.
//
// Units: metres, m/s, seconds of world time. Positions are doubles: a system is ~1e12 m across and a double still
// resolves a millimetre there; the renderer subtracts the camera before anything becomes float32.
//
// The model follows EVE: speed follows the ordered velocity exponentially with time constant tau
// (v(t) = vd + (v0 - vd)·e^(-t/τ)); within one step vd is constant, so the step is integrated exactly.
//
// Bodies take room (collide): a ship is a sphere of its radius and mass, an asteroid, a station, a planet, the star — a
// sphere nothing moves (Solid). After every substep's move the spheres that overlap are parted: their speeds towards each
// other turn back (BOUNCE of it, shared by mass — a light ship bounces off a heavy one), and PUSH of the overlap is undone
// (two ships put on one point — undocked together — come apart over a few substeps instead of jumping). A ship in warp
// flies through everything. The pairs are parted in the order of their ids, so it is the same to the bit on every side,
// whatever the order of the ships.
use crate::detmath::{self, exp, hypot3, log, max, min};
use serde::de::{self, SeqAccess, Visitor};
use serde::ser::SerializeTuple;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;

/// An entity's id on the wire and in the world: celestials, ships and asteroids share one space of numbers.
pub type Id = u32;
pub type V3 = [f64; 3];

pub const TICK: f64 = 1.0; // world seconds per tick: commands, module cycles and snapshots happen on ticks
pub const SUBSTEPS: usize = 10; // physics steps inside a tick
pub const STEP: f64 = TICK / SUBSTEPS as f64;
pub const AU: f64 = 149597870700.0;
pub const BOUNCE: f64 = 0.5; // two bodies that touch part with this share of the speed they met at
pub const PUSH: f64 = 0.3; // the share of an overlap undone a pass, PASSES passes a substep…
pub const PASSES: usize = 3;
pub const PUSH_MAX: f64 = 100.0; // …but no more than this a substep, m (a ship deep in a rock grown back comes out in a second)

/// The rules of flight: content (the setting "rules", content.rs), in use on both sides.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub grid: f64,       // a ship sees other ships and asteroids within this distance, m
    pub warp_min: f64,   // nothing closer than this can be warped to, m
    pub warp_align: f64, // warp starts at this share of top speed…
    pub warp_cos: f64,   // …heading within warpCone degrees of the exit point (its cosine)
    pub warp_exit: f64,  // m/s: a warp drops out at this speed (or half the top speed, if lower)
    pub warp_brake: f64, // a warp slows down at this share of the rate it sped up at
    pub approach: f64,   // "approach" stops this far from the target's surface, m
}

/// The setting «rules»'s keys, in Rules::new's order.
pub const RULE_KEYS: [&str; 7] = ["grid", "warpMin", "warpAlign", "warpCone", "warpExit", "warpBrake", "approach"];

impl Rules {
    /// from the setting «rules» read by key (a number missing — 0): the server's content, a client's HELLO
    pub fn from_setting(n: impl Fn(&str) -> Option<f64>) -> Rules {
        let r = |k: &str| n(k).unwrap_or(0.0);
        Rules::new(r(RULE_KEYS[0]), r(RULE_KEYS[1]), r(RULE_KEYS[2]), r(RULE_KEYS[3]), r(RULE_KEYS[4]), r(RULE_KEYS[5]), r(RULE_KEYS[6]))
    }
    /// from the setting's numbers (warp_cone in degrees)
    pub fn new(grid: f64, warp_min: f64, warp_align: f64, warp_cone: f64, warp_exit: f64, warp_brake: f64, approach: f64) -> Rules {
        Rules { grid, warp_min, warp_align, warp_cos: detmath::cos(warp_cone * std::f64::consts::PI / 180.0), warp_exit, warp_brake, approach }
    }
}

// GOTO flies to a point in space (picked on the tactical plane and raised or lowered off it) and stops there
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Mode {
    Stop = 0,
    Align = 1,
    Approach = 2,
    Orbit = 3,
    Keep = 4,
    Warp = 5,
    Goto = 6,
}

impl Mode {
    pub fn from_u8(m: u8) -> Option<Mode> {
        Some(match m {
            0 => Mode::Stop,
            1 => Mode::Align,
            2 => Mode::Approach,
            3 => Mode::Orbit,
            4 => Mode::Keep,
            5 => Mode::Warp,
            6 => Mode::Goto,
            _ => return None,
        })
    }
}

impl Serialize for Mode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_u8(*self as u8) }
}
impl<'de> Deserialize<'de> for Mode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Mode, D::Error> {
        let m = u8::deserialize(d)?;
        Mode::from_u8(m).ok_or_else(|| de::Error::custom(format!("bad nav mode {m}")))
    }
}

// ---- vectors: plain [x, y, z] arrays ----
#[inline] pub fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
#[inline] pub fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
#[inline] pub fn scale(a: V3, k: f64) -> V3 { [a[0] * k, a[1] * k, a[2] * k] }
#[inline] pub fn dot(a: V3, b: V3) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
#[inline] pub fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
#[inline] pub fn len(a: V3) -> f64 { hypot3(a[0], a[1], a[2]) }
#[inline] pub fn dist(a: V3, b: V3) -> f64 { hypot3(a[0] - b[0], a[1] - b[1], a[2] - b[2]) }
#[inline] pub fn norm(a: V3) -> V3 { let l = len(a); if l > 0.0 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0; 3] } }
#[inline] pub fn lerp(a: V3, b: V3, t: f64) -> V3 { [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t] }
#[inline] fn clamp(x: f64, a: f64, b: f64) -> f64 { max(a, min(b, x)) }
// JS's (x || 0): NaN and ±0 are nothing
#[inline] pub fn or0(x: f64) -> f64 { if x.is_nan() || x == 0.0 { 0.0 } else { x } }

/// What an order can point at: its place and radius (a ship, an asteroid, a celestial).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub pos: V3,
    pub radius: f64,
}

// distance between surfaces, the one the overview shows and ranges are measured in
pub fn surface(a: V3, ar: f64, b: V3, br: f64) -> f64 { max(0.0, dist(a, b) - or0(ar) - or0(br)) }

/// A warp as EVE flies it (warp_plan): the closed-form plan both sides fly by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WarpPlan {
    pub from: V3,
    pub to: V3,
    pub dir: V3,
    pub t0: f64,
    pub k: f64,
    pub j: f64,
    #[serde(rename = "vW")]
    pub v_w: f64,
    pub v0: f64,
    pub vp: f64,
    #[serde(rename = "vEnd")]
    pub v_end: f64,
    pub tau: f64,
    #[serde(rename = "D")]
    pub d: f64,
    #[serde(rename = "Da")]
    pub da: f64,
    #[serde(rename = "Dc")]
    pub dc: f64,
    #[serde(rename = "Ta")]
    pub ta: f64,
    #[serde(rename = "Tc")]
    pub tc: f64,
    pub dur: f64,
}

/// A nav order: mode, target id, range (orbit / keep at range), dir (align to a direction), point (goto), speed
/// (fraction of top), warp (the plan, in warp).
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    pub mode: Mode,
    pub target: Option<Id>,
    pub range: f64,
    pub dir: Option<V3>,
    pub point: Option<V3>,
    pub speed: f64,
    pub warp: Option<Box<WarpPlan>>,
}

impl Default for Nav {
    fn default() -> Nav { Nav::new(Mode::Stop) }
}

impl Nav {
    pub fn new(mode: Mode) -> Nav { Nav { mode, target: None, range: 0.0, dir: None, point: None, speed: 1.0, warp: None } }
    pub fn at(mode: Mode, target: Id) -> Nav { Nav { target: Some(target), ..Nav::new(mode) } }
    pub fn ranged(mode: Mode, target: Id, range: f64) -> Nav { Nav { target: Some(target), range, ..Nav::new(mode) } }
}

// The nav on the wire: in binary a flags byte says what is there (most orders are a mode, a target and a range); for
// people and JS (human-readable) the order as an object with every field.
#[derive(Serialize, Deserialize)]
struct NavObj {
    mode: Mode,
    target: Option<Id>,
    range: f64,
    dir: Option<V3>,
    point: Option<V3>,
    speed: f64,
    warp: Option<Box<WarpPlan>>,
}

impl Serialize for Nav {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            return NavObj { mode: self.mode, target: self.target, range: self.range, dir: self.dir, point: self.point, speed: self.speed, warp: self.warp.clone() }
                .serialize(s);
        }
        let mut f = 0u8;
        if self.target.is_some() { f |= 1; }
        if self.range.to_bits() != 0 { f |= 2; }
        if self.dir.is_some() { f |= 4; }
        if self.point.is_some() { f |= 8; }
        if self.speed.to_bits() != 1f64.to_bits() { f |= 16; }
        if self.warp.is_some() { f |= 32; }
        let n = 2 + (f.count_ones() as usize);
        let mut t = s.serialize_tuple(n)?;
        t.serialize_element(&self.mode)?;
        t.serialize_element(&f)?;
        if let Some(x) = self.target { t.serialize_element(&x)?; }
        if f & 2 != 0 { t.serialize_element(&self.range)?; }
        if let Some(x) = &self.dir { t.serialize_element(x)?; }
        if let Some(x) = &self.point { t.serialize_element(x)?; }
        if f & 16 != 0 { t.serialize_element(&self.speed)?; }
        if let Some(x) = &self.warp { t.serialize_element(x)?; }
        t.end()
    }
}

struct NavVisitor;
impl<'de> Visitor<'de> for NavVisitor {
    type Value = Nav;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a nav order") }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Nav, A::Error> {
        let miss = || de::Error::custom("nav cut short");
        let mode: Mode = a.next_element()?.ok_or_else(miss)?;
        let f: u8 = a.next_element()?.ok_or_else(miss)?;
        let mut n = Nav::new(mode);
        if f & 1 != 0 { n.target = Some(a.next_element()?.ok_or_else(miss)?); }
        if f & 2 != 0 { n.range = a.next_element()?.ok_or_else(miss)?; }
        if f & 4 != 0 { n.dir = Some(a.next_element()?.ok_or_else(miss)?); }
        if f & 8 != 0 { n.point = Some(a.next_element()?.ok_or_else(miss)?); }
        if f & 16 != 0 { n.speed = a.next_element()?.ok_or_else(miss)?; }
        if f & 32 != 0 { n.warp = Some(a.next_element()?.ok_or_else(miss)?); }
        Ok(n)
    }
}

impl<'de> Deserialize<'de> for Nav {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Nav, D::Error> {
        if d.is_human_readable() {
            let o = NavObj::deserialize(d)?;
            return Ok(Nav { mode: o.mode, target: o.target, range: o.range, dir: o.dir, point: o.point, speed: o.speed, warp: o.warp });
        }
        d.deserialize_tuple(8, NavVisitor)
    }
}

/// A ship as the flight sees it: the same on the server and in every client's mirror. Its mass (kg) is what a bump
/// shares by.
#[derive(Clone, Debug, PartialEq)]
pub struct Craft {
    pub id: Id,
    pub pos: V3,
    pub vel: V3,
    pub radius: f64,
    pub mass: f64,
    pub vmax: f64,
    pub tau: f64,
    pub nav: Nav,
}

impl Craft {
    pub fn target(&self) -> Target { Target { pos: self.pos, radius: self.radius } }
}

/// What holds a Craft: the server's ship, the mirror's.
pub trait HasCraft {
    fn craft(&self) -> &Craft;
    fn craft_mut(&mut self) -> &mut Craft;
}
impl HasCraft for Craft {
    fn craft(&self) -> &Craft { self }
    fn craft_mut(&mut self) -> &mut Craft { self }
}

// The velocity the ship is ordered to have. resolve(id) → the target's place and radius, or None when it is gone.
pub fn desired_velocity(ship: &Craft, rules: &Rules, resolve: &dyn Fn(Id) -> Option<Target>) -> V3 {
    let nav = &ship.nav;
    let vmax = ship.vmax * nav.speed;
    match nav.mode {
        Mode::Align => {
            let mut dir = nav.dir;
            if let Some(id) = nav.target {
                match resolve(id) {
                    None => return [0.0; 3],
                    Some(t) => dir = Some(norm(sub(t.pos, ship.pos))),
                }
            }
            match dir {
                Some(d) => scale(d, vmax),
                None => [0.0; 3],
            }
        }
        Mode::Goto | Mode::Approach | Mode::Keep => {
            let t = if nav.mode == Mode::Goto {
                nav.point.map(|p| Target { pos: p, radius: -ship.radius })
            } else {
                nav.target.and_then(resolve)
            };
            let Some(t) = t else { return [0.0; 3] };
            let rel = sub(t.pos, ship.pos);
            let d = len(rel);
            if d < 1e-6 { return [0.0; 3]; }
            let want = match nav.mode {
                Mode::Approach => rules.approach,
                Mode::Goto => 0.0,
                _ => nav.range,
            };
            let gap = d - or0(t.radius) - ship.radius - want;
            // speed in proportion to the gap with gain 1/(4τ): the quickest way in that never overshoots (critical damping)
            let mut v = clamp(gap / (4.0 * ship.tau), -vmax, vmax);
            if nav.mode != Mode::Keep && v < 0.0 { v = 0.0; } // approach and goto never back off
            scale(rel, v / d)
        }
        Mode::Orbit => {
            let Some(t) = nav.target.and_then(resolve) else { return [0.0; 3] };
            let rel = sub(ship.pos, t.pos);
            let d = len(rel);
            let n = if d > 1e-6 { scale(rel, 1.0 / d) } else { [1.0, 0.0, 0.0] };
            let err = d - (nav.range + or0(t.radius) + ship.radius);
            let vr = clamp(-err / (4.0 * ship.tau), -vmax, vmax);
            // keep circling in the plane the ship already moves in; from rest, a flat orbit around the system's up
            let mut tan = sub(ship.vel, scale(n, dot(ship.vel, n)));
            if len(tan) < 1.0 { tan = cross([0.0, 1.0, 0.0], n); }
            if len(tan) < 1e-9 { tan = cross([1.0, 0.0, 0.0], n); }
            tan = norm(tan);
            add(scale(n, vr), scale(tan, max(0.0, vmax * vmax - vr * vr).sqrt()))
        }
        Mode::Stop | Mode::Warp => [0.0; 3],
    }
}

/// The hull's numbers a warp plan takes, and the ship's own.
#[derive(Clone, Copy, Debug)]
pub struct WarpDrive {
    pub speed: f64, // AU/s: the hull's warpSpeed
    pub accel: f64, // 1/s: the hull's warpAccel
    pub v0: f64,    // the ship's speed now
    pub vmax: f64,
    pub tau: f64,
}

// A warp as EVE flies it, along the straight line to the exit point, with the hull's own numbers:
//   speeding up — the speed grows as e^(k·t) from the ship's own speed (k — the hull's warpAccel, 1/s);
//   cruising    — at the hull's warp speed (AU/s): on a long warp most of the time, so the time grows with the distance;
//   slowing     — the speed falls as e^(−j·t), j = k · warpBrake, down to the exit speed: the far end comes up slowly;
//   coasting    — the ship drops out of warp and its own inertia (τ) carries it the last v·τ metres onto the exit point.
// A short warp never reaches the warp speed: its peak is the speed at which the speeding up and the slowing down meet.
// In either exponential phase the distance covered is (the change of speed) / (the rate): the plan is closed-form.
pub fn warp_plan(from: V3, to: V3, t0: f64, w: WarpDrive, rules: &Rules) -> WarpPlan {
    let k = w.accel;
    let j = k * rules.warp_brake;
    let v_w = w.speed * AU;
    let vs = max(w.v0, 1.0);
    let v_end = min(rules.warp_exit, w.vmax / 2.0);
    let dir = norm(sub(to, from));
    let d = max(0.0, dist(from, to) - v_end * w.tau);
    let mut vp = v_w;
    if (v_w - vs) / k + (v_w - v_end) / j > d {
        vp = (d + vs / k + v_end / j) / (1.0 / k + 1.0 / j);
    }
    vp = max(max(vp, vs), v_end);
    let da = (vp - vs) / k;
    let dc = max(0.0, d - da - (vp - v_end) / j);
    let ta = log(vp / vs) / k;
    let tc = dc / vp;
    let td = log(vp / v_end) / j;
    WarpPlan { from, to, dir, t0, k, j, v_w, v0: vs, vp, v_end, tau: w.tau, d, da, dc, ta, tc, dur: ta + tc + td }
}

// where a warping ship is at world time t and how fast it goes (after the end: coasting onto the exit point)
pub fn warp_at(w: &WarpPlan, t: f64) -> (V3, V3) {
    let u = max(0.0, t - w.t0);
    let (s, v);
    if u < w.ta {
        v = w.v0 * exp(w.k * u);
        s = (v - w.v0) / w.k;
    } else if u < w.ta + w.tc {
        v = w.vp;
        s = w.da + w.vp * (u - w.ta);
    } else if u < w.dur {
        v = w.vp * exp(-w.j * (u - w.ta - w.tc));
        s = w.da + w.dc + (w.vp - v) / w.j;
    } else {
        let e = exp(-(u - w.dur) / w.tau);
        v = w.v_end * e;
        s = w.d + w.v_end * w.tau * (1.0 - e);
    }
    (add(w.from, scale(w.dir, s)), scale(w.dir, v))
}

// One step of dt seconds starting at world time `now`. Changes pos, vel and, when a warp ends, nav. Returns true on the
// step a warp lands (the ship still coasts a few hundred metres, under a stop order). vd — the ordered velocity (the
// caller takes it beforehand: fly_substep), None for a ship in warp.
pub fn step_ship(s: &mut Craft, dt: f64, now: f64, vd: V3) -> bool {
    if s.nav.mode == Mode::Warp {
        let t = now + dt;
        let (end, (p, v)) = {
            let w = s.nav.warp.as_ref().expect("a warp without its plan");
            (w.t0 + w.dur, warp_at(w, t))
        };
        s.pos = p;
        s.vel = v;
        if t >= end {
            s.nav = Nav::default();
            return true;
        }
        return false;
    }
    let k = exp(-dt / s.tau);
    let c = s.tau * (1.0 - k);
    for i in 0..3 {
        let dv = s.vel[i] - vd[i];
        s.pos[i] += vd[i] * dt + dv * c;
        s.vel[i] = vd[i] + dv * k;
    }
    false
}

/// One step of a ship that is not in warp, its ordered velocity taken here.
pub fn step_alone(s: &mut Craft, dt: f64, now: f64, rules: &Rules, resolve: &dyn Fn(Id) -> Option<Target>) -> bool {
    let vd = if s.nav.mode == Mode::Warp { [0.0; 3] } else { desired_velocity(s, rules, resolve) };
    step_ship(s, dt, now, vd)
}

/// What a ship does not fly through and does not move: an asteroid, a station, a planet, the star (a celestial without
/// a radius — a belt's warp-in point — is no body).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    pub id: Id,
    pub pos: V3,
    pub radius: f64,
}

/// What a substep did besides moving the ships: the ships whose warp landed (their places in `ships`), and the touches
/// (the two ids, the smaller first; a ship's with a ship or a solid) — a client that did not know one of the two flew
/// the other otherwise, and the server tells it that ship anew.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flown {
    pub ended: Vec<usize>,
    pub touches: Vec<(Id, Id)>,
}

// One substep of the flight of many ships, from world time t: every ship's ordered velocity from where they all are
// at t, then every ship moves STEP, then the bodies that overlap are parted (collide). The same on the server and on
// every client, whatever the order of `ships`. index — a ship's place in `ships` by its id; other — what is not a ship
// (asteroids, celestials); solids — the bodies among them.
pub fn fly_substep<S: HasCraft>(ships: &mut [S], index: &HashMap<Id, usize>, t: f64, rules: &Rules, other: &dyn Fn(Id) -> Option<Target>, solids: &[Solid]) -> Flown {
    let vds: Vec<V3> = {
        let ships = &*ships;
        let resolve = |id: Id| match index.get(&id) {
            Some(&i) => Some(ships[i].craft().target()),
            None => other(id),
        };
        ships.iter().map(|s| if s.craft().nav.mode == Mode::Warp { [0.0; 3] } else { desired_velocity(s.craft(), rules, &resolve) }).collect()
    };
    let mut ended = Vec::new();
    for (i, s) in ships.iter_mut().enumerate() {
        if step_ship(s.craft_mut(), STEP, t, vds[i]) { ended.push(i); }
    }
    let touches = collide(ships, solids);
    Flown { ended, touches }
}

// a body in the sweep: a ship (its place in `ships`) or a solid (its place in `solids`)
#[derive(Clone, Copy)]
enum Body {
    Ship(usize),
    Solid(usize),
}

// The bodies that overlap, parted. Which ones overlap: a sweep along x (the bodies by where they begin on it; two can
// touch only if their spans on x meet), then the distance — all from where the substep's move left them. Then the pairs
// are parted one by one in the order of their ids, each from where the pairs before it left the two (a stack of ships
// comes apart in a few substeps) — the same to the bit whatever the order of `ships` and `solids`. Returns the touches,
// in that order.
pub fn collide<S: HasCraft>(ships: &mut [S], solids: &[Solid]) -> Vec<(Id, Id)> {
    struct Span {
        lo: f64,
        hi: f64,
        id: Id,
        b: Body,
    }
    let mut spans: Vec<Span> = Vec::with_capacity(ships.len() + solids.len());
    for (i, s) in ships.iter().enumerate() {
        let c = s.craft();
        if c.nav.mode == Mode::Warp { continue; }
        spans.push(Span { lo: c.pos[0] - c.radius, hi: c.pos[0] + c.radius, id: c.id, b: Body::Ship(i) });
    }
    if spans.is_empty() { return Vec::new(); }
    for (k, s) in solids.iter().enumerate() { spans.push(Span { lo: s.pos[0] - s.radius, hi: s.pos[0] + s.radius, id: s.id, b: Body::Solid(k) }); }
    spans.sort_by(|a, b| a.lo.total_cmp(&b.lo).then(a.id.cmp(&b.id)));
    let body = |b: Body| body_of(ships, solids, b);
    let mut pairs: Vec<(Id, Id, Body, Body)> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for (k, s) in spans.iter().enumerate() {
        open.retain(|&o| spans[o].hi >= s.lo);
        for &o in &open {
            let a = &spans[o];
            if matches!((a.b, s.b), (Body::Solid(_), Body::Solid(_))) { continue; }
            let (pa, ra, ..) = body(a.b);
            let (pb, rb, ..) = body(s.b);
            if dist(pa, pb) < ra + rb { pairs.push(if a.id < s.id { (a.id, s.id, a.b, s.b) } else { (s.id, a.id, s.b, a.b) }); }
        }
        open.push(k);
    }
    if pairs.is_empty() { return Vec::new(); }
    pairs.sort_by_key(|p| (p.0, p.1));
    // pair by pair in the order of the ids, each from where the pairs before it left the two; PASSES times over (a ship
    // pushed out of one overlap into another is pushed again)
    for _ in 0..PASSES {
        part(ships, solids, &pairs);
    }
    pairs.into_iter().map(|(a, b, ..)| (a, b)).collect()
}

fn part<S: HasCraft>(ships: &mut [S], solids: &[Solid], pairs: &[(Id, Id, Body, Body)]) {
    for &(ida, idb, a, b) in pairs {
        let (pa, ra, va, wa) = body_of(ships, solids, a);
        let (pb, rb, vb, wb) = body_of(ships, solids, b);
        let w = wa + wb;
        if w <= 0.0 { continue; }
        let rel = sub(pb, pa);
        let d = len(rel);
        let n = if d > 1e-9 { scale(rel, 1.0 / d) } else { apart(ida, idb) };
        let vn = dot(sub(vb, va), n);
        let j = if vn < 0.0 { -(1.0 + BOUNCE) * vn / w } else { 0.0 };
        let c = max(0.0, min(PUSH * (ra + rb - d), PUSH_MAX / PASSES as f64)) / w;
        if c <= 0.0 && j == 0.0 { continue; }
        if let Body::Ship(i) = a {
            let s = ships[i].craft_mut();
            s.vel = sub(s.vel, scale(n, j * wa));
            s.pos = sub(s.pos, scale(n, c * wa));
        }
        if let Body::Ship(i) = b {
            let s = ships[i].craft_mut();
            s.vel = add(s.vel, scale(n, j * wb));
            s.pos = add(s.pos, scale(n, c * wb));
        }
    }
}

// (place, radius, velocity, inverse mass) of a body as it is now
fn body_of<S: HasCraft>(ships: &[S], solids: &[Solid], b: Body) -> (V3, f64, V3, f64) {
    match b {
        Body::Ship(i) => {
            let c = ships[i].craft();
            (c.pos, c.radius, c.vel, if c.mass > 0.0 { 1.0 / c.mass } else { 0.0 })
        }
        Body::Solid(k) => (solids[k].pos, solids[k].radius, [0.0; 3], 0.0),
    }
}

// Two put on one point part along a direction of their own, by their ids: the twelve corners of an icosahedron, so
// ships undocked together scatter all round instead of lining up.
fn apart(a: Id, b: Id) -> V3 {
    const G: f64 = 1.618033988749895;
    const DIRS: [V3; 12] = [[0.0, 1.0, G], [0.0, -1.0, G], [0.0, 1.0, -G], [0.0, -1.0, -G], [1.0, G, 0.0], [-1.0, G, 0.0], [1.0, -G, 0.0], [-1.0, -G, 0.0], [G, 0.0, 1.0], [-G, 0.0, 1.0], [G, 0.0, -1.0], [-G, 0.0, -1.0]];
    norm(DIRS[((a as u64 * 7 + b as u64 * 13) % 12) as usize])
}

// A ship's place and speed as one 32-bit number (FNV-1a over the id's decimal digits and the bits): the server and a
// client compare the sums (XOR) of all the ships a pilot knows to see they still agree. A zero's sign is not counted.
pub fn motion_hash(id: Id, pos: V3, vel: V3) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for c in id.to_string().bytes() { h = (h ^ c as u32).wrapping_mul(0x0100_0193); }
    for v in [pos, vel] {
        for x in v {
            let b = (if x == 0.0 { 0.0f64 } else { x }).to_bits();
            h = (h ^ b as u32).wrapping_mul(0x0100_0193);
            h = (h ^ (b >> 32) as u32).wrapping_mul(0x0100_0193);
        }
    }
    h
}
pub fn craft_hash(c: &Craft) -> u32 { motion_hash(c.id, c.pos, c.vel) }

// ready to jump: fast enough and heading at the exit point
pub fn aligned_for_warp(s: &Craft, point: V3, rules: &Rules) -> bool {
    let v = len(s.vel);
    if v < rules.warp_align * s.vmax - 1e-6 { return false; }
    dot(s.vel, norm(sub(point, s.pos))) / v >= rules.warp_cos
}

/// The kinds of celestials (and what else a warp can go to).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Star,
    Planet,
    Station,
    Belt,
    Ship,
    Asteroid,
    /// a gate to another system
    Gate,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Star => "star",
            Kind::Planet => "planet",
            Kind::Station => "station",
            Kind::Belt => "belt",
            Kind::Ship => "ship",
            Kind::Asteroid => "asteroid",
            Kind::Gate => "gate",
        }
    }
}

// how far above its surface a warp to a celestial drops out, m: a star's — 3 of its radii (from 4 radii off its centre
// it is ~29° across), a planet's — one radius (it fills ~60° of the sky); a station, a belt, a ship — right at it
pub fn warp_in(kind: Kind, radius: f64) -> f64 {
    (match kind {
        Kind::Star => 3.0,
        Kind::Planet => 1.0,
        _ => 0.0,
    }) * or0(radius)
}
// where a warp to a target ends: `distance` metres short of its warp-in point, on the side the ship comes from
pub fn warp_exit(from: V3, pos: V3, kind: Kind, radius: f64, distance: f64) -> V3 {
    let dir = norm(sub(pos, from));
    let back = or0(radius) + warp_in(kind, radius) + distance;
    sub(pos, scale(dir, back))
}
