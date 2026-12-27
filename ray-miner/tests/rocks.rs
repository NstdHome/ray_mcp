// Which rock the miner takes and how it flies up to it, against the stand-in game (ray-client mock.rs): the nearest with
// ore that no other ship drills and no other miner of its fleet took (one Claims for the fleet); every rock taken — none
// (another belt); for a mission — only the rocks of its ore, the belts with it. It keeps at 0.7 of the drill's range from
// the rock (keepAtRange), never flies up close (approach).
use ray_client::mock::{self, Mock};
use ray_client::protocol::{Entity, Fx, Motion, View};
use ray_client::{secs, Client};
use ray_miner::{Claims, Miner, MinerOptions, KEEP};
use ray_proto::motion::Nav;
use std::time::{Duration, Instant};

fn rock(id: u32, x: f64, qty: i64) -> Entity {
    Entity::Rock { id, ty: "ore.x".into(), name: format!("Камень {id}"), pos: [x, 0.0, 0.0], radius: 200.0, qty, seed: id, belt: mock::BELT }
}
// another ship, its drill on a rock
fn driller(id: u32, at: u32) -> Entity {
    let motion = Motion { id, pos: [395000.0, 3000.0, 0.0], vel: [0.0; 3], vmax: 300.0, tau: 3.0, nav: Nav::default() };
    Entity::Ship { name: "Чужой".into(), hull: "hull.t".into(), radius: 50.0, mass: 1.3e6, look: 9, motion, fx: vec![Fx { ty: "mod.drill".into(), target: Some(at), start: 0.0, cycle: 5.0 }], hp: ray_proto::protocol::HP_FULL }
}
fn opts(url: &str, claims: &Claims) -> MinerOptions { MinerOptions { url: url.into(), key: mock::KEY.into(), pilot: Some("Стриж".into()), claims: claims.clone(), ..Default::default() } }

#[tokio::test]
async fn it_takes_the_nearest_rock_nobody_drills_or_took_and_none_when_every_one_is_taken() {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    // the ship at 380 km; rocks at 400 km (drilled by another ship), 402, 404 km, and one mined out at 390 km
    let (near, next, far, empty) = (mock::ROCK, 2002, 2003, 2004);
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity(), rock(next, 402000.0, 900), rock(far, 404000.0, 900), rock(empty, 390000.0, 0), driller(1002, near)], ..Default::default() });
    assert!(c.wait(|s| s.in_space() && s.asteroids().len() == 4, secs(5.0)).await);
    let fleet = Claims::default();
    let (a, b) = (Miner::new(opts(&m.url, &fleet)), Miner::new(opts(&m.url, &fleet)));
    let s = c.state();
    assert_eq!(s.drilled_by_others().into_iter().collect::<Vec<_>>(), vec![near]);
    let (r, n) = a.choose_rock(&s, None);
    assert_eq!((r.map(|r| r.id), n), (Some(next), 3), "the nearest nobody drills; the one mined out is no choice");
    // b took it: a takes the next one; the claims are b's, not a's
    assert!(fleet.take(next, b.id()));
    assert!(!fleet.take(next, a.id()));
    assert_eq!(a.choose_rock(&s, None).0.map(|r| r.id), Some(far));
    assert_eq!(b.choose_rock(&s, None).0.map(|r| r.id), Some(next), "its own is still its choice");
    // every rock taken: none — another belt
    assert!(fleet.take(far, b.id()));
    assert_eq!(a.choose_rock(&s, None), (None, 3));
    // let go: a's choice again
    fleet.release(next, a.id());
    assert!(a.choose_rock(&s, None).0.is_none(), "only b lets go of b's");
    fleet.release(next, b.id());
    assert_eq!(a.choose_rock(&s, None).0.map(|r| r.id), Some(next));
}

#[tokio::test]
async fn for_a_mission_only_the_rocks_of_its_ore_and_the_belts_with_it() {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    // ore Икс at 400 km, ore Игрек nearer, at 390 km
    let y = Entity::Rock { id: 2005, ty: "ore.y".into(), name: "Игрек".into(), pos: [390000.0, 0.0, 0.0], radius: 200.0, qty: 900, seed: 5, belt: mock::BELT };
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity(), y], ..Default::default() });
    assert!(c.wait(|s| s.in_space() && s.asteroids().len() == 2, secs(5.0)).await);
    let mut a = Miner::new(opts(&m.url, &Claims::default()));
    let s = c.state();
    assert_eq!(a.choose_rock(&s, None).0.map(|r| r.id), Some(2005), "any ore: the nearest");
    assert_eq!(a.choose_rock(&s, Some("ore.x")), (s.thing(&mock::ROCK.to_string()), 1), "a mission's: its ore only");
    assert_eq!(a.choose_rock(&s, Some("ore.z")), (None, 0), "none of it here — another belt");
    // the belts: the agent's one with the ore; an ore no belt has — none (the miner gives the mission up)
    let goal = |ore: &str| ray_miner::Goal { ore: ore.into(), need: 10, station: "sys.st1".into(), belt: "sys.b1".into(), place: false };
    assert_eq!(a.choose_belt(&s, Some(&goal("ore.x"))).map(|b| b.key).ok(), Some("sys.b1".into()));
    assert!(a.choose_belt(&s, Some(&goal("ore.y"))).unwrap_err().message.contains("Руды «Руда Игрек» нет ни в одном поясе"));
    // no mission held — no goal
    assert_eq!(a.goal(&s, "sys.st1"), None);
}

#[tokio::test]
async fn a_belt_out_of_one_ore_is_still_the_one_for_another() {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    assert!(c.wait(|s| s.in_space() && s.asteroids().len() == 1, secs(5.0)).await);
    let mut a = Miner::new(opts(&m.url, &Claims::default()));
    let s = c.state();
    let goal = |ore: &str| ray_miner::Goal { ore: ore.into(), need: 10, station: "sys.st1".into(), belt: "sys.b1".into(), place: false };
    // the agent's belt mined out of Зет: a mission for it has nowhere to go, one for Икс goes there still, and so does a
    // miner without one
    a.found_empty("sys.b1", Some("ore.z"));
    assert!(a.nowhere(&s, Some(&goal("ore.z"))).unwrap().contains("Ни в одном поясе с рудой «Руда Зет»"));
    assert_eq!(a.nowhere(&s, Some(&goal("ore.x"))), None);
    assert_eq!(a.choose_belt(&s, Some(&goal("ore.x"))).map(|b| b.key).ok(), Some("sys.b1".into()));
    assert_eq!(a.nowhere(&s, None), None);
    // no rock at all it may mine there: no mission's either
    a.found_empty("sys.b1", None);
    assert!(a.nowhere(&s, Some(&goal("ore.x"))).unwrap().contains("Ни в одном поясе с рудой «Руда Икс»"));
    // looked anew for Икс: its marks and the one of no rock at all go, Зет's stays
    assert_eq!(a.choose_belt(&s, Some(&goal("ore.x"))).map(|b| b.key).ok(), Some("sys.b1".into()));
    assert_eq!(a.nowhere(&s, Some(&goal("ore.x"))), None);
    assert!(a.nowhere(&s, Some(&goal("ore.z"))).is_some());
}

#[tokio::test]
async fn it_keeps_at_its_distance_from_the_rock_and_lets_it_go_when_stopped() {
    let m = Mock::start().await;
    let fleet = Claims::default();
    let mut miner = Miner::new(opts(&m.url, &fleet));
    miner.log = Box::new(|m| eprintln!("{m}"));
    let (stop, me) = (miner.stopper(), miner.id());
    let run = tokio::spawn(async move { miner.run().await });
    let t = Instant::now();
    while !m.called("Account.enter") && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(20)).await; }
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    let t = Instant::now();
    while !m.called("Ship.keepAtRange") && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(20)).await; }
    let calls = m.calls();
    let keep = calls.iter().find(|(c, _)| c == "Ship.keepAtRange").map(|x| x.1.clone()).expect("keepAtRange");
    assert_eq!(keep.get("target").and_then(|v| v.as_int()), Some(mock::ROCK as i64));
    // the drill's range 12 km: kept at 0.7 of it
    assert_eq!(keep.get("range").and_then(|v| v.as_f64()), Some((12000.0 * KEEP).round()));
    assert!(!m.called("Ship.approach"), "never up close: {calls:?}");
    assert!(!fleet.take(mock::ROCK, me + 1_000_000), "the rock is the miner's while it is at it");
    stop.stop();
    let _ = tokio::time::timeout(Duration::from_secs(3), run).await.expect("ends at once");
    assert!(fleet.take(mock::ROCK, me + 1_000_000), "let go when stopped");
}

#[tokio::test]
async fn a_missions_ore_out_everywhere_it_digs_another_meanwhile_and_goes_back_when_a_rock_of_it_is_in_sight() {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    assert!(c.wait(|s| s.in_space() && s.asteroids().len() == 1, secs(5.0)).await);
    let mut a = Miner::new(opts(&m.url, &Claims::default()));
    let g = ray_miner::Goal { ore: "ore.z".into(), need: 10, station: "sys.st1".into(), belt: "sys.b1".into(), place: false };
    a.found_empty("sys.b1", Some("ore.z"));
    {
        let s = c.state();
        assert_eq!(a.aim(&s, Some(&g)), Some(g.clone()), "the mission's own ore, till told otherwise");
        // Зет out: Икс is dug for the missions to come, as much as the hold takes
        assert_eq!(a.dig_aside(&s, &g).as_deref(), Some("ore.x"));
        let aim = a.aim(&s, Some(&g)).unwrap();
        assert_eq!((aim.ore.as_str(), aim.need, aim.station.as_str()), ("ore.x", i64::MAX, "sys.st1"));
        // the agents: the one whose ore is out is asked last; not known what it asks — the highest first
        let earth = s.clan("earth").unwrap();
        let mut agents: Vec<_> = Miner::for_ship(&s, &earth).into_iter().map(|a| (earth.clone(), a)).collect();
        let levels = |x: &[(ray_client::Clan, ray_client::Agent)]| x.iter().map(|a| a.1.level).collect::<Vec<_>>();
        a.ask_order(&s, None, &mut agents);
        assert_eq!(levels(&agents), [2, 1]);
        a.asked("earth", 2, "ore.z", 100);
        a.asked("earth", 1, "ore.x", 100);
        a.ask_order(&s, None, &mut agents);
        assert_eq!(levels(&agents), [1, 2]);
    }
    // a rock of Зет grown back in sight: the mission's again
    let z = Entity::Rock { id: 2006, ty: "ore.z".into(), name: "Зет".into(), pos: [402000.0, 0.0, 0.0], radius: 200.0, qty: 900, seed: 6, belt: mock::BELT };
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity(), z], ..Default::default() });
    assert!(c.wait(|s| s.asteroids().len() == 2, secs(5.0)).await);
    let s = c.state();
    assert_eq!(a.aim(&s, Some(&g)), Some(g.clone()));
    assert_eq!(a.nowhere(&s, Some(&g)), None);
    // the other one out as well: nothing to dig — it rests
    assert_eq!(a.dig_aside(&s, &g).as_deref(), Some("ore.x"));
    let x = ray_miner::Goal { ore: "ore.x".into(), ..g };
    assert_eq!(a.dig_aside(&s, &x), None);
}

// the pilot's mission for a barge, its ore at a mine of its own (its mark — 3001)
fn mine_mission() -> ray_proto::Val {
    ray_proto::val!({ "clan": "earth", "level": 3, "kind": "mine", "ore": "ore.x", "qty": 1230, "belt": "sys.b1", "beltName": "Пояс", "reward": 450, "min": 30, "takenAt": 1000, "until": 86401000,
        "site": { "pos": [900000.0, 0.0, 0.0], "done": false, "failed": false } })
}
fn mine_mark() -> ray_proto::Val {
    ray_proto::Val::List(vec![ray_proto::val!({ "id": 3001, "kind": "mine", "level": 3, "sys": "sys", "pos": [900000.0, 0.0, 0.0], "mine": true, "security": 0.6 })])
}

#[tokio::test]
async fn a_missions_own_mine_goes_first_and_the_belts_once_it_is_dug_out() {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    m.tick(View { reset: true, add: vec![mock::ship_entity()], ..Default::default() });
    m.event(mock::PILOT, "Pilot", "changed", ray_proto::val!({ "mission": mine_mission(), "places": mine_mark() }));
    assert!(c.wait(|s| s.in_space() && s.my_place().is_some(), secs(5.0)).await);
    let mut a = Miner::new(opts(&m.url, &Claims::default()));
    let s = c.state();
    let g = a.goal(&s, "sys.st1").expect("a goal");
    assert_eq!((g.ore.as_str(), g.need, g.place), ("ore.x", 1230, true));
    // no rock of it in any belt: the mine is still there
    a.found_empty("sys.b1", Some("ore.x"));
    assert!(a.place_left(&s, Some(&g)));
    assert_eq!(a.nowhere(&s, Some(&g)), None);
    // dug out as well: nowhere; the belt grown back — there
    a.found_empty("место 3001", Some("ore.x"));
    assert!(!a.place_left(&s, Some(&g)));
    assert!(a.nowhere(&s, Some(&g)).is_some());
    // a miner told its belt goes to a mine by that belt only
    let told = |belt: &str| Miner::new(MinerOptions { belt: Some(belt.into()), ..opts(&m.url, &Claims::default()) });
    assert!(told("sys.b1").place_left(&s, Some(&g)) && told("пояс").place_left(&s, Some(&g)));
    assert!(!told("sys.b2").place_left(&s, Some(&g)));
}

#[tokio::test]
async fn it_warps_to_the_mine_by_the_missions_mark() {
    let m = Mock::start().await;
    let mut miner = Miner::new(opts(&m.url, &Claims::default()));
    miner.log = Box::new(|m| eprintln!("{m}"));
    let stop = miner.stopper();
    let run = tokio::spawn(async move { miner.run().await });
    let t = Instant::now();
    while !m.called("Account.enter") && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(20)).await; }
    m.event(mock::PILOT, "Pilot", "changed", ray_proto::val!({ "mission": mine_mission(), "places": mine_mark() }));
    m.tick(View { reset: true, add: vec![mock::ship_entity()], ..Default::default() });
    let t = Instant::now();
    while !m.called("Ship.warpTo") && t.elapsed() < Duration::from_secs(5) { tokio::time::sleep(Duration::from_millis(20)).await; }
    let to = m.calls().iter().find(|(c, _)| c == "Ship.warpTo").and_then(|x| x.1.get("target").and_then(|v| v.as_int()));
    stop.stop();
    let _ = tokio::time::timeout(Duration::from_secs(3), run).await.expect("ends at once");
    assert_eq!(to, Some(3001));
}
