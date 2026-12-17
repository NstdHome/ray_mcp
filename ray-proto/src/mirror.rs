// The part of space a pilot knows, kept by the client the way the server keeps it.
//
// The server tells a ship once — its place, speed, order, top speed, τ — and after that only what turns its course: an
// order (at a tick's start), a warp begun (at a substep), what a tick's end did (a dock's approach, a module's speed
// gone). Between those the client flies every ship it knows with the server's own substeps (motion.rs fly_substep) and
// gets the same doubles: a ship on an orbit costs nothing on the wire however long it circles.
//
// A tick's view (protocol.rs View) is applied in the order the server lived it:
//   reset  — forget everything first: what follows is all of it (a new connection, a resync)
//   gone   — ships out of the world before the tick's flight (a pilot who left)
//   mv     — a ship's course from substep `at` on (0 — the tick's start, SUBSTEPS — its end)
//   (the tick's flight)
//   remove — no longer known at the tick's end (docked, mined out, out of sight)
//   add    — newly known, as they are at the tick's end
//   key    — ships told anew as they are at the tick's end (their flight leaned on something this pilot did not know)
//   upd    — asteroids' ore and radius (a rock shrinks as it is mined)
//   sum    — now and then: XOR of motion_hash over every ship known, to check the client still flies as the server does
//   fx     — ships' modules at work, told anew when they change (a ship added comes with its own): every pilot who
//            sees a ship sees its drills on their asteroids, not only its own pilot
//   hp     — ships' strength, told anew when it changes (a hit, a repair; a ship added comes with its own)
// A wreck (what is left of a lost ship) is known as an asteroid is: told once, there till it is removed; a ship may fly
// to it (an order's target) but does not bump into it.
// What the pilot knows is what its ship sees (within GRID) and what those ships fly by (their orders' targets): a ship
// beyond GRID that a seen one orbits is known too, marked far, flown but not shown.
//
// The bodies a ship bumps into besides ships (motion.rs Solid) are the asteroids known and the celestials with a radius:
// as the server, the client flies a tick by the asteroids as the last tick left them.
use crate::motion::{craft_hash, dist, fly_substep, Craft, HasCraft, Id, Rules, Solid, Target, V3, STEP, SUBSTEPS, TICK};
use crate::protocol::{time_of, Entity, Fx, Hp, Motion, Turn, View};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq)]
pub struct MShip {
    pub craft: Craft,
    pub name: String,
    pub hull: String,
    pub look: u32,
    pub far: bool,
    /// its modules at work (a drill on an asteroid…): what everyone who sees the ship sees it do
    pub fx: Vec<Fx>,
    /// its strength: shield, armour, structure, each the share of its whole
    pub hp: Hp,
}
impl HasCraft for MShip {
    fn craft(&self) -> &Craft { &self.craft }
    fn craft_mut(&mut self) -> &mut Craft { &mut self.craft }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MRock {
    pub id: Id,
    pub ty: String,
    pub name: String,
    pub pos: V3,
    pub radius: f64,
    pub qty: i64,
    pub seed: u32,
    pub belt: Id,
    pub far: bool,
}

/// what is left of a lost ship: its pilot's name, its hull
#[derive(Clone, Debug, PartialEq)]
pub struct MWreck {
    pub id: Id,
    pub name: String,
    pub hull: String,
    pub pos: V3,
    pub radius: f64,
    pub far: bool,
}

pub fn craft_of(m: &Motion, radius: f64, mass: f64) -> Craft {
    Craft { id: m.id, pos: m.pos, vel: m.vel, radius, mass, vmax: m.vmax, tau: m.tau, nav: m.nav.clone() }
}

#[derive(Clone, Debug)]
pub struct Mirror {
    pub rules: Rules,
    pub ships: Vec<MShip>,
    pub(crate) index: HashMap<Id, usize>,
    pub rocks: BTreeMap<Id, MRock>,
    pub wrecks: BTreeMap<Id, MWreck>,
    pub celestials: HashMap<Id, Target>,
    pub tick: u64,
    pub time: f64,
    pub ready: bool,
    /// the client no longer flies as the server: the view must come again whole (Ship.resync)
    pub lost: bool,
    /// the own ship's id: what is farther than GRID from it is far
    pub me: Option<Id>,
    /// the bodies besides ships: the asteroids and the celestials with a radius, as the last tick left them
    pub solids: Vec<Solid>,
}

impl Mirror {
    pub fn new(rules: Rules) -> Mirror {
        Mirror { rules, ships: Vec::new(), index: HashMap::new(), rocks: BTreeMap::new(), wrecks: BTreeMap::new(), celestials: HashMap::new(), tick: 0, time: 0.0, ready: false, lost: false, me: None, solids: Vec::new() }
    }
    /// the system's celestials: what ships fly by besides ships and asteroids
    pub fn set_celestials(&mut self, list: impl IntoIterator<Item = (Id, Target)>) {
        self.celestials = list.into_iter().collect();
        self.solids = self.solids_now();
    }
    pub fn clear(&mut self) {
        self.ships.clear();
        self.index.clear();
        self.rocks.clear();
        self.wrecks.clear();
        self.ready = false;
        self.solids = self.solids_now();
    }
    fn solids_now(&self) -> Vec<Solid> {
        let rocks = self.rocks.values().map(|r| Solid { id: r.id, pos: r.pos, radius: r.radius });
        rocks.chain(self.celestials.iter().filter(|(_, t)| t.radius > 0.0).map(|(&id, t)| Solid { id, pos: t.pos, radius: t.radius })).collect()
    }
    pub fn ship(&self, id: Id) -> Option<&MShip> { self.index.get(&id).map(|&i| &self.ships[i]) }
    pub fn ship_mut(&mut self, id: Id) -> Option<&mut MShip> { self.index.get(&id).map(|&i| &mut self.ships[i]) }
    pub fn has(&self, id: Id) -> bool { self.index.contains_key(&id) || self.rocks.contains_key(&id) || self.wrecks.contains_key(&id) }
    /// where an id is and how big: a ship, an asteroid, a celestial
    pub fn resolve(&self, id: Id) -> Option<Target> {
        if let Some(s) = self.ship(id) { return Some(s.craft.target()); }
        self.other(id)
    }
    pub(crate) fn other(&self, id: Id) -> Option<Target> {
        if let Some(r) = self.rocks.get(&id) { return Some(Target { pos: r.pos, radius: r.radius }); }
        if let Some(w) = self.wrecks.get(&id) { return Some(Target { pos: w.pos, radius: w.radius }); }
        self.celestials.get(&id).copied()
    }

    fn delete(&mut self, id: Id) {
        if let Some(i) = self.index.remove(&id) {
            self.ships.swap_remove(i);
            if i < self.ships.len() { self.index.insert(self.ships[i].craft.id, i); }
        } else if self.rocks.remove(&id).is_none() {
            self.wrecks.remove(&id);
        }
    }
    fn put(&mut self, e: &Entity) {
        self.delete(e.id());
        match e {
            Entity::Ship { name, hull, radius, mass, look, motion, fx, hp } => {
                self.index.insert(motion.id, self.ships.len());
                self.ships.push(MShip { craft: craft_of(motion, *radius, *mass), name: name.clone(), hull: hull.clone(), look: *look, far: false, fx: fx.clone(), hp: *hp });
            }
            Entity::Wreck { id, name, hull, pos, radius } => {
                self.wrecks.insert(*id, MWreck { id: *id, name: name.clone(), hull: hull.clone(), pos: *pos, radius: *radius, far: false });
            }
            Entity::Rock { id, ty, name, pos, radius, qty, seed, belt } => {
                self.rocks.insert(*id, MRock { id: *id, ty: ty.clone(), name: name.clone(), pos: *pos, radius: *radius, qty: *qty, seed: *seed, belt: *belt, far: false });
            }
        }
    }

    pub fn apply(&mut self, tick: u64, view: &View) {
        let time = time_of(tick);
        if view.reset {
            self.clear();
            self.lost = false;
        } else if !self.ready {
            // only the beginning of a view is a view: deltas without what they change mean the client lost the thread
            self.lost = true;
            return;
        }
        for &id in &view.gone { self.delete(id); }
        if !view.reset {
            if time == self.time + TICK { self.fly(&view.mv); } else { self.lost = true; }
        }
        for &id in &view.remove { self.delete(id); }
        for e in &view.add { self.put(e); }
        for k in &view.key {
            if let Some(s) = self.ship_mut(k.id) {
                let c = &mut s.craft;
                c.pos = k.pos;
                c.vel = k.vel;
                c.vmax = k.vmax;
                c.tau = k.tau;
                c.nav = k.nav.clone();
            }
        }
        for u in &view.upd {
            if let Some(r) = self.rocks.get_mut(&u.id) {
                r.qty = u.qty;
                r.radius = u.radius;
            }
        }
        if !view.remove.is_empty() || !view.add.is_empty() || !view.upd.is_empty() || view.reset { self.solids = self.solids_now(); }
        for f in &view.fx { if let Some(s) = self.ship_mut(f.id) { s.fx = f.fx.clone(); } }
        for h in &view.hp { if let Some(s) = self.ship_mut(h.id) { s.hp = h.hp; } }
        self.tick = tick;
        self.time = time;
        self.ready = true;
        if let Some(sum) = view.sum { if sum != self.sum() { self.lost = true; } }
        let me = self.me.and_then(|id| self.ship(id)).map(|s| (s.craft.id, s.craft.pos));
        let grid = self.rules.grid;
        let far = |id: Id, pos: V3| me.map(|(mid, mpos)| id != mid && dist(mpos, pos) > grid).unwrap_or(false);
        for s in self.ships.iter_mut() { s.far = far(s.craft.id, s.craft.pos); }
        for r in self.rocks.values_mut() { r.far = far(r.id, r.pos); }
        for w in self.wrecks.values_mut() { w.far = far(w.id, w.pos); }
    }

    // one tick of flight from self.time: the server's substeps, the course changes at the substeps they came at
    fn fly(&mut self, mv: &[Turn]) {
        let t0 = self.time;
        let turn = |m: &mut Mirror, i: usize| {
            for t in mv.iter().filter(|t| t.at as usize == i) {
                if let Some(s) = m.ship_mut(t.id) {
                    let c = &mut s.craft;
                    if let Some(n) = &t.nav { c.nav = n.clone(); }
                    if let Some(v) = t.vmax { c.vmax = v; }
                    if let Some(v) = t.tau { c.tau = v; }
                }
            }
        };
        for i in 0..SUBSTEPS {
            turn(self, i);
            let (rocks, wrecks, cel) = (&self.rocks, &self.wrecks, &self.celestials);
            let other = |id: Id| {
                rocks.get(&id).map(|r| Target { pos: r.pos, radius: r.radius }).or_else(|| wrecks.get(&id).map(|w| Target { pos: w.pos, radius: w.radius })).or_else(|| cel.get(&id).copied())
            };
            fly_substep(&mut self.ships, &self.index, t0 + i as f64 * STEP, &self.rules, &other, &self.solids);
        }
        turn(self, SUBSTEPS);
    }

    // the check the server sends now and then (view.sum)
    pub fn sum(&self) -> u32 { self.ships.iter().fold(0, |h, s| h ^ craft_hash(&s.craft)) }
}
