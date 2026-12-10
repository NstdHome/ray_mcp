// The part of space a pilot knows, kept by the client the way the server keeps it.
//
// The server tells a ship once — its place, speed, order, top speed, τ — and after that only what turns its course: an
// order (at a tick's start), a warp begun (at a substep), what a tick's end did (a dock's approach, a module's speed
// gone). Between those the client flies every ship it knows with the server's own substeps (motion.js flySubstep) and
// gets the same doubles: a ship on an orbit costs nothing on the wire however long it circles.
//
// A tick's view (protocol.js TICK) is applied in the order the server lived it:
//   reset  — forget everything first: what follows is all of it (a new connection, a resync)
//   gone   — ships out of the world before the tick's flight (a pilot who left)
//   mv     — [id, at, nav, vmax, tau]: the ship's course from substep `at` on (0 — the tick's start, SUBSTEPS — its end)
//   (the tick's flight)
//   remove — no longer known at the tick's end (docked, mined out, out of sight)
//   add    — newly known, as they are at the tick's end
//   key    — ships told anew as they are at the tick's end (their flight leaned on something this pilot did not know)
//   upd    — asteroids' ore
//   sum    — now and then: XOR of motionHash over every ship known, to check the client still flies as the server does
// What the pilot knows is what its ship sees (within GRID) and what those ships fly by (their orders' targets): a ship
// beyond GRID that a seen one orbits is known too, marked far, flown but not shown.
import { TICK, SUBSTEPS, STEP, GRID, flySubstep, motionHash, dist } from './motion.js';

export class Mirror {
  constructor() {
    this.entities = new Map(); this.byId = new Map(); this.celestials = []; this.system = null;
    this.tick = 0; this.time = 0; this.ready = false;
    this.lost = false;   // the client no longer flies as the server: the view must come again whole (Ship.resync)
    this.self = null;    // the own ship's id: what is farther than GRID from it is far
    this.resolve = id => this.entities.get(id) || this.byId.get(id) || null;
  }

  setSystem(sys) { this.system = sys; this.celestials = sys.celestials; this.byId = new Map(sys.celestials.map(c => [c.id, c])); }
  clear() { this.entities.clear(); this.ready = false; }
  ships() { const a = []; for (const e of this.entities.values()) if (e.kind === 'ship') a.push(e); return a; }

  apply(tick, time, view) {
    if (view.reset) { this.clear(); this.lost = false; }
    // only the beginning of a view is a view: deltas without what they change mean the client lost the thread
    else if (!this.ready) { this.lost = true; return; }
    for (const id of view.gone || []) this.entities.delete(id);
    if (!view.reset) {
      if (time === this.time + TICK) this.fly(view.mv || []);
      else this.lost = true;
    }
    for (const id of view.remove || []) this.entities.delete(id);
    for (const e of view.add || []) this.entities.set(e.id, e);
    for (const k of view.key || []) { const e = this.entities.get(k.id); if (e) Object.assign(e, k); }
    for (const u of view.upd || []) { const e = this.entities.get(u.id); if (e) Object.assign(e, u); }
    this.tick = tick; this.time = time; this.ready = true;
    if (view.sum != null && view.sum !== this.sum()) this.lost = true;
    const me = this.self && this.entities.get(this.self);
    for (const e of this.entities.values()) e.far = Boolean(me) && e !== me && dist(me.pos, e.pos) > GRID;
  }

  // one tick of flight from this.time: the server's substeps, the course changes at the substeps they came at
  fly(mv) {
    const ships = this.ships(), at = new Map(), t0 = this.time;
    for (const m of mv) (at.get(m[1]) || at.set(m[1], []).get(m[1])).push(m);
    const turn = i => {
      for (const [id, , nav, vmax, tau] of at.get(i) || []) {
        const s = this.entities.get(id);
        if (s) { s.nav = nav; s.vmax = vmax; s.tau = tau; }
      }
    };
    for (let i = 0; i < SUBSTEPS; i++) { turn(i); flySubstep(ships, t0 + i * STEP, this.resolve); }
    turn(SUBSTEPS);
  }

  // the check the server sends now and then (view.sum)
  sum() { let h = 0; for (const e of this.entities.values()) if (e.kind === 'ship') h ^= motionHash(e); return h >>> 0; }
}
