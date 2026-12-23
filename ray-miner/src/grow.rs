// The pilot's growth as a bot plans it: the ship it wants for its work and what is left to get it. All of it by what the
// server tells (HELLO info.clans: a shop's things, prices and the skills they ask, with every level those ask; the
// pilot's skills, books, queue and the clans' money; the hangar, the ships parked): no rule of the game is built in.
//
// A fighter wants to be the pilot of a combat level (the setting combat.levels[].pilot — the one the level's numbers are
// counted on): a ship of the level's fleet whose big slots hit hardest, as the count fits it — a repair (the shield
// booster, else any sold), the best gun in every big slot, more repairs in the medium slots left, all within the hull's
// power and CPU —, the level's skills and its hull's race's technique. It takes the missions of the highest level whose
// pilot it is (ready) and grows toward the next one a clan's rating opens (aim). Its way there, one step at a time (next):
//   the skills first — they take time: a skill not open — its book bought (at the seller's station, with its money)
//   and read; open — its level put in the queue; queued — the time does it, the bot works on meanwhile;
//   the money — every thing it still has to buy, each clan's own (a clan's money is spent in its shop only): a clan's
//   short — the bot works for that clan (its agents' missions);
//   then the tour — the skills learnt and the money there: the hull bought and boarded at its seller's station (the old
//   ship stays parked there), the modules bought and fitted at each seller's station in turn: no thing is carried
//   between stations.
// A miner wants a ship with drills: the one it sits in, else one parked here (boarded).
// The training is the account's (one pilot of it learns free): while more of its pilots wait to learn than there are
// places, the clans' money the growth does not want goes into the account's saving for a token (spare): one more learns.
use ray_client::State;
use ray_proto::Val;

/// What a bot wants to be: a hull and the modules on it (their types, in the order they go on), the skills' levels.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub hull: String,
    pub fit: Vec<String>,
    pub skills: Vec<(String, i64)>,
}

/// The pilot a combat level is counted on (the setting combat.levels[].pilot): its ship's fleet, its skills, its hull's
/// race's technique.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelPilot {
    pub lv: i64,
    pub fleet: String,
    pub skills: Vec<(String, i64)>,
    pub tech: i64,
}
/// the combat levels' pilots, by level
pub fn level_pilots(s: &State) -> Vec<LevelPilot> {
    let levels = s.combat().and_then(|c| c.get("levels")).and_then(Val::as_list).unwrap_or(&[]);
    levels.iter().filter_map(|l| {
        let p = l.get("pilot")?;
        let skills = match p.get("skills") { Some(Val::Map(m)) => m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_int()?))).collect(), _ => Vec::new() };
        Some(LevelPilot { lv: l.get("lv")?.as_int()?, fleet: p.get("fleet")?.as_str()?.to_string(), skills, tech: p.get("tech").and_then(Val::as_int).unwrap_or(0) })
    }).collect()
}

/// Skills with every level they ask in turn (the content's skills' needs), each skill once at its highest level.
pub fn chain(s: &State, wants: &[(String, i64)]) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    let mut todo: Vec<(String, i64)> = wants.to_vec();
    while let Some((k, l)) = todo.pop() {
        match out.iter_mut().find(|x| x.0 == k) {
            Some(x) if x.1 >= l => continue,
            Some(x) => x.1 = l,
            None => out.push((k.clone(), l)),
        }
        let sk = s.content("skill").iter().find(|x| x.get("id").and_then(Val::as_str) == Some(k.as_str()));
        for n in sk.and_then(|x| x.get("needs")).and_then(Val::as_list).unwrap_or(&[]) {
            let Some(n) = n.as_list() else { continue };
            if let (Some(a), Some(b)) = (n.first().and_then(Val::as_str), n.get(1).and_then(Val::as_int)) { todo.push((a.to_string(), b)); }
        }
    }
    out
}

/// A step made docked, here.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// a skill's book in the hangar: read it (the skill opens)
    Read { skill: String },
    /// a skill level into the queue (its book read): the server adds what it needs before it
    Learn { skill: String, level: i64 },
    /// a thing bought here, with the clan's money
    Buy { ty: String, clan: String, price: i64 },
    /// a ship parked here: sit in it (its id)
    Board { ship: String },
    /// a module in the hangar here: on the ship
    Fit { ty: String },
    /// a module not of the target on the ship (its index): off, into the hangar
    Unfit { index: usize, ty: String },
}

/// What the growth asks for next.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    /// a step here, now
    Do(Step),
    /// to this station (its key), and why
    Go(String, String),
    /// a clan's money is short: work for it (its id)
    Earn(String),
    /// the skills are learning: work on meanwhile (the skill and the level waited for)
    Wait(String, i64),
    /// nothing it can do (its words)
    Stuck(String),
    /// it flies the target
    Done,
}

/// The fighter of a combat level: of the hulls of the level's fleet sold now, the one whose big slots hit hardest (their
/// count × its damage multiplier); the fit as the count makes it; the level pilot's skills and its hull's technique.
pub fn fighter(s: &State, lv: i64) -> Option<Target> {
    let pilot = level_pilots(s).into_iter().find(|p| p.lv == lv)?;
    let clans = s.clans();
    let sold: Vec<(String, Val)> = clans.iter().flat_map(|k| k.shop.iter().filter(|w| w.later.is_none()).filter_map(|w| Some((k.id.clone(), s.type_of(&w.ty)?.clone())))).collect();
    let num = |v: &Val, k: &str| v.get(k).and_then(Val::as_f64).unwrap_or(0.0);
    let slots = |v: &Val, k: &str| v.get("slots").and_then(|x| x.get(k)).and_then(Val::as_f64).unwrap_or(0.0);
    let hit = |v: &Val| slots(v, "big") * v.get("mul").and_then(|m| m.get("damageK")).and_then(Val::as_f64).unwrap_or(1.0);
    let id = |v: &Val| v.get("id").and_then(Val::as_str).unwrap_or("").to_string();
    let (_, hull) = sold.iter().filter(|(_, t)| t.get("cat").and_then(Val::as_str) == Some("hull") && t.get("fleet").and_then(Val::as_str) == Some(pilot.fleet.as_str()))
        .max_by(|a, b| hit(&a.1).total_cmp(&hit(&b.1)))?;
    let dps = |t: &Val| num(t, "damage") / num(t, "cycle").max(0.1);
    let gun = sold.iter().map(|x| &x.1).filter(|t| num(t, "damage") > 0.0 && t.get("slot").and_then(Val::as_str) == Some("big")).max_by(|a, b| dps(a).total_cmp(&dps(b)))?;
    let reps: Vec<&Val> = sold.iter().map(|x| &x.1).filter(|t| num(t, "shieldRep") > 0.0 || num(t, "armorRep") > 0.0).collect();
    let rep = reps.iter().find(|t| num(t, "shieldRep") > 0.0).or(reps.first()).copied();
    // the fit as the count makes it: a repair first (a ship without one is lost to the first wave), then the guns, then
    // more repairs — each only while the hull's power and CPU hold it
    let (mut fit, mut power, mut cpu): (Vec<String>, f64, f64) = (Vec::new(), 0.0, 0.0);
    let mut add = |m: &Val| -> bool {
        let (p, c) = (num(m, "power"), num(m, "cpu"));
        if power + p > num(hull, "power") + 1e-9 || cpu + c > num(hull, "cpu") + 1e-9 { return false; }
        power += p;
        cpu += c;
        fit.push(id(m));
        true
    };
    let medium = slots(hull, "medium") as usize;
    let mut reps_on = 0;
    if let Some(r) = rep.filter(|_| medium >= 1) { if add(r) { reps_on = 1; } }
    for _ in 0..slots(hull, "big") as usize { add(gun); }
    if let Some(r) = rep { for _ in reps_on..medium { add(r); } }
    let race = hull.get("race").and_then(Val::as_str).unwrap_or("");
    let mut skills = pilot.skills.clone();
    if pilot.tech > 0 && !race.is_empty() { skills.push((format!("tech-{race}"), pilot.tech)); }
    Some(Target { hull: id(hull), fit, skills: chain(s, &skills) })
}

/// The pilot it is: the target flown and its skills learnt.
pub fn is_pilot(s: &State, t: &Target) -> bool { flown(s, t) && t.skills.iter().all(|(k, l)| s.skill(k) >= *l) }
/// the highest combat level whose pilot the bot is (0 — none)
pub fn ready(s: &State) -> i64 {
    level_pilots(s).iter().filter(|p| fighter(s, p.lv).is_some_and(|t| is_pilot(s, &t))).map(|p| p.lv).max().unwrap_or(0)
}
/// the combat level the bot grows toward: the one after the level it is ready for, if a clan's rating opens its agents
/// (else the ready one); at first the first
pub fn aim(s: &State) -> i64 {
    let opened = s.clans().iter().flat_map(|k| { let r = s.rating(&k.id); k.agents.iter().filter(move |a| a.open && r >= a.need - 1e-9).map(|a| a.level).collect::<Vec<_>>() }).max().unwrap_or(1);
    let top = level_pilots(s).iter().map(|p| p.lv).max().unwrap_or(1);
    let r = ready(s);
    (r + 1).min(opened.max(1)).min(top).max(r).max(1)
}

/// The target is flown: the hull sat in, every module of the fit on it.
pub fn flown(s: &State, t: &Target) -> bool {
    if s.hull() != t.hull { return false; }
    let mut fitted = s.fitted();
    t.fit.iter().all(|ty| match fitted.iter().position(|f| f == ty) {
        Some(i) => { fitted.remove(i); true }
        None => false,
    })
}

// the skill levels the things ask that the pilot has not learnt: each skill once, its highest level
fn wanting(s: &State, things: &[&String]) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = Vec::new();
    for ty in things {
        let Some((_, w)) = s.seller(ty) else { continue };
        for (k, l) in w.needs.into_iter().filter(|(k, l)| s.skill(k) < *l) {
            match out.iter_mut().find(|(x, _)| *x == k) {
                Some(e) => e.1 = e.1.max(l),
                None => out.push((k, l)),
            }
        }
    }
    out
}

// a thing at its seller's: bought here (Do), or flown to (Go), or its clan's money short (Earn); None — no one sells it
fn get(s: &State, ty: &str, here: &str) -> Option<Next> {
    let (k, w) = s.seller(ty)?;
    Some(if s.money(&k.id) < w.price { Next::Earn(k.id) }
    else if k.station == here { Next::Do(Step::Buy { ty: ty.into(), clan: k.id, price: w.price }) }
    else { Next::Go(k.station.clone(), format!("За «{}» — на станцию клана «{}»", s.type_name(ty), k.name)) })
}

// what it has not got of the target, of each clan's shop: the hull, unless sat in or parked here; the modules neither on
// it nor in the hangar here
fn left<'a>(s: &State, t: &'a Target) -> Vec<&'a String> {
    let on_hull = s.hull() == t.hull;
    let hangar = |ty: &str| State::units(s.hangar(), ty).max(0) as usize;
    let mut left: Vec<&String> = Vec::new();
    if !on_hull && !s.parked().iter().any(|p| p.hull == t.hull) { left.push(&t.hull); }
    let mut on: Vec<String> = if on_hull { s.fitted() } else { Vec::new() };
    let mut spare: Vec<(String, usize)> = Vec::new();
    for ty in &t.fit {
        if let Some(i) = on.iter().position(|x| x == ty) { on.remove(i); continue; }
        let used = spare.iter().find(|x| x.0 == *ty).map(|x| x.1).unwrap_or(0);
        if used < hangar(ty) {
            match spare.iter_mut().find(|x| x.0 == *ty) { Some(x) => x.1 += 1, None => spare.push((ty.clone(), 1)) }
            continue;
        }
        left.push(ty);
    }
    left
}

/// The clan's money the growth does not want: all of it, less what the target still costs in this clan's shop (its hull
/// and modules, the books of its skills not open yet). None for a target — a miner: nothing to buy.
pub fn spare(s: &State, t: Option<&Target>, clan: &str) -> i64 {
    let price = |ty: &str| s.seller(ty).filter(|(k, _)| k.id == clan).map(|(_, w)| w.price).unwrap_or(0);
    let owed: i64 = t.map(|t| {
        let books = t.skills.iter().filter(|(k, l)| s.skill(k) < *l && !s.skill_open(k)).map(|(k, _)| format!("book.{k}")).filter(|b| State::units(s.hangar(), b) == 0).map(|b| price(&b)).sum::<i64>();
        books + left(s, t).into_iter().map(|ty| price(ty)).sum::<i64>()
    }).unwrap_or(0);
    (s.money(clan) - owed).max(0)
}

/// The fighter's next step toward the target, docked at the station «here» (its key).
pub fn next(s: &State, t: &Target, here: &str) -> Next {
    if is_pilot(s, t) { return Next::Done; }
    let on_hull = s.hull() == t.hull;
    let things: Vec<&String> = std::iter::once(&t.hull).chain(&t.fit).collect();
    // the skills: the things' and the target's own (with their chains)
    let mut wants = wanting(s, &things);
    for (k, l) in t.skills.iter().filter(|(k, l)| s.skill(k) < *l) {
        match wants.iter_mut().find(|(x, _)| x == k) { Some(e) => e.1 = e.1.max(*l), None => wants.push((k.clone(), *l)) }
    }
    let mut waiting = None;
    for (k, l) in wants {
        if !s.skill_open(&k) {
            let book = format!("book.{k}");
            if State::units(s.hangar(), &book) > 0 { return Next::Do(Step::Read { skill: k }); }
            return get(s, &book, here).unwrap_or_else(|| Next::Stuck(format!("книгу навыка «{k}» никто не продаёт")));
        }
        if s.queued(&k) < l { return Next::Do(Step::Learn { skill: k, level: l }); }
        waiting.get_or_insert((k, l));
    }
    // the money for what is still to buy, each clan's own
    let hangar = |ty: &str| State::units(s.hangar(), ty).max(0) as usize;
    let mut owed: Vec<(String, i64)> = Vec::new();
    for ty in left(s, t) {
        let Some((k, w)) = s.seller(ty) else { return Next::Stuck(format!("«{}» никто не продаёт", s.type_name(ty))) };
        match owed.iter_mut().find(|x| x.0 == k.id) { Some(x) => x.1 += w.price, None => owed.push((k.id, w.price)) }
    }
    if let Some((k, _)) = owed.iter().find(|(k, sum)| s.money(k) < *sum) { return Next::Earn(k.clone()); }
    if let Some((k, l)) = waiting { return Next::Wait(k, l); }
    // the tour: the hull
    if !on_hull {
        if let Some(p) = s.parked().into_iter().find(|p| p.hull == t.hull) { return Next::Do(Step::Board { ship: p.id }); }
        return get(s, &t.hull, here).unwrap_or_else(|| Next::Stuck(format!("«{}» никто не продаёт", s.type_name(&t.hull))));
    }
    // on it: what is not of the target off; what is here on; the rest bought where it is sold (here first)
    let mut keep: Vec<&String> = t.fit.iter().collect();
    for (i, ty) in s.fitted().iter().enumerate() {
        match keep.iter().position(|k| *k == ty) {
            Some(p) => { keep.remove(p); }
            None => return Next::Do(Step::Unfit { index: i, ty: ty.clone() }),
        }
    }
    if let Some(ty) = keep.iter().find(|ty| hangar(ty) > 0) { return Next::Do(Step::Fit { ty: (*ty).clone() }); }
    let first = keep.iter().find(|ty| s.seller(ty).is_some_and(|(k, _)| k.station == here)).or(keep.first());
    match first {
        Some(ty) => get(s, ty, here).unwrap_or_else(|| Next::Stuck(format!("«{}» никто не продаёт", s.type_name(ty)))),
        None => Next::Done,
    }
}

/// A miner's ship: the one it sits in, if it has drills; else one parked here with a drill on (boarded).
pub fn miner_next(s: &State) -> Next {
    if !s.drills().is_empty() { return Next::Done; }
    let drill = |ty: &String| s.type_of(ty).and_then(|t| t.get("yield")).is_some_and(Val::truthy);
    match s.parked().into_iter().find(|p| p.fit.iter().any(drill)) {
        Some(p) => Next::Do(Step::Board { ship: p.id }),
        None => Next::Stuck("на корабле нет буров, и на этой станции нет корабля с ними".into()),
    }
}
