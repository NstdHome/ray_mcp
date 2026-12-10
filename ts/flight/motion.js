// How ships move. Shared: the server steps it on ticks (authoritative), and every client repeats the same steps bit for
// bit (shared/mirror.js): the server tells a ship's state once, then only what changes it — an order, a warp begun, its
// top speed — and the client counts the rest itself, as the server does.
//
// Bit for bit: nothing here takes Math.exp, Math.hypot or the trigonometry on the way of a ship (each JS engine has its
// own) — shared/detmath.js instead; and a substep (flySubstep) first takes every ship's ordered velocity from where
// all of them are, then moves them all, so the order the ships come in does not matter.
//
// Units: metres, m/s, seconds of world time. Positions are doubles: a system is ~1e12 m across and a double still
// resolves a millimetre there; the renderer subtracts the camera before anything becomes float32.
//
// The model follows EVE: speed follows the ordered velocity exponentially with time constant tau
// (v(t) = vd + (v0 - vd)·e^(-t/τ)); within one step vd is constant, so the step is integrated exactly.
import { exp, hypot3 } from './detmath.js';

export const TICK = 1;            // world seconds per tick: commands, module cycles and snapshots happen on ticks
export const SUBSTEPS = 10;       // physics steps inside a tick
export const STEP = TICK / SUBSTEPS;
export const AU = 149597870700;

// The rules of flight are content (the setting "rules", shared/content.js): setRules puts them in use, and every
// module that imports them sees the new values. Nothing here until then.
export let GRID = 0;              // a ship sees other ships and asteroids within this distance, m
export let WARP_MIN = 0;          // nothing closer than this can be warped to, m
export let WARP_ALIGN = 0;        // warp starts at this share of top speed…
export let WARP_COS = 1;          // …heading within warpCone degrees of the exit point (its cosine)
export let WARP_EXIT = 0;         // m/s: a warp drops out at this speed (or half the top speed, if lower)
export let WARP_BRAKE = 0;        // a warp slows down at this share of the rate it sped up at
export let APPROACH_RANGE = 0;    // "approach" stops this far from the target's surface, m
export function setRules(r) {
  GRID = r.grid; WARP_MIN = r.warpMin; WARP_ALIGN = r.warpAlign; WARP_COS = Math.cos(r.warpCone * Math.PI / 180);
  WARP_EXIT = r.warpExit; WARP_BRAKE = r.warpBrake; APPROACH_RANGE = r.approach;
}

// GOTO flies to a point in space (picked on the tactical plane and raised or lowered off it) and stops there
export const Nav = { STOP: 0, ALIGN: 1, APPROACH: 2, ORBIT: 3, KEEP: 4, WARP: 5, GOTO: 6 };
export const NAV_NAMES = ['Стоп', 'Разгон', 'Сближение', 'Орбита', 'Дистанция', 'Варп', 'Курс'];

// ---- vectors: plain [x, y, z] arrays ----
export const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
export const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
export const scale = (a, k) => [a[0] * k, a[1] * k, a[2] * k];
export const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
export const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
export const len = a => hypot3(a[0], a[1], a[2]);
export const dist = (a, b) => hypot3(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
export const norm = a => { const l = len(a); return l > 0 ? [a[0] / l, a[1] / l, a[2] / l] : [0, 0, 0]; };
export const lerp = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
const clamp = (x, a, b) => Math.max(a, Math.min(b, x));

// distance between surfaces, the one the overview shows and ranges are measured in
export const surface = (a, b) => Math.max(0, dist(a.pos, b.pos) - (a.radius || 0) - (b.radius || 0));

// a nav order: mode, target id, range (orbit / keep at range), dir (align to a direction), point (goto),
// speed (fraction of top)
export function newNav(mode = Nav.STOP, extra = {}) {
  return { mode, target: null, range: 0, dir: null, point: null, speed: 1, warp: null, ...extra };
}

// The velocity the ship is ordered to have. resolve(id) → { pos, radius } of the target, or null when it is gone.
export function desiredVelocity(ship, resolve) {
  const nav = ship.nav, vmax = ship.vmax * (nav.speed ?? 1);
  switch (nav.mode) {
    case Nav.ALIGN: {
      let dir = nav.dir;
      if (nav.target != null) { const t = resolve(nav.target); if (!t) return [0, 0, 0]; dir = norm(sub(t.pos, ship.pos)); }
      return dir ? scale(dir, vmax) : [0, 0, 0];
    }
    case Nav.GOTO: case Nav.APPROACH: case Nav.KEEP: {
      const t = nav.mode === Nav.GOTO ? (nav.point && { pos: nav.point, radius: -ship.radius }) : resolve(nav.target);
      if (!t) return [0, 0, 0];
      const rel = sub(t.pos, ship.pos), d = len(rel); if (d < 1e-6) return [0, 0, 0];
      const want = nav.mode === Nav.APPROACH ? APPROACH_RANGE : nav.mode === Nav.GOTO ? 0 : nav.range;
      const gap = d - (t.radius || 0) - ship.radius - want;
      // speed in proportion to the gap with gain 1/(4τ): the quickest way in that never overshoots (critical damping)
      let v = clamp(gap / (4 * ship.tau), -vmax, vmax);
      if (nav.mode !== Nav.KEEP && v < 0) v = 0;  // approach and goto never back off
      return scale(rel, v / d);
    }
    case Nav.ORBIT: {
      const t = resolve(nav.target); if (!t) return [0, 0, 0];
      const rel = sub(ship.pos, t.pos), d = len(rel), n = d > 1e-6 ? scale(rel, 1 / d) : [1, 0, 0];
      const err = d - (nav.range + (t.radius || 0) + ship.radius);
      const vr = clamp(-err / (4 * ship.tau), -vmax, vmax);
      // keep circling in the plane the ship already moves in; from rest, a flat orbit around the system's up
      let tan = sub(ship.vel, scale(n, dot(ship.vel, n)));
      if (len(tan) < 1) tan = cross([0, 1, 0], n);
      if (len(tan) < 1e-9) tan = cross([1, 0, 0], n);
      tan = norm(tan);
      return add(scale(n, vr), scale(tan, Math.sqrt(Math.max(0, vmax * vmax - vr * vr))));
    }
  }
  return [0, 0, 0];
}

// A warp as EVE flies it, along the straight line to the exit point, with the hull's own numbers (catalog.js):
//   speeding up — the speed grows as e^(k·t) from the ship's own speed (k — the hull's warpAccel, 1/s);
//   cruising    — at the hull's warp speed (warpSpeed, AU/s): on a long warp most of the time, so the time grows with
//                 the distance — D / warpSpeed and a few seconds for getting going and slowing down;
//   slowing     — the speed falls as e^(−j·t), j = k · warpBrake (a half), down to the exit speed: the far end comes up slowly, the last
//                 thousands of km take seconds, so the place one arrives at grows into view instead of popping;
//   coasting    — the ship drops out of warp and its own inertia (τ) carries it the last v·τ metres onto the exit point,
//                 the same motion as a stop order, so the step after the warp is the ship's ordinary one.
// A short warp never reaches the warp speed: its peak is the speed at which the speeding up and the slowing down meet
// (a hop between a planet's stations). In either exponential phase the distance covered is (the change of speed) /
// (the rate), so the whole plan is closed-form.
// (j = k · WARP_BRAKE, the rules' warpBrake)
// speed — AU/s, accel — 1/s (the hull's warpSpeed, warpAccel); v0 — the ship's speed now; vmax, tau — its own
export function warpPlan(from, to, t0, { speed, accel, v0 = 0, vmax = 260, tau = 1 }) {
  const k = accel, j = k * WARP_BRAKE, vW = speed * AU, vs = Math.max(v0, 1);
  const vEnd = Math.min(WARP_EXIT, vmax / 2), dir = norm(sub(to, from)), D = Math.max(0, dist(from, to) - vEnd * tau);
  let vp = vW;
  if ((vW - vs) / k + (vW - vEnd) / j > D) vp = (D + vs / k + vEnd / j) / (1 / k + 1 / j);
  vp = Math.max(vp, vs, vEnd);
  const Da = (vp - vs) / k, Dc = Math.max(0, D - Da - (vp - vEnd) / j);
  const Ta = Math.log(vp / vs) / k, Tc = Dc / vp, Td = Math.log(vp / vEnd) / j;
  return { from: [...from], to: [...to], dir, t0, k, j, vW, v0: vs, vp, vEnd, tau, D, Da, Dc, Ta, Tc, dur: Ta + Tc + Td };
}
// where a warping ship is at world time t and how fast it goes (after the end: coasting onto the exit point)
export function warpAt(w, t) {
  const u = Math.max(0, t - w.t0);
  let s, v;
  if (u < w.Ta) { v = w.v0 * exp(w.k * u); s = (v - w.v0) / w.k; }
  else if (u < w.Ta + w.Tc) { v = w.vp; s = w.Da + w.vp * (u - w.Ta); }
  else if (u < w.dur) { v = w.vp * exp(-w.j * (u - w.Ta - w.Tc)); s = w.Da + w.Dc + (w.vp - v) / w.j; }
  else { const e = exp(-(u - w.dur) / w.tau); v = w.vEnd * e; s = w.D + w.vEnd * w.tau * (1 - e); }
  return [add(w.from, scale(w.dir, s)), scale(w.dir, v)];
}

// One step of dt seconds starting at world time `now`. Changes ship.pos, ship.vel and, when a warp ends, ship.nav.
// Returns 'warp-end' on the step a warp lands (the ship still coasts a few hundred metres, under a stop order).
// vd — the ordered velocity, when it is taken beforehand (flySubstep); else from resolve.
export function stepShip(ship, dt, now, resolve, vd) {
  if (ship.nav.mode === Nav.WARP) {
    const w = ship.nav.warp, t = now + dt, [p, v] = warpAt(w, t);
    ship.pos = p; ship.vel = v;
    if (t >= w.t0 + w.dur) { ship.nav = newNav(); return 'warp-end'; }
    return;
  }
  vd ||= desiredVelocity(ship, resolve);
  const k = exp(-dt / ship.tau), c = ship.tau * (1 - k);
  const pos = ship.pos, vel = ship.vel;
  for (let i = 0; i < 3; i++) { const dv = vel[i] - vd[i]; pos[i] += vd[i] * dt + dv * c; vel[i] = vd[i] + dv * k; }
}

// One substep of the flight of many ships, from world time t: every ship's ordered velocity from where they all are
// at t, then every ship moves STEP. The same on the server and on every client, whatever the order of `ships` (an
// array). ended(ship) — a warp landed.
export function flySubstep(ships, t, resolve, ended) {
  const vds = ships.map(s => (s.nav.mode === Nav.WARP ? null : desiredVelocity(s, resolve)));
  for (let i = 0; i < ships.length; i++) if (stepShip(ships[i], STEP, t, resolve, vds[i]) === 'warp-end') ended?.(ships[i]);
}

// A ship's place and speed as one 32-bit number (FNV-1a over the bits and the id): the server and a client compare
// the sums (XOR) of all the ships a pilot knows to see they still agree. A zero's sign is not counted: JSON loses it.
const HV = new DataView(new ArrayBuffer(8));
export function motionHash(s) {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.id.length; i++) h = Math.imul(h ^ s.id.charCodeAt(i), 0x01000193);
  for (const v of [s.pos, s.vel]) for (let i = 0; i < 3; i++) {
    HV.setFloat64(0, v[i] === 0 ? 0 : v[i], true);
    h = Math.imul(h ^ HV.getUint32(0, true), 0x01000193); h = Math.imul(h ^ HV.getUint32(4, true), 0x01000193);
  }
  return h >>> 0;
}

// ready to jump: fast enough and heading at the exit point
export function alignedForWarp(ship, point) {
  const v = len(ship.vel); if (v < WARP_ALIGN * ship.vmax - 1e-6) return false;
  return dot(ship.vel, norm(sub(point, ship.pos))) / v >= WARP_COS;
}

// how far above its surface a warp to a celestial drops out, m: a star's — 3 of its radii (from 4 radii off its centre it
// is ~29° across: a blinding disc, not a wall of fire), a planet's — one radius (it fills ~60° of the sky); a station,
// a belt, a ship — right at it
export const warpIn = c => (c.kind === 'star' ? 3 : c.kind === 'planet' ? 1 : 0) * (c.radius || 0);
// where a warp to `target` ends: `distance` metres short of its warp-in point (warpIn), on the side the ship comes from
export function warpExit(from, target, distance = 0) {
  const dir = norm(sub(target.pos, from)), back = (target.radius || 0) + warpIn(target) + distance;
  return sub(target.pos, scale(dir, back));
}
