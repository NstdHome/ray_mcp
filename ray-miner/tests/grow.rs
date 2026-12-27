// The fighter's growth as the bot plans it (grow.rs), against the stand-in game's world (ray-client mock.rs: two frigates
// of the clan's shop, a laser, a shield booster, an armour repairer, the skills and their books, the combat levels 1–2's
// pilots): the ship of the level's fleet whose big slots hit hardest, fitted within its power; the level it is ready for
// and the one it grows toward; its next step from nothing to the level's pilot.
use ray_client::mock::{self, Mock};
use ray_client::{secs, Client};
use ray_miner::grow::{self, Target, Next, Step};
use ray_proto::Val;
use serde_json::{json, Value};

const STATION_OBJ: u32 = mock::STATION_OBJ;
const HANGAR: u32 = mock::HANGAR;
const FIT: [&str; 3] = ["mod.shieldbst", "mod.laser", "mod.laser"];

// The pilot docked at the clan's station as a test makes it: its skills, books read, queue, the clan's rating and money;
// its ship's hull and modules; the hangar's things; the ships parked there.
struct Pilot {
    skills: Value,
    books: Vec<&'static str>,
    queue: Vec<(&'static str, i64)>,
    rating: f64,
    money: i64,
    hull: &'static str,
    fit: Vec<&'static str>,
    hangar: Vec<&'static str>,
    parked: Vec<(&'static str, &'static str)>,
}
impl Default for Pilot {
    fn default() -> Self {
        Pilot { skills: json!({}), books: vec![], queue: vec![], rating: 1.5, money: 40, hull: "hull.t", fit: vec!["mod.drill"], hangar: vec![], parked: vec![] }
    }
}
// the level-1 fighter's skills, learnt
fn level1() -> Value { json!({ "frig": 1, "tech-earth": 2, "shield": 1, "lasers": 1 }) }

// the world with the pilot put in it; the client once it sees it all (the pilot is put last: its mark)
async fn world(p: &Pilot) -> (Mock, Client) {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    put(&m, &c, p, 1).await;
    (m, c)
}
async fn put(m: &Mock, c: &Client, p: &Pilot, mark: i64) {
    let put = |id: u32, class: &str, v: Value| m.put(id, class, Val::from(v));
    let modules: Vec<u32> = (0..p.fit.len() as u32).map(|i| 20 + i).collect();
    for (i, ty) in p.fit.iter().enumerate() {
        put(modules[i], "Module", json!({ "type": ty, "slot": "big", "group": 0, "active": false, "stopping": false, "target": null, "cycleStart": 0, "cycle": 4 }));
    }
    put(mock::SHIP, "Ship", json!({ "id": "s1", "hull": p.hull, "name": "Мой", "entity": null, "cargo": mock::CARGO, "modules": modules, "targets": [], "stats": {} }));
    let items: Vec<Value> = p.hangar.iter().enumerate().map(|(i, ty)| json!({ "id": format!("h{i}"), "type": ty, "qty": 1 })).collect();
    put(HANGAR, "Inventory", json!({ "kind": "hangar", "capacity": 1e9, "items": items }));
    let ships: Vec<Value> = p.parked.iter().map(|(id, hull)| json!({ "id": id, "hull": hull, "name": "Стоит", "fit": [] })).collect();
    put(STATION_OBJ, "Station", json!({ "key": "sys.st1", "name": "Станция", "hangar": HANGAR, "ships": ships }));
    let queue: Vec<Value> = p.queue.iter().map(|(k, l)| json!({ "skill": k, "level": l })).collect();
    let mut pilot = Value::from(&mock::pilot_state());
    let o = pilot.as_object_mut().unwrap();
    o.insert("station".into(), json!(STATION_OBJ));
    o.insert("inSpace".into(), json!(false));
    o.insert("skills".into(), p.skills.clone());
    o.insert("books".into(), json!(p.books));
    o.insert("queue".into(), json!(queue));
    o.insert("clans".into(), json!({ "earth": { "rating": p.rating, "jetons": p.money, "n": 0, "declined": 0 } }));
    o.insert("mark".into(), json!(mark));
    put(mock::PILOT, "Pilot", pilot);
    assert!(c.wait(move |s| s.pilot().and_then(|x| x.get("mark")).and_then(Val::as_int) == Some(mark), secs(5.0)).await, "the pilot put");
}
// the level it is ready for, the one it grows toward
fn levels(c: &Client) -> (i64, i64) { let s = c.state(); (grow::ready(&s), grow::aim(&s)) }
fn sorted(mut v: Vec<(String, i64)>) -> Vec<(String, i64)> { v.sort(); v }
fn skills(v: &[(&str, i64)]) -> Vec<(String, i64)> { sorted(v.iter().map(|(k, l)| (k.to_string(), *l)).collect()) }

#[tokio::test]
async fn the_fighter_is_the_hull_whose_big_slots_hit_hardest_fitted_within_its_power() {
    let (_m, c) = world(&Pilot::default()).await;
    let s = c.state();
    // Клинок: three big slots, +25 % damage (3.75) over Шило's two; its power holds the shield booster and two lasers
    // (18 + 26 + 26 of 80: a third would be 96); the level's skills with what they ask and the technique of its race
    let t = grow::fighter(&s, 1).unwrap();
    assert_eq!((t.hull.as_str(), t.fit.clone()), ("hull.f", FIT.map(String::from).to_vec()));
    assert_eq!(sorted(t.skills), skills(&[("frig", 1), ("lasers", 1), ("shield", 1), ("tech-earth", 2)]));
    let t2 = grow::fighter(&s, 2).unwrap();
    assert_eq!((t2.hull.as_str(), sorted(t2.skills)), ("hull.f", skills(&[("frig", 1), ("lasers", 2), ("shield", 2), ("tech-earth", 2)])));
    assert_eq!(grow::fighter(&s, 3), None, "the third level's — a cruiser nobody sells");
    assert_eq!(grow::level_pilots(&s).iter().map(|p| p.lv).collect::<Vec<_>>(), [1, 2, 3]);
}

#[tokio::test]
async fn it_is_ready_for_the_level_whose_pilot_it_is_and_grows_toward_the_next_a_rating_opens() {
    // nothing yet: ready for none, toward the first
    let (m, c) = world(&Pilot::default()).await;
    assert_eq!(levels(&c), (0, 1));
    // the first level's pilot; the rating 1.5 opens the second level's agent (it asks 1)
    let first = Pilot { skills: level1(), hull: "hull.f", fit: FIT.to_vec(), ..Default::default() };
    put(&m, &c, &first, 2).await;
    assert_eq!(levels(&c), (1, 2));
    // the rating short of it: it stays at the first
    put(&m, &c, &Pilot { rating: 0.5, ..first }, 3).await;
    assert_eq!(levels(&c), (1, 1));
    // a laser short: not the pilot of any
    let first = Pilot { skills: level1(), hull: "hull.f", fit: vec!["mod.shieldbst", "mod.laser"], ..Default::default() };
    put(&m, &c, &first, 4).await;
    assert_eq!(grow::ready(&c.state()), 0);
    // the second level's skills: ready for it, the top
    let second = Pilot { skills: json!({ "frig": 1, "tech-earth": 2, "shield": 2, "lasers": 2 }), hull: "hull.f", fit: FIT.to_vec(), ..Default::default() };
    put(&m, &c, &second, 5).await;
    assert_eq!(levels(&c), (2, 2));
    // the rating opens the third, but no ship of its fleet is sold: it stays the second's pilot, at work
    put(&m, &c, &Pilot { rating: 5.0, ..second }, 6).await;
    assert_eq!(levels(&c), (2, 2));
}

#[tokio::test]
async fn the_money_the_growth_does_not_want_goes_for_a_token_while_more_pilots_wait_than_there_are_places() {
    let (m, c) = world(&Pilot { money: 5000, ..Default::default() }).await;
    let t = grow::fighter(&c.state(), 1).unwrap();
    // a miner: nothing to buy — all of it; a fighter from nothing: the four books at 100 and the ship (800 + 150 + 2 × 200) kept
    // (one look at the state at a time: it is a lock)
    let spare = |t: Option<&grow::Target>, clan: &str| { let s = c.state(); grow::spare(&s, t, clan) };
    let books: i64 = { let s = c.state(); t.skills.iter().filter_map(|(k, _)| s.seller(&format!("book.{k}")).map(|(_, w)| w.price)).sum() };
    assert_eq!((spare(None, "earth"), spare(Some(&t), "earth")), (5000, 5000 - books - 1350));
    // less than it owes — nothing; the target flown — all of it
    put(&m, &c, &Pilot { money: 1000, ..Default::default() }, 2).await;
    assert_eq!(spare(Some(&t), "earth"), 0);
    put(&m, &c, &Pilot { money: 1000, skills: level1(), hull: "hull.f", fit: FIT.to_vec(), ..Default::default() }, 3).await;
    assert_eq!(spare(Some(&t), "earth"), 1000);
    // another clan's money is another clan's
    assert_eq!(spare(None, "water"), 0);
}

#[tokio::test]
async fn a_place_nobody_learns_on_goes_to_the_next_that_waits_and_one_that_learns_is_never_put_off() {
    let (m, c) = world(&Pilot::default()).await;
    assert_eq!(c.state().training(), None, "a game without the rule: nothing to share");
    // who has a place, how many levels each has in the queue
    let mut mark = 0;
    let mut put = |on: &[&str], places: i64, queues: [i64; 4]| {
        mark += 1;
        let pilots: Vec<Value> = queues.iter().enumerate().map(|(i, q)| json!({ "id": format!("p{}", i + 1), "name": format!("П{}", i + 1), "locked": i == 3, "train": { "queue": q } })).collect();
        m.put(mock::ACCOUNT, "Account", Val::from(json!({ "id": "a1", "mark": mark, "pilots": pilots, "training": { "on": on, "places": places, "max": 4, "free": 1, "terms": [], "saved": 9000, "price": 24000, "days": 30 } })));
        mark
    };
    let seen = |k: i64| c.wait(move |s| s.account().and_then(|a| a.get("mark")).and_then(Val::as_int) == Some(k), secs(5.0));
    let all = |_: &ray_client::Learner| true;
    // p1 learns, p2 and p3 wait (p4 is locked: not counted): short of places, nothing to hand over
    let k = put(&["p1"], 1, [2, 1, 1, 5]); assert!(seen(k).await);
    let t = c.state().training().unwrap();
    assert_eq!((t.short(), t.left(), t.waiting().len(), t.shared(all)), (true, 15000, 2, None));
    // p1 has learnt it all: its place to p2; only p3 asked for — to p3
    let k = put(&["p1"], 1, [0, 1, 1, 5]); assert!(seen(k).await);
    let t = c.state().training().unwrap();
    assert_eq!((t.shared(all), t.shared(|l| l.id == "p3")), (Some(vec!["p2".to_string()]), Some(vec!["p3".to_string()])));
    // two places: p2 learns and stays, p3 comes; no one waits then — no token wanted
    let k = put(&["p2"], 2, [0, 1, 1, 5]); assert!(seen(k).await);
    let t = c.state().training().unwrap();
    assert_eq!((t.short(), t.shared(all)), (false, Some(vec!["p2".to_string(), "p3".to_string()])));
    // all four places open: nothing to save for
    let k = put(&["p1"], 4, [1, 0, 0, 0]); assert!(seen(k).await);
    assert!(!c.state().training().unwrap().short());
}

#[tokio::test]
async fn its_way_from_nothing_skills_first_then_the_money_then_the_hull_and_its_modules() {
    let (m, c) = world(&Pilot::default()).await;
    let t = grow::fighter(&c.state(), 1).unwrap();
    let next = |here: &str| grow::next(&c.state(), &t, here);
    // the first skill the hull asks has no book: the book costs 100 — the clan's money short (40), it works for it
    assert_eq!(next("sys.st1"), Next::Earn("earth".into()));
    // the money there: the book bought at the clan's station; from elsewhere — there
    put(&m, &c, &Pilot { money: 5000, ..Default::default() }, 2).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Buy { ty: "book.frig".into(), clan: "earth".into(), price: 100 }));
    assert!(matches!(next("sys.st2"), Next::Go(ref k, _) if k == "sys.st1"));
    // the book in the hangar: read
    put(&m, &c, &Pilot { money: 5000, hangar: vec!["book.frig"], ..Default::default() }, 3).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Read { skill: "frig".into() }));
    // every book read: the levels into the queue; all queued — it works on while they learn (the money for the ship there)
    let books = vec!["frig", "tech-earth", "shield", "lasers"];
    put(&m, &c, &Pilot { money: 5000, books: books.clone(), ..Default::default() }, 4).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Learn { skill: "frig".into(), level: 1 }));
    let queue = vec![("frig", 1), ("tech-earth", 2), ("shield", 1), ("lasers", 1)];
    put(&m, &c, &Pilot { money: 5000, books: books.clone(), queue: queue.clone(), ..Default::default() }, 5).await;
    assert_eq!(next("sys.st1"), Next::Wait("frig".into(), 1));
    // still learning, and the ship's money short (800 + 150 + 2 × 200): it works for it first
    put(&m, &c, &Pilot { money: 1000, books, queue, ..Default::default() }, 6).await;
    assert_eq!(next("sys.st1"), Next::Earn("earth".into()));
    // learnt: the hull bought; parked here — boarded
    put(&m, &c, &Pilot { money: 5000, skills: level1(), ..Default::default() }, 7).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Buy { ty: "hull.f".into(), clan: "earth".into(), price: 800 }));
    put(&m, &c, &Pilot { money: 5000, skills: level1(), parked: vec![("s9", "hull.f")], ..Default::default() }, 8).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Board { ship: "s9".into() }));
    // on it: what is not of the fit off; the booster in the hangar on; the lasers bought
    put(&m, &c, &Pilot { money: 5000, skills: level1(), hull: "hull.f", fit: vec!["mod.drill"], ..Default::default() }, 9).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Unfit { index: 0, ty: "mod.drill".into() }));
    put(&m, &c, &Pilot { money: 5000, skills: level1(), hull: "hull.f", fit: vec![], hangar: vec!["mod.shieldbst"], ..Default::default() }, 10).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Fit { ty: "mod.shieldbst".into() }));
    put(&m, &c, &Pilot { money: 5000, skills: level1(), hull: "hull.f", fit: vec!["mod.shieldbst"], ..Default::default() }, 11).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Buy { ty: "mod.laser".into(), clan: "earth".into(), price: 200 }));
    // all on: the pilot
    put(&m, &c, &Pilot { skills: level1(), hull: "hull.f", fit: FIT.to_vec(), ..Default::default() }, 12).await;
    assert_eq!(next("sys.st1"), Next::Done);
}

// a miner's way to a barge: the skills it may learn already queued while the money for the book is earned
#[tokio::test]
async fn a_miner_grows_to_a_barge_of_its_race_with_a_drill_in_every_big_slot_and_learns_before_it_can_pay() {
    let (m, c) = world(&Pilot { skills: json!({ "mining": 1 }), ..Default::default() }).await;
    let barge = || grow::barge(&c.state(), false).unwrap();
    let next = |here: &str| { let t = barge(); grow::next(&c.state(), &t, here) };
    // of its own race, though the other one costs less; three drills
    let t = barge();
    assert_eq!((t.hull.as_str(), t.fit.clone(), sorted(t.skills.clone())), ("hull.b", vec!["mod.drill".to_string(); 3], skills(&[("barge", 1), ("mining", 3)])));
    // the money (40) is short of the book (900): what may be learnt goes into the queue first, then it earns
    assert_eq!(next("sys.st1"), Next::Do(Step::Learn { skill: "mining".into(), level: 3 }));
    let queue = vec![("mining", 3)];
    put(&m, &c, &Pilot { skills: json!({ "mining": 1 }), queue: queue.clone(), ..Default::default() }, 2).await;
    assert_eq!(next("sys.st1"), Next::Earn("earth".into()));
    let words = { let t = barge(); grow::plan(&c.state(), &t) };
    assert!(words.contains("«Дробилка»") && words.contains("Баржи 1") && words.contains("Добыча 3") && words.contains("6300 слитков (есть 40)"), "{words}");
    // the money for the book: bought, read, queued after the mining it asks
    put(&m, &c, &Pilot { skills: json!({ "mining": 1 }), queue: queue.clone(), money: 1000, ..Default::default() }, 3).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Buy { ty: "book.barge".into(), clan: "earth".into(), price: 900 }));
    put(&m, &c, &Pilot { skills: json!({ "mining": 1 }), queue: queue.clone(), books: vec!["barge"], ..Default::default() }, 4).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Learn { skill: "barge".into(), level: 1 }));
    // learnt, the money short of the ship with its drills (4800 + 600) — nothing is bought by halves
    let known = json!({ "mining": 3, "barge": 1 });
    put(&m, &c, &Pilot { skills: known.clone(), money: 5000, ..Default::default() }, 5).await;
    assert_eq!(next("sys.st1"), Next::Earn("earth".into()));
    put(&m, &c, &Pilot { skills: known.clone(), money: 5400, ..Default::default() }, 6).await;
    assert_eq!(next("sys.st1"), Next::Do(Step::Buy { ty: "hull.b".into(), clan: "earth".into(), price: 4800 }));
    // bought, and it waits at another station: flown to, not bought anew; its price is owed no more
    put(&m, &c, &Pilot { skills: known.clone(), money: 700, ..Default::default() }, 60).await;
    let (home, away) = (barge(), Target { at: Some("sys.st2".into()), ..barge() });
    let (step, spare) = { let s = c.state(); (grow::next(&s, &away, "sys.st1"), (grow::spare(&s, Some(&away), "earth"), grow::spare(&s, Some(&home), "earth"))) };
    assert!(matches!(&step, Next::Go(st, why) if st == "sys.st2" && why.contains("«Дробилка»")), "{step:?}");
    assert_eq!(spare, (100, 0), "three drills still to buy");
    // on it with one drill: two more; what is on it stays on
    put(&m, &c, &Pilot { skills: json!({ "mining": 3, "barge": 1, "shield": 1 }), money: 600, hull: "hull.b", fit: vec!["mod.shieldbst", "mod.drill"], ..Default::default() }, 7).await;
    assert_eq!(barge().fit, ["mod.shieldbst", "mod.drill", "mod.drill", "mod.drill"].map(String::from).to_vec());
    assert_eq!(next("sys.st1"), Next::Do(Step::Buy { ty: "mod.drill".into(), clan: "earth".into(), price: 200 }));
    put(&m, &c, &Pilot { skills: known, hull: "hull.b", fit: vec!["mod.drill"; 3], ..Default::default() }, 8).await;
    assert_eq!(next("sys.st1"), Next::Done);
    assert!({ let t = barge(); grow::plan(&c.state(), &t) }.contains("готово"));
}

#[tokio::test]
async fn a_keys_rights_are_read_from_the_account() {
    let (m, c) = world(&Pilot::default()).await;
    assert_eq!(c.state().rights(), None, "a key without rights may do everything");
    assert!(c.state().belt_allowed("sys.b1"));
    m.put(mock::ACCOUNT, "Account", Val::from(json!({ "id": "a1", "mark": 1, "pilots": [], "rights": { "buy": true, "token": false, "day": 5000, "safe": 0.5, "spent": 900 } })));
    assert!(c.wait(|s| s.rights().is_some(), secs(5.0)).await);
    let r = c.state().rights().unwrap();
    assert_eq!((r.buy, r.token, r.day, r.safe, r.spent), (true, false, Some(5000), Some(0.5), 900));
    // a limit that will never let the ship be bought is told at once, not on the day it could be paid for
    let plan = || { let s = c.state(); grow::plan(&s, &grow::barge(&s, false).unwrap()) };
    assert!(!plan().contains("без игрока"), "{}", plan());
    let set = |mark: i64, buy: bool| m.put(mock::ACCOUNT, "Account", Val::from(json!({ "id": "a1", "mark": mark, "pilots": [], "rights": { "buy": buy, "token": false, "day": 3000, "safe": null, "spent": 0 } })));
    set(2, true);
    assert!(c.wait(|s| s.rights().is_some_and(|r| r.day == Some(3000)), secs(5.0)).await);
    assert!(plan().contains("«Дробилка» стоит 4800, а ключу можно тратить 3000 в день — без игрока не купить"), "{}", plan());
    set(3, false);
    assert!(c.wait(|s| s.rights().is_some_and(|r| !r.buy), secs(5.0)).await);
    assert!(plan().contains("ключу запрещены покупки"), "{}", plan());
}

// a new pilot's free points: put before anything is learnt where the way to the barge is the shortest, on top of the points
// put already and under the cap; none free — nothing is moved
#[tokio::test]
async fn the_free_points_go_where_the_way_to_the_ship_is_the_shortest_and_are_put_once() {
    let (m, c) = world(&Pilot::default()).await;
    let with = |own: Value, attrs: Value, free: i64, mark: i64| {
        let mut p = Value::from(&mock::pilot_state());
        let o = p.as_object_mut().unwrap();
        for (k, v) in [("station", json!(STATION_OBJ)), ("inSpace", json!(false)), ("skills", json!({})), ("books", json!([])), ("queue", json!([])), ("own", own), ("attrs", attrs), ("free", json!(free)), ("mark", json!(mark))] { o.insert(k.into(), v); }
        m.put(mock::PILOT, "Pilot", Val::from(p));
        let c = &c;
        async move { assert!(c.wait(move |s| s.pilot().and_then(|x| x.get("mark")).and_then(Val::as_int) == Some(mark), secs(5.0)).await); }
    };
    let next = || { let s = c.state(); grow::next(&s, &grow::barge(&s, false).unwrap(), "sys.st1") };
    let own = |h: i64, w: i64, k: i64| vec![("hand".to_string(), h), ("will".to_string(), w), ("calc".to_string(), k)];
    // Добыча III (hand, half of calc) 6200 points, Баржи I (hand, half of will) 600: all into the hand
    with(json!({}), json!({ "hand": 10, "will": 10, "calc": 10 }), 10, 11).await;
    let hours = |s: &ray_client::State| grow::points(s, &[("barge".to_string(), 1)]).unwrap().0;
    assert!((hours(&c.state()) - 6800.0 / 25.0 / 60.0).abs() < 1e-6, "{}", hours(&c.state()));
    assert_eq!(next(), Next::Do(Step::Points { own: own(10, 0, 0) }));
    assert_eq!(grow::points_text(&c.state(), &own(10, 0, 0)), "Сноровка +10");
    // the race's three and two of its own there already: five more to the cap, the rest — to what the mining asks next
    with(json!({ "hand": 2 }), json!({ "hand": 15, "will": 10, "calc": 10 }), 8, 12).await;
    assert_eq!(next(), Next::Do(Step::Points { own: own(7, 0, 3) }));
    // all put: the learning itself
    with(json!({ "hand": 10 }), json!({ "hand": 20, "will": 10, "calc": 10 }), 0, 13).await;
    assert!(matches!(next(), Next::Do(Step::Learn { .. } | Step::Buy { .. }) | Next::Earn(_)), "{:?}", next());
}

// a barge no clan sells yet is no reason to idle: its skills are learnt and its book read, no money is saved for it, and the
// plan says why it waits
#[tokio::test]
async fn toward_a_barge_not_on_sale_yet_it_learns_and_says_what_it_waits_for() {
    let (m, c) = world(&Pilot { skills: json!({ "mining": 1 }), money: 1000, ..Default::default() }).await;
    assert_eq!(grow::barge(&c.state(), true).unwrap().hull, "hull.b", "one on sale first, though the other costs less");
    let t = Target { hull: "hull.b3".into(), fit: vec!["mod.drill".into(); 3], skills: vec![("barge".into(), 1), ("mining".into(), 3)], at: None };
    let next = || grow::next(&c.state(), &t, "sys.st1");
    assert_eq!(next(), Next::Do(Step::Learn { skill: "mining".into(), level: 3 }));
    put(&m, &c, &Pilot { skills: json!({ "mining": 1 }), queue: vec![("mining", 3)], money: 1000, ..Default::default() }, 2).await;
    assert_eq!(next(), Next::Do(Step::Buy { ty: "book.barge".into(), clan: "earth".into(), price: 900 }));
    put(&m, &c, &Pilot { skills: json!({ "mining": 3, "barge": 1 }), money: 9000, ..Default::default() }, 3).await;
    assert_eq!(next(), Next::Stuck("«Сито» ещё не продаётся (с заданиями 3-го уровня)".into()));
    assert!(grow::plan(&c.state(), &t).contains("в магазине его ещё нет (с заданиями 3-го уровня)"), "{}", grow::plan(&c.state(), &t));
}

// The levels made for barges: a miner is not sent to them whatever its rating; a barge sits idle at the station till a
// clan's rating opens them, takes them first, goes to the clan that gives them, and digs no field left to miners.
#[tokio::test]
async fn the_missions_for_barges_are_a_barges_and_a_barge_waits_for_the_rating_that_opens_them() {
    let (m, c) = world(&Pilot { rating: 5.0, ..Default::default() }).await;
    let miner = ray_miner::Miner::new(Default::default());
    let levels = |c: &Client, clan: &str| { let s = c.state(); let k = s.clan(clan).unwrap(); ray_miner::Miner::for_ship(&s, &k).iter().map(|a| a.level).collect::<Vec<_>>() };
    assert_eq!(levels(&c, "earth"), [1, 2], "in a miner: its levels only");
    assert_eq!(grow::unrated(&c.state()), None, "a barge would have work: earth's rating opens it");
    assert!(c.state().belt_open("sys.b2"));
    assert_eq!(miner.work_at(&c.state()), None);
    // in a barge
    let barge = Pilot { rating: 5.0, hull: "hull.b", skills: json!({ "mining": 3, "barge": 1 }), fit: vec!["mod.drill"; 3], ..Default::default() };
    put(&m, &c, &barge, 2).await;
    assert_eq!(levels(&c, "earth"), [1, 2, 3]);
    let mut a: Vec<_> = { let s = c.state(); let k = s.clan("earth").unwrap(); ray_miner::Miner::for_ship(&s, &k).into_iter().map(|a| (k.clone(), a)).collect() };
    miner.ask_order(&c.state(), None, &mut a);
    assert_eq!(a.iter().map(|a| a.1.level).collect::<Vec<_>>(), [3, 2, 1]);
    assert!(c.state().belt_open("sys.b1") && !c.state().belt_open("sys.b2"), "the miners' field lets no barge dig");
    assert_eq!(miner.work_at(&c.state()), None, "here is its work");
    // the clan here has none for its rating, another has: there; none has — here, whatever there is
    let away = |mark: i64, earth: f64, water: f64| { let m = &m; let c = &c; let barge = &barge; async move {
        put(m, c, barge, mark).await;
        m.event(mock::PILOT, "Pilot", "changed", Val::from(json!({ "clans": { "earth": { "rating": earth, "jetons": 0 }, "water": { "rating": water, "jetons": 0 } } })));
        assert!(c.wait(move |s| s.rating("earth") == earth && s.rating("water") == water, secs(5.0)).await);
    } };
    away(3, 2.0, 3.5).await;
    assert_eq!(miner.work_at(&c.state()).map(|x| x.0).as_deref(), Some("sys.st2"));
    away(4, 2.0, 1.0).await;
    assert_eq!(miner.work_at(&c.state()), None);
    // nobody's rating opens them: the nearest to it, and what it asks — in the plan of a pilot not in its barge yet
    assert_eq!(grow::unrated(&c.state()), Some(("earth".to_string(), 3.0)));
    put(&m, &c, &Pilot { rating: 2.5, ..Default::default() }, 5).await;
    let words = { let s = c.state(); grow::plan(&s, &grow::barge(&s, false).unwrap()) };
    assert!(words.contains("набрать рейтинг 3,00 у клана «Литейщики» (сейчас 2,50)"), "{words}");
}
