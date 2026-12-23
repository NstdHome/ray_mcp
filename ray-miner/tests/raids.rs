// Pirates, against the stand-in game (ray-client mock.rs): the game's notice of a raid cuts whatever step the miner is
// at — it flies to its station at once (Ship.dock, the station it unloads at); held by a scrambler it does not ask for a
// warp the game would refuse, it waits; the scrambler off — it asks again. What it read is the raid's words. The client
// knows the pirates in sight, the ships hitting the own one and the one holding it.
use ray_client::mock::{self, Mock};
use ray_client::protocol::{Entity, Fx, Motion, View};
use ray_client::{secs, val, Client};
use ray_miner::{Miner, MinerOptions};
use ray_proto::motion::Nav;
use ray_proto::Val;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// a ship in sight with its modules at work: (type, target)
fn ship(id: u32, name: &str, hull: &str, fx: &[(&str, u32)]) -> Entity {
    let motion = Motion { id, pos: [395000.0, 5000.0, 0.0], vel: [0.0; 3], vmax: 300.0, tau: 3.0, nav: Nav::default() };
    let fx = fx.iter().map(|(ty, at)| Fx { ty: (*ty).into(), target: Some(*at), start: 0.0, cycle: 4.0 }).collect();
    Entity::Ship { name: name.into(), hull: hull.into(), radius: 50.0, mass: 1.3e6, look: id, motion, fx, hp: ray_proto::protocol::HP_FULL }
}
async fn until(what: impl Fn() -> bool, secs: u64) -> bool {
    let t = Instant::now();
    while !what() && t.elapsed() < Duration::from_secs(secs) { tokio::time::sleep(Duration::from_millis(20)).await; }
    what()
}

#[tokio::test]
async fn the_client_knows_the_pirates_in_sight_the_ships_hitting_its_own_and_the_one_holding_it() {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    let me = mock::SHIP_ENTITY;
    // a pirate shooting at the own ship, another holding it, a third at someone else's; a pilot drilling a rock
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity(),
        ship(3001, "Налётчик", "npc.raider", &[("npc.gun", me)]),
        ship(3002, "Резак", "npc.raider", &[("mod.scram", me)]),
        ship(3003, "Ловчий", "npc.raider", &[("npc.gun", 3004)]),
        ship(3004, "Сосед", "hull.t", &[("mod.drill", mock::ROCK)]),
        ship(3005, "", "hull.t", &[])], ..Default::default() });
    assert!(c.wait(|s| s.in_space() && s.things().iter().filter(|t| t.kind == "ship").count() == 6, secs(5.0)).await);
    let s = c.state();
    let names = |v: Vec<ray_client::Thing>| { let mut n: Vec<String> = v.into_iter().map(|t| t.name).collect(); n.sort(); n };
    assert_eq!(names(s.pirates()), ["Ловчий", "Налётчик", "Резак"], "the hulls of npc");
    assert_eq!(names(s.attackers()), ["Налётчик", "Резак"], "a gun and a scrambler at the own ship; a drill is no harm, a gun at another ship not ours");
    assert_eq!(s.held_by().map(|t| t.name), Some("Резак".into()));
    assert!(s.is_pirate("npc.raider") && !s.is_pirate("hull.t"));
    assert_eq!(s.thing("3005").map(|t| t.name), Some(s.type_name("hull.t")), "a clan's miner has no name of its own: its hull's");
}

#[tokio::test]
async fn a_raid_cuts_the_step_it_flies_to_its_station_held_it_waits_the_scrambler_off_it_goes() {
    let m = Mock::start().await;
    let lines: Arc<Mutex<Vec<String>>> = Default::default();
    let l = lines.clone();
    let mut miner = Miner::new(MinerOptions { url: m.url.clone(), key: mock::KEY.into(), pilot: Some("Стриж".into()), missions: false, ..Default::default() });
    miner.log = Box::new(move |s| l.lock().unwrap().push(s.to_string()));
    let stop = miner.stopper();
    let run = tokio::spawn(async move { miner.run().await });
    let said = |what: &str| lines.lock().unwrap().iter().any(|l| l.contains(what));
    let docks = || m.calls().iter().filter(|(c, _)| c == "Ship.dock").count();
    assert!(until(|| m.called("Account.enter"), 5).await);
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    // at its rock: it waits to be near it (the stand-in never moves the ship) — the raid comes
    assert!(until(|| m.called("Ship.keepAtRange"), 5).await, "{:?}", m.calls());
    assert_eq!(docks(), 0);
    m.event(mock::PILOT, "Pilot", "notice", val!({ "key": "notice.raid", "args": { "who": Val::List(vec![val!({ "key": "type.npc.raider.name", "args": {} })]) }, "text": "Пираты варпают к вам: Налётчик" }));
    assert!(until(|| docks() == 1, 5).await, "it flies off at once: {:?}", m.calls());
    let dock = m.calls().into_iter().find(|(c, _)| c == "Ship.dock").unwrap().1;
    assert_eq!(dock.get("station").and_then(Val::as_int), Some(mock::STATION as i64), "to the station it unloads at (home)");
    assert!(said("Налёт: Пираты варпают к вам: Налётчик — ухожу на «Станция»"), "{:?}", lines.lock().unwrap());
    // the scrambler on it: no new ask for a warp while it holds
    m.tick(View { add: vec![ship(3001, "Налётчик", "npc.raider", &[("npc.gun", mock::SHIP_ENTITY), ("mod.scram", mock::SHIP_ENTITY)])], ..Default::default() });
    assert!(until(|| said("«Налётчик» держит глушителем — варп невозможен"), 5).await, "{:?}", lines.lock().unwrap());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(docks(), 1, "held: it waits");
    // the pirate gone (killed, left): it asks again
    m.tick(View { remove: vec![3001], ..Default::default() });
    assert!(until(|| docks() == 2, 5).await, "the scrambler off: away — {:?}", m.calls());
    stop.stop();
    let (code, s) = tokio::time::timeout(Duration::from_secs(3), run).await.expect("ends at once").unwrap();
    assert_eq!((code, s.raids, s.fled), (0, 1, 0), "a raid, not away yet: {s:?}");
}
