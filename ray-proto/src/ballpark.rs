// What the page shows of the space a pilot knows: the mirror (mirror.rs) flown on ahead of the last tick for the frames
// between ticks, with no new orders (nobody's next order is known yet). When a tick brings one, the ship it turned is
// shown at first where the guess had it, and the difference fades out instead of snapping. Every other ship's guess was
// the truth to the bit.
use crate::detmath::{exp, max, min};
use crate::mirror::{MShip, Mirror};
use crate::motion::{add, desired_velocity, fly_substep, len, scale, step_ship, sub, Id, Mode, Rules, Target, V3, STEP, SUBSTEPS, TICK};
use crate::protocol::{time_of, View};
use std::collections::HashMap;

const BLEND: f64 = 0.35; // seconds to fade a correction
const SNAP: f64 = 2000.0; // corrections bigger than this (metres) are jumps: no blending
const AHEAD: usize = 30; // substeps the frames may run ahead of the last tick (the clock stops 2 s after it anyway)

// copies of the ships as they are at the last tick, flown on n substeps (the asteroids and celestials stand still)
struct Ahead {
    ships: Vec<MShip>,
    index: HashMap<Id, usize>,
    n: usize,
}

/// A ship as this frame shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub id: Id,
    pub pos: V3,
    pub vel: V3,
}

pub struct Ballpark {
    pub m: Mirror,
    // the page's clock (ms) when the last tick came
    local: f64,
    ahead: Option<Ahead>,
    // a correction fading: what the guess was off by, and the world time it began
    err: HashMap<Id, (V3, f64)>,
    /// this frame's ships (update), in the mirror's order
    pub shown: Vec<Shown>,
}

fn fade(at: f64, t: f64) -> f64 { exp(-(t - at) / BLEND) }

impl Ballpark {
    pub fn new(rules: Rules) -> Ballpark { Ballpark { m: Mirror::new(rules), local: 0.0, ahead: None, err: HashMap::new(), shown: Vec::new() } }

    /// world time now: the last tick's time plus what passed since it came (capped: a stalled server stops the clock)
    pub fn now(&self, ms: f64) -> f64 { self.m.time + min(2.0, max(0.0, (ms - self.local) / 1000.0)) }
    pub fn clear(&mut self) {
        self.m.clear();
        self.ahead = None;
        self.shown.clear();
    }

    fn start(&self) -> Ahead {
        let ships = self.m.ships.clone();
        let index = ships.iter().enumerate().map(|(i, s)| (s.craft.id, i)).collect();
        Ahead { ships, index, n: 0 }
    }
    fn fly(&self, a: &mut Ahead, t: f64) {
        let m = &self.m;
        fly_substep(&mut a.ships, &a.index, t, &m.rules, &|id| m.other(id), &m.solids);
    }

    /// a tick's view, come at the page's ms
    pub fn apply(&mut self, tick: u64, view: &View, ms: f64) {
        let time = time_of(tick);
        // where the frames had every ship at the new tick's time: the flight from the last tick with no news, and what
        // was still fading
        let mut shown: HashMap<Id, V3> = HashMap::new();
        if self.m.ready && !view.reset && time == self.m.time + TICK {
            let mut a = self.start();
            for i in 0..SUBSTEPS { self.fly(&mut a, self.m.time + i as f64 * STEP); }
            for s in &a.ships {
                let p = match self.err.get(&s.craft.id) {
                    Some(&(e, at)) => add(s.craft.pos, scale(e, fade(at, time))),
                    None => s.craft.pos,
                };
                shown.insert(s.craft.id, p);
            }
        }
        self.m.apply(tick, view);
        self.local = ms;
        self.ahead = None;
        self.err.clear();
        for s in &self.m.ships {
            let Some(&p) = shown.get(&s.craft.id) else { continue };
            let d = sub(p, s.craft.pos);
            let n = len(d);
            if n > 1e-3 && n < SNAP { self.err.insert(s.craft.id, (d, time)); }
        }
    }

    /// the ships for a frame at the page's ms: whole substeps ahead of the last tick, then the part of one. Returns the
    /// world time shown.
    pub fn update(&mut self, ms: f64) -> f64 {
        let t = self.now(ms);
        let mut a = self.ahead.take().unwrap_or_else(|| self.start());
        while a.n < AHEAD && self.m.time + (a.n + 1) as f64 * STEP <= t + 1e-9 {
            let t0 = self.m.time + a.n as f64 * STEP;
            self.fly(&mut a, t0);
            a.n += 1;
        }
        let t1 = self.m.time + a.n as f64 * STEP;
        let dt = max(0.0, min(STEP, t - t1));
        let vds: Vec<V3> = {
            let (ships, index, m) = (&a.ships, &a.index, &self.m);
            let resolve = |id: Id| -> Option<Target> {
                match index.get(&id) {
                    Some(&i) => Some(ships[i].craft.target()),
                    None => m.other(id),
                }
            };
            ships.iter().map(|s| if s.craft.nav.mode == Mode::Warp { [0.0; 3] } else { desired_velocity(&s.craft, &m.rules, &resolve) }).collect()
        };
        self.shown.clear();
        for (i, s) in a.ships.iter().enumerate() {
            let mut c = s.craft.clone();
            if dt > 0.0 { step_ship(&mut c, dt, t1, vds[i]); }
            let k = self.err.get(&c.id).map(|&(_, at)| fade(at, t));
            if k.is_some_and(|k| k < 0.01) { self.err.remove(&c.id); }
            let pos = match (self.err.get(&c.id), k) {
                (Some(&(e, _)), Some(k)) => add(c.pos, scale(e, k)),
                _ => c.pos,
            };
            self.shown.push(Shown { id: c.id, pos, vel: c.vel });
        }
        self.ahead = Some(a);
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{Craft, Nav};
    use crate::protocol::{Entity, Motion, Turn};

    fn rules() -> Rules { Rules::new(300e3, 2e5, 0.75, 5.0, 100e3, 1.0, 2500.0) }
    fn ship(id: Id, pos: V3, nav: Nav) -> Entity {
        Entity::Ship { name: format!("s{id}"), hull: "hull.x".into(), radius: 50.0, mass: 1.3e6, look: id, motion: Motion { id, pos, vel: [0.0; 3], vmax: 200.0, tau: 2.0, nav }, fx: vec![], hp: crate::protocol::HP_FULL }
    }

    #[test]
    fn the_frames_between_ticks_run_on_to_where_the_next_tick_puts_the_ships() {
        let mut b = Ballpark::new(rules());
        let goto = |p: V3| Nav { point: Some(p), ..Nav::new(Mode::Goto) };
        b.apply(10, &View { reset: true, add: vec![ship(1, [0.0; 3], goto([50e3, 0.0, 0.0])), ship(2, [5e3, 0.0, 0.0], Nav::ranged(Mode::Orbit, 1, 3000.0))], ..View::default() }, 0.0);
        // half a tick on: shown between where they were and where they will be
        let t = b.update(500.0);
        assert_eq!(t, 10.5);
        let half = b.shown.clone();
        // a whole tick on, as the page shows it; then the tick itself, with no news: the same places to the bit
        b.update(1000.0);
        let at_one = b.shown.clone();
        b.apply(11, &View::default(), 1000.0);
        for (s, m) in at_one.iter().zip(&b.m.ships) {
            assert_eq!(s.pos, m.craft.pos, "ship {}: the guess was the truth", s.id);
            assert_eq!(s.vel, m.craft.vel);
        }
        assert!(half[0].pos[0] > 0.0 && half[0].pos[0] < at_one[0].pos[0]);
        assert_eq!(b.update(1000.0), 11.0);
        // a stalled server: the clock stops 2 s after the last tick
        assert_eq!(b.update(60_000.0), 13.0);
    }

    #[test]
    fn a_new_order_shows_the_ship_where_the_guess_had_it_and_the_difference_fades() {
        let mut b = Ballpark::new(rules());
        b.apply(1, &View { reset: true, add: vec![ship(1, [0.0; 3], Nav { point: Some([50e3, 0.0, 0.0]), ..Nav::new(Mode::Goto) })], ..View::default() }, 0.0);
        b.update(1000.0);
        let guess = b.shown[0].pos;
        // the order turned at the tick's start: the ship is elsewhere than the frames had it
        let turn = Turn { id: 1, at: 0, nav: Some(Nav { point: Some([0.0, 50e3, 0.0]), ..Nav::new(Mode::Goto) }), vmax: None, tau: None };
        b.apply(2, &View { mv: vec![turn], ..View::default() }, 1000.0);
        let truth = b.m.ships[0].craft.pos;
        assert_ne!(guess, truth);
        b.update(1000.0);
        let shown = b.shown[0].pos;
        assert!(len(sub(shown, guess)) < 1e-6, "first where the guess had it");
        b.update(1000.0 + 3000.0 * BLEND);
        b.apply(3, &View::default(), 2000.0);
        b.update(2000.0 + 3000.0);
        let c: &Craft = &b.m.ships[0].craft;
        assert!(len(sub(b.shown[0].pos, c.pos)) < 1.0 || b.err.is_empty(), "faded out");
    }
}
