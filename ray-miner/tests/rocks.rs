// Which rock the miner takes and how it flies up to it, against the stand-in game (ray-client mock.rs): the nearest with
// ore that no other ship drills and no other miner of its fleet took (one Claims for the fleet); every rock taken — none
// (another belt). It keeps at 0.7 of the drill's range from the rock (keepAtRange), never flies up close (approach).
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
    Entity::Ship { name: "Чужой".into(), hull: "hull.t".into(), radius: 50.0, mass: 1.3e6, look: 9, motion, fx: vec![Fx { ty: "mod.drill".into(), target: Some(at), start: 0.0, cycle: 5.0 }] }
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
    let (r, n) = a.choose_rock(&s);
    assert_eq!((r.map(|r| r.id), n), (Some(next), 3), "the nearest nobody drills; the one mined out is no choice");
    // b took it: a takes the next one; the claims are b's, not a's
    assert!(fleet.take(next, b.id()));
    assert!(!fleet.take(next, a.id()));
    assert_eq!(a.choose_rock(&s).0.map(|r| r.id), Some(far));
    assert_eq!(b.choose_rock(&s).0.map(|r| r.id), Some(next), "its own is still its choice");
    // every rock taken: none — another belt
    assert!(fleet.take(far, b.id()));
    assert_eq!(a.choose_rock(&s), (None, 3));
    // let go: a's choice again
    fleet.release(next, a.id());
    assert!(a.choose_rock(&s).0.is_none(), "only b lets go of b's");
    fleet.release(next, b.id());
    assert_eq!(a.choose_rock(&s).0.map(|r| r.id), Some(next));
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
