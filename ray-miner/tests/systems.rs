// The systems and the gates, as the bots know them, against the stand-in game (ray-client mock.rs) with a set of four systems:
// sys (0.9, the pilot's) — mid (0.6) — low (0.4) — wild (0.0, no station). The way is the fewest jumps, through none the key may
// not enter — a way out of a dangerous system to a safer one is never shut; the mission's ore is looked for in this system
// first, then where the mission is; a belt asked far away — its base is the station nearest to it.
use ray_client::mock::{self, Mock};
use ray_client::protocol::View;
use ray_client::{secs, Client};
use ray_miner::{Goal, Miner, MinerOptions};
use ray_proto::Val;
use serde_json::json;

async fn world() -> (Mock, Client) {
    let m = Mock::start().await;
    let c = Client::connect(&m.url).await.unwrap();
    c.login_key(mock::KEY, None).await.unwrap();
    c.enter(None).await.unwrap();
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    assert!(c.wait(|s| s.in_space(), secs(5.0)).await);
    let set = json!({
        "setting": [{ "id": "rules", "warpMin": 150000 }, { "id": "start", "system": "sys", "station": "sys.st1" }],
        "type": [{ "id": "ore.x", "cat": "ore", "name": "Икс" }, { "id": "ore.far", "cat": "ore", "name": "Дальняя" }, { "id": "ore.none", "cat": "ore", "name": "Нигде" }],
        "race": [{ "id": "earth", "home": "sys.st1", "hull": "hull.t" }],
        "system": [{ "id": "sys", "name": "Своя", "security": 0.9 }, { "id": "mid", "name": "Средняя", "security": 0.6 }, { "id": "low", "name": "Нижняя", "security": 0.4 }, { "id": "wild", "name": "Дикая", "security": 0 }],
        "gate": [{ "id": "sys.g1", "name": "В Среднюю", "to": "mid.g1", "system": "sys" }, { "id": "mid.g1", "name": "В Свою", "to": "sys.g1", "system": "mid" },
            { "id": "mid.g2", "name": "В Нижнюю", "to": "low.g1", "system": "mid" }, { "id": "low.g1", "name": "В Среднюю", "to": "mid.g2", "system": "low" },
            { "id": "low.g2", "name": "В Дикую", "to": "wild.g1", "system": "low" }, { "id": "wild.g1", "name": "В Нижнюю", "to": "low.g2", "system": "wild" }],
        "station": [{ "id": "sys.st1", "name": "Станция", "system": "sys" }, { "id": "mid.st1", "name": "Середина", "system": "mid" }, { "id": "low.st1", "name": "Низина", "system": "low" }],
        "belt": [{ "id": "sys.b1", "name": "Пояс", "system": "sys", "ores": { "ore.x": 1 } }, { "id": "mid.b1", "name": "Средний", "system": "mid", "ores": { "ore.x": 1, "ore.far": 1 } },
            { "id": "low.b1", "name": "Нижний", "system": "low", "ores": { "ore.far": 1 } }, { "id": "wild.b1", "name": "Дикий", "system": "wild", "ores": { "ore.far": 1 } }]
    });
    if let Val::Map(m) = &mut c.state().info { for (k, v) in m.iter_mut() { if k == "content" { *v = Val::from(set.clone()); } } }
    (m, c)
}
fn miner(belt: Option<&str>) -> Miner { Miner::new(MinerOptions { belt: belt.map(str::to_string), ..Default::default() }) }
fn goal(ore: &str, belt: &str) -> Goal { Goal { ore: ore.into(), need: 10, station: "mid.st1".into(), belt: belt.into(), place: false } }

#[tokio::test]
async fn the_way_is_the_fewest_jumps_and_a_keys_limit_shuts_only_the_way_down() {
    let (m, c) = world().await;
    // (one look at the state at a time: it is locked while looked at)
    let way = |to: &str| c.state().route(to);
    assert_eq!(way("sys"), Some(vec![]));
    assert_eq!(way("wild").unwrap(), ["sys.g1", "mid.g2", "low.g2"]);
    assert_eq!(way("nowhere"), None);
    {
        let s = c.state();
        assert_eq!((s.station_near("wild").as_deref(), s.station_near("mid").as_deref()), (Some("low.st1"), Some("mid.st1")));
        assert_eq!((s.place_name("low.b1"), s.place_name("mid"), s.home_key().as_deref()), ("Нижний".into(), "Средняя".into(), Some("sys.st1")));
    }
    // a key let no lower than 0.5: the middle — yes, below — no; out of the wild one — always
    m.event(mock::ACCOUNT, "Account", "changed", Val::from(json!({ "rights": { "safe": 0.5 } })));
    assert!(c.wait(|s| s.rights().is_some_and(|r| r.safe == Some(0.5)), secs(5.0)).await);
    assert_eq!(way("mid").map(|w| w.len()), Some(1));
    assert_eq!(way("low"), None);
    assert_eq!(c.state().route_from("wild", "sys").map(|w| w.len()), Some(3));
}

#[tokio::test]
async fn the_ore_is_looked_for_here_then_where_the_mission_is_never_in_a_system_less_safe() {
    let (_m, c) = world().await;
    let s = c.state();
    let mut a = miner(None);
    assert_eq!(a.away(&s, Some(&goal("ore.x", "mid.b1"))), None, "its ore is here too");
    a.found_empty("sys.b1", Some("ore.x"));
    assert_eq!(a.away(&s, Some(&goal("ore.x", "mid.b1"))).as_deref(), Some("mid.b1"), "here it is out: the mission's own belt");
    assert_eq!(a.nowhere(&s, Some(&goal("ore.x", "mid.b1"))), None);
    assert_eq!(a.away(&s, Some(&goal("ore.far", "mid.b1"))).as_deref(), Some("mid.b1"));
    a.found_empty("mid.b1", Some("ore.far"));
    assert_eq!(a.away(&s, Some(&goal("ore.far", "mid.b1"))), None, "the ones left are less safe than the mission's");
    assert_eq!(a.away(&s, Some(&goal("ore.far", "low.b1"))).as_deref(), Some("low.b1"), "a mission taken there");
    assert_eq!(a.away(&s, Some(&goal("ore.none", "mid.b1"))), None);
    // no mission: here, as long as a belt here lets it dig, empty or not
    a.found_empty("sys.b1", None);
    assert_eq!(a.away(&s, None), None);
    // a belt asked: by its key or name, wherever it is
    assert_eq!((miner(Some("wild.b1")).away(&s, None).as_deref(), miner(Some("нижний")).away(&s, None).as_deref(), miner(Some("sys.b1")).away(&s, None)), (Some("wild.b1"), Some("low.b1"), None));
}
