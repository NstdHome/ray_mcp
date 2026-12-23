// The bots' client against a stand-in game (ray-client mock.rs, on ray-proto alone — no game code here): it says the
// protocol's version, signs in with an API key and enters a pilot by name, keeps the objects and merges their changes,
// hears the game's notices, flies what the pilot knows as the sender flies it (the check sums match; a wrong one asks
// for the view anew), and says plainly when it is refused: an old version, a bad key, a connection gone.
use ray_client::mock::{self, Mock};
use ray_client::protocol::{Turn, View, PROTOCOL_VERSION};
use ray_client::{secs, Client, Options};
use ray_proto::motion::{Mode, Nav};
use ray_proto::Val;

// a value written as JSON (nested lists and maps)
macro_rules! j { ($($t:tt)+) => { ray_proto::Val::from(serde_json::json!($($t)+)) } }

async fn signed_in(m: &Mock) -> Client {
    let c = Client::connect(&m.url).await.expect("connect");
    c.login_key(mock::KEY, None).await.expect("the key");
    c
}

#[tokio::test]
async fn it_says_its_version_signs_in_by_key_and_enters_a_pilot_by_name() {
    let m = Mock::start().await;
    let c = Client::connect(&format!("{}?lang=en", m.url)).await.expect("connect");
    assert_eq!(m.queries.lock().unwrap().last().unwrap(), &format!("lang=en&v={PROTOCOL_VERSION}"));
    assert!(c.state().lobby().is_some());
    // a bad key: the server's own code and key, not a client's guess
    let e = c.login_key("ray_wrong", None).await.unwrap_err();
    assert_eq!((e.code.as_str(), e.key.as_str()), ("bad_key", "key.bad"));
    c.login_key(mock::KEY, None).await.unwrap();
    // a pilot by name, in any case; one that waits for a subscription is not picked without asking
    assert_eq!(c.pick_pilot(None).unwrap().get("id").and_then(Val::as_str), Some("p1"));
    assert_eq!(c.pick_pilot(Some("ВОРОН")).unwrap().get("id").and_then(Val::as_str), Some("p2"));
    assert_eq!(c.pick_pilot(Some("Нет")).unwrap_err().code, "no_pilot");
    assert_eq!(c.enter(Some("ворон")).await.unwrap_err().code, "pilot_locked");
    c.enter(Some("стриж")).await.expect("enter");
    assert!(m.called("Account.enter"));
    let s = c.state();
    assert_eq!(s.pilot().unwrap().str("name"), "Стриж");
    assert_eq!(s.me(), Some(mock::SHIP_ENTITY));
    // the content came with HELLO: the cargo's volume and fill, the drills, the home station
    assert_eq!(s.volume_of(s.cargo()), 25.0);
    assert_eq!(s.cargo_fill(), 0.25);
    assert_eq!(s.drills().len(), 1);
    assert_eq!(s.type_name("mod.drill"), "Бур");
    assert_eq!(s.home_station().map(|h| h.key), Some("sys.st1".into()));
    assert_eq!(s.celestial("sys.b1").map(|b| b.id), Some(mock::BELT));
}

#[tokio::test]
async fn it_is_connected_once_the_lobby_is_here_not_at_hello() {
    // the server sends HELLO and the Lobby in two packets; the login is the Lobby's call, so a client let go between the
    // two would be told «no such object» by itself
    let m = Mock::start_late(std::time::Duration::from_millis(300)).await;
    let c = Client::connect(&m.url).await.expect("connect");
    assert!(c.state().lobby().is_some());
    c.login_key(mock::KEY, None).await.expect("the key");
    // the Lobby never comes: said as no connection, not a client that can do nothing
    let m = Mock::start_late(secs(30.0)).await;
    let e = Client::connect_with(&m.url, Options { connect_timeout: secs(0.3), ..Options::default() }).await.err().expect("no lobby");
    assert_eq!(e.code, "offline");
}

#[tokio::test]
async fn it_flies_what_the_pilot_knows_as_the_sender_does_and_asks_anew_when_it_differs() {
    let m = Mock::start().await;
    let c = signed_in(&m).await;
    c.enter(None).await.unwrap();
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    assert!(c.wait(|s| s.in_space(), secs(5.0)).await);
    // an order: the ship approaches the rock; the sums the sender counts are the client's to the bit
    let nav = Nav::at(Mode::Approach, mock::ROCK);
    m.tick(View { mv: vec![Turn { id: mock::SHIP_ENTITY, at: 0, nav: Some(nav), vmax: None, tau: None }], sum: Some(0), ..Default::default() });
    for _ in 0..20 { m.tick(View { sum: Some(0), ..Default::default() }); }
    assert!(c.wait(|s| s.ticks >= 22, secs(5.0)).await);
    {
        let s = c.state();
        assert_eq!((s.sums, s.lost), (21, 0), "every check matched");
        let rock = s.thing(&mock::ROCK.to_string()).expect("the rock in view");
        assert!(s.distance_to(&rock) < 19_800.0, "it flew towards the rock: {}", s.distance_to(&rock));
        assert_eq!(s.asteroids().len(), 1);
    }
    // a sum that does not match: the flight is lost, the client asks for the view anew itself (Ship.resync)
    m.send(ray_client::protocol::Pkt::tick(100, View { sum: Some(12345), ..Default::default() }));
    assert!(c.wait(|s| s.lost > 0, secs(5.0)).await);
    c.sync().await;
    assert!(m.called("Ship.resync"));
    // docked: the ship's entity gone — nothing in view any more
    m.event(mock::SHIP, "Ship", "changed", j!({ "entity": Val::Null }));
    assert!(c.wait(|s| s.mirror.ships.is_empty() && s.me().is_none(), secs(5.0)).await);
}

// The clans came with HELLO: whose agents sit at the home station, which of them gives the pilot a mission (the highest
// level offered whose rating it has); the pilot's rating, money and mission are its state's; an asteroid says its ore.
#[tokio::test]
async fn the_clans_their_agents_and_the_pilots_mission() {
    let m = Mock::start().await;
    let c = signed_in(&m).await;
    c.enter(None).await.unwrap();
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    assert!(c.wait(|s| s.in_space(), secs(5.0)).await);
    {
        let s = c.state();
        let k = s.clan_at("sys.st1").expect("a clan at the home station");
        assert_eq!((k.id.as_str(), k.agents.len()), ("earth", 3));
        assert_eq!([1, 3, 11, 22, 100, 101].map(|n| k.money_text(n)), ["1 слиток", "3 слитка", "11 слитков", "22 слитка", "100 слитков", "101 слиток"]);
        assert!(s.clan_at("sys.b1").is_none());
        assert_eq!((s.rating("earth"), s.money("earth"), s.rating("water")), (1.5, 40, 0.0));
        let a = s.agent_for(&k).expect("an agent");
        assert_eq!((a.level, a.name.as_str(), a.reward), (2, "Плавильщик", 200), "level 2 is open at 1.5, level 3 asks 3");
        assert_eq!(k.agents.iter().map(|a| (a.fleet.as_str(), a.place)).collect::<Vec<_>>(), [("miner", false), ("miner", false), ("barge", true)]);
        assert_eq!(s.mission(), None);
        assert_eq!(s.belts_with("ore.x"), ["sys.b1"]);
        assert!(s.belts_with("ore.y").is_empty());
        // (the field only miners dig: the starting ship is one)
        assert_eq!((s.fleet().as_str(), s.belt_digs("sys.b1"), s.belt_digs("sys.b2")), ("miner", true, true));
        assert_eq!(s.thing(&mock::ROCK.to_string()).map(|r| r.ore), Some("ore.x".into()));
    }
    m.event(mock::PILOT, "Pilot", "changed", j!({ "mission": { "clan": "earth", "level": 2, "kind": "mine", "ore": "ore.x", "qty": 380, "belt": "sys.b1", "beltName": "Пояс", "reward": 200, "min": 20, "takenAt": 1000, "until": 86401000 } }));
    assert!(c.wait(|s| s.mission().is_some(), secs(5.0)).await);
    let mission = c.state().mission().unwrap();
    assert_eq!((mission.clan.as_str(), mission.ore.as_str(), mission.qty, mission.belt.as_str(), mission.reward), ("earth", "ore.x", 380, "sys.b1", 200));
    assert!(!mission.has_place(), "a belt's: no place of its own");
    // a barge's: its ore at a mine of the mission's own, its mark among the places
    m.event(mock::PILOT, "Pilot", "changed", j!({ "mission": { "clan": "earth", "level": 3, "kind": "mine", "ore": "ore.x", "qty": 1230, "belt": "sys.b1", "beltName": "Пояс", "reward": 450, "min": 30, "takenAt": 1000, "until": 86401000,
        "site": { "pos": [500000.0, 0.0, 0.0], "wave": 0, "waves": 0, "alive": 0, "open": false, "depot": 0, "left": 0, "miners": 0, "running": false, "done": false, "failed": false } },
        "places": [{ "id": 3001, "kind": "mine", "level": 3, "sys": "sys", "pos": [500000.0, 0.0, 0.0], "mine": true, "security": 0.6 }] }));
    assert!(c.wait(|s| s.mission().is_some_and(|m| m.level == 3), secs(5.0)).await);
    {
        let s = c.state();
        let own = s.mission().unwrap();
        assert!(own.has_place() && !own.is_combat() && !own.done());
        assert_eq!(s.my_place().map(|p| (p.id, p.kind)), Some((3001, "mine".to_string())));
    }
    m.event(mock::PILOT, "Pilot", "changed", j!({ "mission": Val::Null }));
    assert!(c.wait(|s| s.mission().is_none(), secs(5.0)).await, "handed in: none");
}

#[tokio::test]
async fn changes_merge_notices_are_heard_and_a_kick_is_kept() {
    let m = Mock::start().await;
    let c = signed_in(&m).await;
    c.enter(None).await.unwrap();
    m.event(mock::CARGO, "Inventory", "changed", j!({ "items": [{ "id": "i1", "type": "ore.x", "qty": 90 }] }));
    m.event(mock::PILOT, "Pilot", "notice", j!({ "key": "cargo.full", "args": { "n": 1 }, "text": "Трюм полон" }));
    assert!(c.wait(|s| s.notices.len() == 1 && s.cargo_fill() > 0.85, secs(5.0)).await);
    {
        let s = c.state();
        let n = &s.notices[0];
        assert_eq!((n.seq, n.key.as_str(), n.text.as_str()), (1, "cargo.full", "Трюм полон"));
        assert_eq!(s.cargo().unwrap().get("capacity").and_then(Val::as_int), Some(100), "the rest of the state kept");
    }
    assert!(c.take_events().iter().any(|e| e.cls == "Pilot" && e.name == "notice"));
    m.event(mock::LOBBY, "Lobby", "kicked", j!({ "key": "net.kicked", "args": {}, "text": "Пилот вошёл с другого устройства" }));
    assert!(c.wait(|s| s.kicked.is_some(), secs(5.0)).await);
}

#[tokio::test]
async fn refusals_are_said_plainly_an_old_version_and_a_connection_gone() {
    let m = Mock::start().await;
    // a client of another version: the server's close says so, with the versions
    let e = Client::connect(&format!("{}?v=1", m.url)).await.err().expect("refused");
    assert_eq!((e.code.as_str(), e.key.as_str()), ("version", "net.version"));
    assert_eq!(e.value.get("args").and_then(|a| a.get("server")).and_then(Val::as_int), Some(PROTOCOL_VERSION));
    // the connection gone: a waiting call and a wait end with «disconnected», not a hang
    let c = signed_in(&m).await;
    m.close(1001, "going away");
    assert!(c.wait(|s| s.closed.is_some(), secs(5.0)).await);
    assert_eq!(c.call("Lobby", "setLang", j!({ "lang": "en" })).await.unwrap_err().code, "disconnected");
    assert_eq!(c.until(|s| s.in_space(), secs(5.0)).await.unwrap_err().code, "disconnected");
    // and nobody there at all
    let e = Client::connect("ws://127.0.0.1:9/ws").await.err().expect("offline");
    assert_eq!(e.code, "offline");
}
