// The pilot's growth as a bot plans it: the ship it wants for its work and what is left to get it. All of it by what the
// server tells (HELLO info.clans: a shop's things, prices and the skills they ask, with every level those ask; the
// pilot's skills, books, queue and the clans' money; the hangar, the ships parked): no rule of the game is built in.
//
// A fighter wants to be the pilot of a combat level (the setting combat.levels[].pilot — the one the level's numbers are
// counted on): a ship of the level's fleet whose big slots hit hardest, as the count fits it — a repair (the shield
// booster, else any sold), the best gun in every big slot, more repairs in the medium slots left, all within the hull's
// power and CPU —, the level's skills and its hull's race's technique. It takes the missions of the highest level whose
// pilot it is (ready) and grows toward the next one a clan's rating opens (aim). Its way there, one step at a time (next):
//   the free points of the attributes first (points): put where what is left to learn takes the least time — a new pilot
//   has them all, and they save a quarter of its way and more; points put already are not moved;
//   the skills — they take time: a book in the hangar read; every skill that may be learnt now — its level put in
//   the queue (the time does it, the bot works on meanwhile); a skill not open — its book bought (at the seller's
//   station, with its money);
//   the money — every thing it still has to buy, each clan's own (a clan's money is spent in its shop only): a clan's
//   short — the bot works for that clan (its agents' missions);
//   then the tour — the skills learnt and the money there: the hull bought and boarded at its seller's station (the old
//   ship stays parked there), the modules bought and fitted at each seller's station in turn: no thing is carried
//   between stations.
// A miner wants a barge with a drill in every big slot (barge): the barge it has, else one a clan sells — a clan whose
// belt the key may fly to, then its own race's, then the soonest learnt and the cheapest. What is on it
// stays: a better drill is not taken off. It sits in it once a clan's rating opens the agents whose missions are made for
// barges (unrated): the starting field lets no barge dig. Till then it mines in the ship with drills it sits in, else one parked here
// (miner_next). What is left of the way — plan, in words.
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
    /// its hull is the pilot's already and waits at this station, not here (the key; a station shows the ships at it only)
    pub at: Option<String>,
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

/// How long the pilot learns what it lacks of these skills with all they ask, in hours, and where its free points make it
/// the shortest: all of its own points by attribute, the free ones added to those put already (none free — as they are).
/// No numbers of the training in the content — none.
pub fn points(s: &State, wants: &[(String, i64)]) -> Option<(f64, Vec<(String, i64)>)> {
    let set = s.setting("skills")?;
    let levels: Vec<f64> = set.get("levels")?.as_list()?.iter().filter_map(Val::as_f64).collect();
    let ids: Vec<&str> = set.get("attrs")?.as_list()?.iter().map(|a| text(a, "id")).collect();
    let p = s.pilot()?;
    let whole = |k: &str, id: &str| p.get(k).and_then(|m| m.get(id)).and_then(Val::as_int).unwrap_or(0);
    let base = number(set, "base") as i64;
    let now: Vec<i64> = ids.iter().map(|id| if p.get("attrs").is_some() { whole("attrs", id) } else { base }).collect();
    let room: Vec<i64> = now.iter().map(|a| (number(set, "cap") as i64 - a).max(0)).collect();
    let free = p.get("free").and_then(Val::as_int).unwrap_or(0).clamp(0, room.iter().sum());
    // (a level's points over the speed: the main attribute and half of the second a minute)
    let work: Vec<(usize, usize, f64)> = chain(s, wants).iter().filter_map(|(k, l)| {
        let sk = s.content("skill").iter().find(|x| text(x, "id") == k.as_str())?;
        let a = sk.get("attrs")?.as_list()?;
        let at = |i: usize| ids.iter().position(|id| a.get(i).and_then(Val::as_str) == Some(*id));
        let left: f64 = (s.skill(k)..*l).filter_map(|i| levels.get(i as usize)).sum();
        Some((at(0)?, at(1)?, left * number(sk, "rank")))
    }).filter(|w| w.2 > 0.0).collect();
    let time = |add: &[i64]| work.iter().map(|(m, n, sp)| sp / ((now[*m] + add[*m]) as f64 + (now[*n] + add[*n]) as f64 / 2.0).max(1.0)).sum::<f64>() / 60.0;
    // every way to put them all (five attributes, ten points: a thousand)
    let (mut best, mut add) = ((f64::INFINITY, vec![0; ids.len()]), vec![0; ids.len()]);
    fn each(i: usize, left: i64, room: &[i64], add: &mut Vec<i64>, see: &mut dyn FnMut(&[i64])) {
        if i + 1 >= room.len() { if i < room.len() && left <= room[i] { add[i] = left; see(add); } return; }
        for n in 0..=left.min(room[i]) { add[i] = n; each(i + 1, left - n, room, add, see); }
        add[i] = 0;
    }
    each(0, free, &room, &mut add, &mut |a| { let t = time(a); if t < best.0 - 1e-9 { best = (t, a.to_vec()); } });
    Some((best.0, ids.iter().zip(&best.1).map(|(id, n)| (id.to_string(), whole("own", id) + n)).collect()))
}

/// the pilot's points in words: the attributes that get any now
pub fn points_text(s: &State, own: &[(String, i64)]) -> String {
    let had = |id: &str| s.pilot().and_then(|p| p.get("own")).and_then(|m| m.get(id)).and_then(Val::as_int).unwrap_or(0);
    let names = s.setting("skills").and_then(|x| x.get("attrs")).and_then(Val::as_list).unwrap_or(&[]);
    let name = |id: &str| names.iter().find(|a| text(a, "id") == id).map(|a| text(a, "name")).unwrap_or(id).to_string();
    own.iter().filter(|(k, n)| *n > had(k)).map(|(k, n)| format!("{} +{}", name(k), n - had(k))).collect::<Vec<_>>().join(", ")
}

/// A step made docked, here.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// the free points into the attributes: all of the pilot's own points as they are to be
    Points { own: Vec<(String, i64)> },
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
    Some(Target { hull: id(hull), fit, skills: chain(s, &skills), at: None })
}

/// The pilot it is: the target flown and its skills learnt.
pub fn is_pilot(s: &State, t: &Target) -> bool { flown(s, t) && t.skills.iter().all(|(k, l)| s.skill(k) >= *l) }
/// the highest combat level whose pilot the bot is (0 — none)
pub fn ready(s: &State) -> i64 {
    level_pilots(s).iter().filter(|p| fighter(s, p.lv).is_some_and(|t| is_pilot(s, &t))).map(|p| p.lv).max().unwrap_or(0)
}
/// the combat level the bot grows toward: the one after the level it is ready for, if a clan's rating opens its agents
/// (else the ready one) and a ship of its fleet is sold; at first the first
pub fn aim(s: &State) -> i64 {
    let opened = s.clans().iter().flat_map(|k| { let r = s.rating(&k.id); k.agents.iter().filter(move |a| a.open && r >= a.need - 1e-9).map(|a| a.level).collect::<Vec<_>>() }).max().unwrap_or(1);
    let top = level_pilots(s).iter().map(|p| p.lv).max().unwrap_or(1);
    let r = ready(s);
    let next = (r + 1).min(opened.max(1)).min(top).max(r).max(1);
    if next > r && r > 0 && fighter(s, next).is_none() { r } else { next }
}

fn text<'a>(v: &'a Val, k: &str) -> &'a str { v.get(k).and_then(Val::as_str).unwrap_or("") }
fn number(v: &Val, k: &str) -> f64 { v.get(k).and_then(Val::as_f64).unwrap_or(0.0) }
/// a hull of the barges' fleet
pub fn is_barge(s: &State, hull: &str) -> bool { s.type_of(hull).is_some_and(|t| text(t, "fleet") == "barge") }

/// The agents for barges closed to the pilot: no clan's rating opens one that is offered. The clan nearest to it (by the
/// rating still to earn) and the rating asked. None — one is open, or there are none at all (nothing to wait for).
pub fn unrated(s: &State) -> Option<(String, f64)> {
    let all: Vec<(String, f64, f64)> = s.clans().iter().flat_map(|k| k.agents.iter().filter(|a| a.open && a.fleet == "barge").map(|a| (k.id.clone(), a.need, s.rating(&k.id))).collect::<Vec<_>>()).collect();
    if all.iter().any(|(_, need, r)| *r >= need - 1e-9) { return None; }
    all.into_iter().min_by(|a, b| (a.1 - a.2).total_cmp(&(b.1 - b.2)).then(a.0.cmp(&b.0))).map(|(k, need, _)| (k, need))
}

/// The miner's aim: a barge and the cheapest drill in each of its big slots still free, while its power and CPU hold
/// them; the skills its things ask. None — no barge is sold and it has none; ahead — one sold later is aimed at too.
pub fn barge(s: &State, ahead: bool) -> Option<Target> {
    let race = s.pilot().map(|p| p.str("race").to_string()).unwrap_or_default();
    let clans = s.clans();
    let sold = || clans.iter().flat_map(|k| k.shop.iter().filter(|w| w.later.is_none()).map(move |w| (k, w)));
    let missing = |needs: &[(String, i64)]| needs.iter().map(|(k, l)| (l - s.skill(k)).max(0)).sum::<i64>();
    // (the learning in tenths of an hour: about as long — the price says)
    let long = |needs: &[(String, i64)]| points(s, needs).map_or(0, |(h, _)| (h * 10.0).round() as i64);
    // (a clan's money is earned at its agents' belt: a key not let there earns none)
    let shut = |clan: &str| s.content("belt").iter().filter(|b| text(b, "clan") == clan).any(|b| !s.belt_allowed(text(b, "id")));
    let hull = if is_barge(s, &s.hull()) { s.hull() }
    else if let Some(p) = s.parked().into_iter().find(|p| is_barge(s, &p.hull)) { p.hull }
    else {
        clans.iter().flat_map(|k| k.shop.iter().map(move |w| (k, w))).filter(|(_, w)| is_barge(s, &w.ty) && (ahead || w.later.is_none()))
            .min_by_key(|(k, w)| (w.later.is_some(), shut(&k.id), s.type_of(&w.ty).is_none_or(|t| text(t, "race") != race), long(&w.needs), missing(&w.needs), w.price, w.ty.clone()))?
            .1.ty.clone()
    };
    let t = s.type_of(&hull)?;
    let big = |ty: &str| s.type_of(ty).is_some_and(|m| text(m, "slot") == "big");
    let mut fit = if s.hull() == hull { s.fitted() } else { Vec::new() };
    let sum = |fit: &[String], k: &str| fit.iter().filter_map(|ty| s.type_of(ty)).map(|m| number(m, k)).sum::<f64>();
    let drill = sold().filter(|(_, w)| big(&w.ty) && s.type_of(&w.ty).is_some_and(|m| number(m, "yield") > 0.0)).min_by_key(|(_, w)| (missing(&w.needs), w.price)).map(|(_, w)| w.ty.clone());
    let slots = t.get("slots").map(|x| number(x, "big")).unwrap_or(0.0) as usize;
    if let Some(d) = drill.as_ref().and_then(|d| Some((d, s.type_of(d)?))) {
        while fit.iter().filter(|ty| big(ty)).count() < slots && sum(&fit, "power") + number(d.1, "power") <= number(t, "power") + 1e-9 && sum(&fit, "cpu") + number(d.1, "cpu") <= number(t, "cpu") + 1e-9 {
            fit.push(d.0.clone());
        }
    }
    let mut skills: Vec<(String, i64)> = Vec::new();
    for ty in std::iter::once(&hull).chain(drill.iter().filter(|d| fit.contains(d))) {
        for (k, l) in s.seller(ty).map(|(_, w)| w.needs).unwrap_or_default() {
            match skills.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 = x.1.max(l), None => skills.push((k, l)) }
        }
    }
    Some(Target { hull, fit, skills, at: None })
}

/// What is left of the way to the target, in words: the ship, the skill levels not learnt, the books and the things to
/// buy, each clan's money there is of what they cost.
pub fn plan(s: &State, t: &Target) -> String {
    let ship = s.type_name(&t.hull);
    if is_pilot(s, t) { return format!("готово: пилот летает на «{ship}»"); }
    let skills: Vec<String> = t.skills.iter().filter(|(k, l)| s.skill(k) < *l).map(|(k, l)| format!("{} {l}", s.skill_name(k))).collect();
    let books = t.skills.iter().filter(|(k, l)| s.skill(k) < *l && !s.skill_open(k)).map(|(k, _)| format!("book.{k}")).filter(|b| State::units(s.hangar(), b) == 0);
    let mut owed: Vec<(ray_client::Clan, i64)> = Vec::new();
    for ty in books.chain(left(s, t).into_iter().cloned()) {
        let Some((k, w)) = s.seller(&ty) else { continue };
        match owed.iter_mut().find(|x| x.0.id == k.id) { Some(x) => x.1 += w.price, None => owed.push((k, w.price)) }
    }
    let mut out = vec![if s.hull() == t.hull { format!("на «{ship}» не все модули") } else { format!("до корабля «{ship}»") }];
    if !skills.is_empty() { out.push(format!("выучить: {}", skills.join(", "))); }
    if let Some(why) = left(s, t).into_iter().find_map(|ty| s.seller(ty)?.1.later) { out.push(format!("в магазине его ещё нет ({why})")); }
    // (the key's own limits in the way: only the player can lift them)
    if let Some(r) = s.rights().filter(|_| !owed.is_empty()) {
        let dear = left(s, t).into_iter().filter_map(|ty| Some((s.type_name(ty), s.seller(ty)?.1.price))).max_by_key(|x| x.1);
        if !r.buy { out.push("ключу запрещены покупки — это меняет только игрок".into()); }
        else if let (Some((name, price)), Some(day)) = (dear, r.day) {
            if price > day { out.push(format!("«{name}» стоит {price}, а ключу можно тратить {day} в день — без игрока не купить")); }
        }
    }
    if let Some((k, need)) = unrated(s).filter(|_| is_barge(s, &t.hull) && s.hull() != t.hull) {
        let r = |x: f64| format!("{x:.2}").replace('.', ",");
        out.push(format!("набрать рейтинг {} у клана «{}» (сейчас {}): с него дают задания для баржи", r(need), s.clan(&k).map(|k| k.name).unwrap_or_default(), r(s.rating(&k))));
    }
    if !owed.is_empty() { out.push(format!("заплатить: {}", owed.iter().map(|(k, sum)| format!("{} (есть {})", k.money_text(*sum), s.money(&k.id))).collect::<Vec<_>>().join(", "))); }
    out.join("; ")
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
    if let Some(why) = &w.later { return Some(Next::Stuck(not_yet(s, ty, why))); }
    Some(if s.money(&k.id) < w.price { Next::Earn(k.id) }
    else if k.station == here { Next::Do(Step::Buy { ty: ty.into(), clan: k.id, price: w.price }) }
    else { Next::Go(k.station.clone(), format!("За «{}» — на станцию клана «{}»", s.type_name(ty), k.name)) })
}

fn not_yet(s: &State, ty: &str, why: &str) -> String { format!("«{}» ещё не продаётся ({why})", s.type_name(ty)) }

// what it has not got of the target, of each clan's shop: the hull, unless sat in, parked here or at another station; the modules neither on
// it nor in the hangar here
fn left<'a>(s: &State, t: &'a Target) -> Vec<&'a String> {
    let on_hull = s.hull() == t.hull;
    let hangar = |ty: &str| State::units(s.hangar(), ty).max(0) as usize;
    let mut left: Vec<&String> = Vec::new();
    if !on_hull && t.at.is_none() && !s.parked().iter().any(|p| p.hull == t.hull) { left.push(&t.hull); }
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
/// and modules, the books of its skills not open yet). None for a target — nothing to buy.
pub fn spare(s: &State, t: Option<&Target>, clan: &str) -> i64 {
    let price = |ty: &str| s.seller(ty).filter(|(k, _)| k.id == clan).map(|(_, w)| w.price).unwrap_or(0);
    let owed: i64 = t.map(|t| {
        let books = t.skills.iter().filter(|(k, l)| s.skill(k) < *l && !s.skill_open(k)).map(|(k, _)| format!("book.{k}")).filter(|b| State::units(s.hangar(), b) == 0).map(|b| price(&b)).sum::<i64>();
        books + left(s, t).into_iter().map(|ty| price(ty)).sum::<i64>()
    }).unwrap_or(0);
    (s.money(clan) - owed).max(0)
}

/// The next step toward the target, docked at the station «here» (its key).
pub fn next(s: &State, t: &Target, here: &str) -> Next {
    if is_pilot(s, t) { return Next::Done; }
    let on_hull = s.hull() == t.hull;
    let things: Vec<&String> = std::iter::once(&t.hull).chain(&t.fit).collect();
    // the skills: the things' and the target's own (with their chains)
    let mut wants = wanting(s, &things);
    for (k, l) in t.skills.iter().filter(|(k, l)| s.skill(k) < *l) {
        match wants.iter_mut().find(|(x, _)| x == k) { Some(e) => e.1 = e.1.max(*l), None => wants.push((k.clone(), *l)) }
    }
    if s.pilot().and_then(|p| p.get("free")).and_then(Val::as_int).unwrap_or(0) > 0 && !wants.is_empty() {
        if let Some((_, own)) = points(s, &wants) { return Next::Do(Step::Points { own }); }
    }
    let book = |k: &str| format!("book.{k}");
    if let Some((k, _)) = wants.iter().find(|(k, _)| !s.skill_open(k) && State::units(s.hangar(), &book(k)) > 0) { return Next::Do(Step::Read { skill: k.clone() }); }
    // (one whose own needs are open too: the server puts them before it; the rest wait for their books)
    let open = |k: &str, l: i64| chain(s, &[(k.to_string(), l)]).iter().all(|(k, l)| s.skill(k) >= *l || s.skill_open(k));
    if let Some((k, l)) = wants.iter().find(|(k, l)| s.queued(k) < *l && open(k, *l)) { return Next::Do(Step::Learn { skill: k.clone(), level: *l }); }
    if let Some((k, _)) = wants.iter().find(|(k, _)| !s.skill_open(k)) {
        return get(s, &book(k), here).unwrap_or_else(|| Next::Stuck(format!("книгу навыка «{}» никто не продаёт", s.skill_name(k))));
    }
    let waiting = wants.into_iter().next();
    // the money for what is still to buy, each clan's own
    let hangar = |ty: &str| State::units(s.hangar(), ty).max(0) as usize;
    let mut owed: Vec<(String, i64)> = Vec::new();
    for ty in left(s, t) {
        let Some((k, w)) = s.seller(ty) else { return Next::Stuck(format!("«{}» никто не продаёт", s.type_name(ty))) };
        // (nothing is saved for what is not on sale; its skills are learnt already or learning)
        if let Some(why) = &w.later { return Next::Stuck(not_yet(s, ty, why)); }
        match owed.iter_mut().find(|x| x.0 == k.id) { Some(x) => x.1 += w.price, None => owed.push((k.id, w.price)) }
    }
    if let Some((k, _)) = owed.iter().find(|(k, sum)| s.money(k) < *sum) { return Next::Earn(k.clone()); }
    if let Some((k, l)) = waiting { return Next::Wait(k, l); }
    // the tour: the hull
    if !on_hull {
        if let Some(p) = s.parked().into_iter().find(|p| p.hull == t.hull) { return Next::Do(Step::Board { ship: p.id }); }
        if let Some(st) = &t.at { return Next::Go(st.clone(), format!("За своим кораблём «{}»", s.type_name(&t.hull))); }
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
