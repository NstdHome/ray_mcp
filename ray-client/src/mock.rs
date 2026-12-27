// A small stand-in for the game server, on ray-proto alone: the bots' side (this client, ray-mcp) is tested against it
// without the game's own code. It speaks the protocol as the server does — the version asked in the address, HELLO with
// a schema and a little content, the lobby, an API key, a pilot with its ship, cargo, a drill and a station — answers the
// calls a bot makes, and sends what a test tells it (ticks, events, a close). A test sees the calls it got: `calls()`.
//
//   let m = Mock::start().await;                 // ws://127.0.0.1:port/ws
//   let c = Client::connect(&m.url).await?;
//   m.tick(view);                                // a tick's view, its check sum counted by the mock's own mirror
// a value written as JSON (nested lists and maps)
macro_rules! j { ($($t:tt)+) => { ray_proto::Val::from(serde_json::json!($($t)+)) } }
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use ray_proto::mirror::Mirror;
use ray_proto::motion::{Nav, Rules, Target};
use ray_proto::protocol::{version_asked, version_refusal, ClassSchema, Entity, Motion, Pkt, View, CLOSE_VERSION, PROTOCOL_VERSION};
use ray_proto::val::Val;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

pub const KEY: &str = "ray_good_key";
pub const SHIP_ENTITY: u32 = 1001;
pub const ROCK: u32 = 2001;
pub const STATION: u32 = 1;
pub const BELT: u32 = 2;
const CLASSES: [(&str, &[&str], &[&str]); 7] = [
    ("Lobby", &["loginGoogle", "loginKey", "loginToken", "register", "setLang"], &["kicked"]),
    ("Account", &["createKey", "createPilot", "deletePilot", "dropKey", "enter", "leave", "linkGoogle", "setKey", "train", "unlinkGoogle"], &["changed"]),
    ("Pilot", &["cheat", "chooseRace", "missionDecline", "missionDone", "missionDrop", "missionTake", "rename", "sellOre", "trainPay"], &["acted", "changed", "notice"]),
    ("Ship", &["alignTo", "approach", "dock", "jump", "keepAtRange", "lock", "moveTo", "orbit", "resync", "setSpeed", "stop", "unlock", "warpTo"], &["changed"]),
    ("Module", &["activate", "deactivate"], &["changed"]),
    ("Inventory", &["move"], &["changed"]),
    ("Station", &["board", "undock"], &["changed"]),
];
// the objects' ids on the connection
pub const LOBBY: u32 = 1;
pub const ACCOUNT: u32 = 2;
pub const PILOT: u32 = 3;
pub const SHIP: u32 = 4;
pub const MODULE: u32 = 5;
pub const CARGO: u32 = 6;
pub const STATION_OBJ: u32 = 7;
pub const HANGAR: u32 = 8;

enum Cmd {
    Send(Pkt),
    Tick(View),
    Close(u16, String),
}

/// The stand-in server: several connections; what a test sends goes to the latest one.
pub struct Mock {
    pub url: String,
    cmd: Arc<Mutex<Vec<mpsc::UnboundedSender<Cmd>>>>,
    calls: Arc<Mutex<Vec<(String, Val)>>>,
    /// the queries the sockets were opened with
    pub queries: Arc<Mutex<Vec<String>>>,
}

pub fn rules() -> Val { j!({ "id": "rules", "grid": 250000, "warpMin": 150000, "warpAlign": 0.75, "warpCone": 10, "warpExit": 100, "warpBrake": 0.5, "approach": 50 }) }

/// the content a HELLO carries: the rules of flight, two ores, a drill, a hull, a race and its home, a belt of ore Икс, a field of ore Эм
/// only miners dig;
/// a pirate's hull (npc), its gun and a scrambler; a fighter's: two frigates (Клинок: three big slots, +25 % damage, the
/// power for a repair and two lasers; Шило: two), a laser, a shield booster, an armour repairer, the skills (the
/// technique asks Фрегаты I, the barges — Добыча III), two barges (one of another race, cheaper) and the setting «combat» with its levels' pilots (the third's — of a cruiser, which nobody sells)
pub fn content() -> Val {
    j!({
        "setting": [rules(), { "id": "start", "system": "sys", "station": "sys.st1" },
            { "id": "skills", "base": 10, "free": 10, "cap": 20, "levels": [200, 1000, 5000, 25000, 125000],
              "attrs": [{ "id": "hand", "name": "Сноровка" }, { "id": "will", "name": "Выдержка" }, { "id": "calc", "name": "Расчёт" }] },
            { "id": "combat", "gate": "npc.gate", "bunker": "npc.bunker", "gateRange": 2500, "levels": [
                { "lv": 1, "pilot": { "fleet": "frigate", "skills": { "lasers": 1, "shield": 1 }, "tech": 2 } },
                { "lv": 2, "pilot": { "fleet": "frigate", "skills": { "lasers": 2, "shield": 2 }, "tech": 2 } },
                { "lv": 3, "pilot": { "fleet": "cruiser", "skills": { "lasers": 3, "shield": 3 }, "tech": 3 } }
            ] },
            { "id": "pirates", "orbit": 1500 }],
        "type": [
            { "id": "ore.x", "cat": "ore", "name": "Руда Икс", "volume": 1 },
            { "id": "ore.y", "cat": "ore", "name": "Руда Игрек", "volume": 1 },
            { "id": "ore.z", "cat": "ore", "name": "Руда Зет", "volume": 1 },
            { "id": "ore.m", "cat": "ore", "name": "Руда Эм", "volume": 1 },
            { "id": "mod.drill", "cat": "module", "name": "Бур", "short": "Бур", "volume": 5, "yield": 10, "range": 12000, "cycle": 5, "slot": "big", "power": 15, "cpu": 20 },
            { "id": "hull.t", "cat": "hull", "name": "Таран", "volume": 1000, "cargo": 100 },
            { "id": "npc.raider", "cat": "hull", "name": "Налётчик", "cls": "пиратский фрегат", "npc": true, "volume": 1000 },
            { "id": "npc.gun", "cat": "module", "name": "Пиратский лазер", "npc": true, "damage": 160, "cycle": 4, "range": 15000 },
            { "id": "mod.scram", "cat": "module", "name": "Варп-глушитель", "noWarp": true, "range": 9000, "cycle": 5 },
            { "id": "hull.f", "cat": "hull", "name": "Клинок", "race": "earth", "fleet": "frigate", "volume": 2500, "slots": { "big": 3, "medium": 1 }, "mul": { "damageK": 1.25 },
              "power": 80, "cpu": 120, "shield": 1200, "armor": 900, "structure": 900, "needs": [["tech-earth", 1]] },
            { "id": "hull.f2", "cat": "hull", "name": "Шило", "race": "earth", "fleet": "frigate", "volume": 2500, "slots": { "big": 2, "medium": 2 }, "power": 100, "cpu": 120,
              "shield": 1000, "armor": 800, "structure": 800, "needs": [["tech-earth", 1]] },
            { "id": "mod.laser", "cat": "module", "name": "Лазерная пушка", "short": "Лазер", "slot": "big", "damage": 160, "cycle": 4, "range": 15000, "power": 26, "cpu": 24, "needs": [["lasers", 1]] },
            { "id": "mod.shieldbst", "cat": "module", "name": "Щит-ускоритель", "slot": "medium", "shieldRep": 200, "cycle": 5, "power": 18, "cpu": 28, "needs": [["shield", 1]] },
            { "id": "mod.armorrep", "cat": "module", "name": "Ремонт брони", "slot": "medium", "armorRep": 300, "cycle": 12, "power": 20, "cpu": 20, "needs": [["armor", 1]] },
            { "id": "hull.b", "cat": "hull", "name": "Дробилка", "race": "earth", "fleet": "barge", "volume": 9000, "cargo": 1500, "slots": { "big": 3, "medium": 2 }, "power": 120, "cpu": 200 },
            { "id": "hull.b2", "cat": "hull", "name": "Губка", "race": "water", "fleet": "barge", "volume": 9000, "cargo": 800, "slots": { "big": 3, "medium": 3 }, "power": 150, "cpu": 240 },
            { "id": "hull.b3", "cat": "hull", "name": "Сито", "race": "air", "fleet": "barge", "volume": 9000, "cargo": 1500, "slots": { "big": 3, "medium": 2 }, "power": 120, "cpu": 200 },
            { "id": "book.barge", "cat": "book", "name": "Книга: Баржи", "volume": 1 },
            { "id": "book.lasers", "cat": "book", "name": "Книга: Лазеры", "volume": 1 },
            { "id": "book.shield", "cat": "book", "name": "Книга: Щиты", "volume": 1 },
            { "id": "book.armor", "cat": "book", "name": "Книга: Броня", "volume": 1 },
            { "id": "book.frig", "cat": "book", "name": "Книга: Фрегаты", "volume": 1 },
            { "id": "book.tech-earth", "cat": "book", "name": "Книга: Техника Земли", "volume": 1 }
        ],
        "skill": [
            { "id": "lasers", "name": "Лазеры", "rank": 1, "attrs": ["calc", "will"] }, { "id": "shield", "name": "Щиты", "rank": 1, "attrs": ["will", "calc"] }, { "id": "armor", "name": "Броня", "rank": 1, "attrs": ["will", "calc"] },
            { "id": "barge", "name": "Баржи", "rank": 3, "attrs": ["hand", "will"], "needs": [["mining", 3]] }, { "id": "mining", "name": "Добыча", "rank": 1, "attrs": ["hand", "calc"] },
            { "id": "frig", "name": "Фрегаты", "rank": 1, "attrs": ["hand", "calc"] }, { "id": "tech-earth", "name": "Техника Земли", "rank": 2, "attrs": ["hand", "will"], "needs": [["frig", 1]] }
        ],
        "race": [{ "id": "earth", "name": "Земляне", "home": "sys.st1", "hull": "hull.t" }],
        "system": [{ "id": "sys", "name": "Система" }],
        "belt": [{ "id": "sys.b1", "name": "Пояс", "system": "sys", "ores": { "ore.x": 1, "ore.z": 1 } },
            { "id": "sys.b2", "name": "Поле рудокопов", "system": "sys", "count": 0.1, "mine": ["miner"], "ores": { "ore.m": 1 } }]
    })
}

/// the clans a HELLO carries: one at the home station, its agents' levels 1–2 for miners and 3 for barges (its missions
/// with a mine of their own); another at a station of its own, with no shop
pub fn clans() -> Val {
    j!([{ "id": "earth", "name": "Литейщики", "race": "earth", "station": "sys.st1", "lean": "добыча", "money": ["слиток", "слитка", "слитков", "слитки"], "agents": [
        { "level": 1, "name": "Мастер", "need": 0, "open": true, "volume": 260, "reward": 100, "min": 15, "fleet": "miner" },
        { "level": 2, "name": "Плавильщик", "need": 1, "open": true, "volume": 380, "reward": 200, "min": 20, "fleet": "miner" },
        { "level": 3, "name": "Старшина", "need": 3, "open": true, "volume": 1230, "reward": 450, "min": 30, "fleet": "barge", "place": true }
    ], "shop": [
        { "type": "hull.f", "price": 800, "needs": [["frig", 1], ["tech-earth", 1]] },
        { "type": "hull.f2", "price": 600, "needs": [["frig", 1], ["tech-earth", 1]] },
        { "type": "hull.b", "price": 4800, "needs": [["barge", 1], ["mining", 3]] },
        { "type": "hull.b2", "price": 4000, "needs": [["barge", 1], ["mining", 3]] },
        { "type": "hull.b3", "price": 3000, "later": "с заданиями 3-го уровня", "needs": [["barge", 1], ["mining", 3]] },
        { "type": "mod.drill", "price": 200, "needs": [["mining", 1]] }, { "type": "book.barge", "price": 900, "needs": [] },
        { "type": "mod.laser", "price": 200, "needs": [["lasers", 1]] },
        { "type": "mod.shieldbst", "price": 150, "needs": [["shield", 1]] },
        { "type": "mod.armorrep", "price": 150, "needs": [["armor", 1]] },
        { "type": "book.lasers", "price": 100, "needs": [] }, { "type": "book.shield", "price": 100, "needs": [] },
        { "type": "book.armor", "price": 100, "needs": [] }, { "type": "book.frig", "price": 100, "needs": [] },
        { "type": "book.tech-earth", "price": 300, "needs": [] }
    ] }, { "id": "water", "name": "Поток", "race": "water", "station": "sys.st2", "lean": "добыча", "money": ["капля", "капли", "капель", "капли"], "agents": [
        { "level": 1, "name": "Ручей", "need": 0, "open": true, "volume": 260, "reward": 100, "min": 15, "fleet": "miner" },
        { "level": 3, "name": "Омут", "need": 3, "open": true, "volume": 1230, "reward": 450, "min": 30, "fleet": "barge", "place": true }
    ], "shop": [] }])
}

fn celestials() -> Val {
    j!([
        { "id": STATION, "key": "sys.st1", "kind": "station", "name": "Станция", "pos": [0.0, 0.0, 0.0], "radius": 5000 },
        { "id": BELT, "key": "sys.b1", "kind": "belt", "name": "Пояс", "pos": [400000.0, 0.0, 0.0], "radius": 1000 }
    ])
}

/// the pilot's ship as it first comes into view: at rest 20 km from the rock
pub fn ship_entity() -> Entity {
    let motion = Motion { id: SHIP_ENTITY, pos: [380000.0, 0.0, 0.0], vel: [0.0; 3], vmax: 300.0, tau: 3.0, nav: Nav::default() };
    Entity::Ship { name: "Стриж".into(), hull: "hull.t".into(), radius: 50.0, mass: 1.3e6, look: 7, motion, fx: vec![], hp: ray_proto::protocol::HP_FULL }
}
pub fn rock_entity() -> Entity {
    Entity::Rock { id: ROCK, ty: "ore.x".into(), name: "Камень".into(), pos: [400000.0, 0.0, 0.0], radius: 200.0, qty: 5000, seed: 1, belt: BELT }
}

impl Mock {
    pub async fn start() -> Mock { Mock::start_late(Duration::ZERO).await }
    /// a game slow to its second packet: the Lobby comes this long after HELLO, as it may from a loaded machine
    pub async fn start_late(lobby: Duration) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        let m = Mock { url, cmd: Arc::default(), calls: Arc::default(), queries: Arc::default() };
        let (cmd, calls, queries) = (m.cmd.clone(), m.calls.clone(), m.queries.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (tx, rx) = mpsc::unbounded_channel();
                cmd.lock().unwrap().push(tx);
                tokio::spawn(serve(stream, rx, calls.clone(), queries.clone(), lobby));
            }
        });
        m
    }
    /// the calls the mock got: (Class.method, args)
    pub fn calls(&self) -> Vec<(String, Val)> { self.calls.lock().unwrap().clone() }
    pub fn called(&self, what: &str) -> bool { self.calls().iter().any(|(m, _)| m == what) }
    fn cmd(&self, c: Cmd) { if let Some(tx) = self.cmd.lock().unwrap().last() { let _ = tx.send(c); } }
    pub fn send(&self, p: Pkt) { self.cmd(Cmd::Send(p)); }
    /// a tick: the view as given; its check sum (when the view asks for one: Some) counted by the mock's mirror
    pub fn tick(&self, view: View) { self.cmd(Cmd::Tick(view)); }
    /// an event of an object: its class's event by name
    pub fn event(&self, obj: u32, class: &str, name: &str, data: Val) {
        let c = CLASSES.iter().find(|c| c.0 == class).expect("a class");
        let event = c.2.iter().position(|e| *e == name).expect("an event") as u32;
        self.send(Pkt::Event { id: obj, event, data });
    }
    pub fn close(&self, code: u16, reason: &str) { self.cmd(Cmd::Close(code, reason.into())); }
    /// an object put anew, whole: its class's state as the game would send it (a test's pilot, ship, module)
    pub fn put(&self, id: u32, class: &str, state: Val) { self.send(add(id, class, state)); }
}

/// the pilot as Account.enter gives it (a test changes it and puts it anew: Mock::put)
pub fn pilot_state() -> Val {
    j!({ "id": "p1", "name": "Стриж", "race": "earth", "system": { "id": "sys", "name": "Система", "celestials": celestials() },
        "ship": SHIP, "station": Val::Null, "inSpace": true, "clans": { "earth": { "rating": 1.5, "jetons": 40, "n": 2, "declined": 0 } }, "mission": Val::Null })
}

fn class_id(name: &str) -> u32 { CLASSES.iter().position(|c| c.0 == name).unwrap() as u32 }
fn add(id: u32, class: &str, state: Val) -> Pkt { Pkt::Add { id, class: class_id(class), state } }
fn ok(call: u32, value: Val) -> Pkt { Pkt::Result { call, ok: true, value } }
fn no(call: u32, code: &str, key: &str, message: &str) -> Pkt { Pkt::Result { call, ok: false, value: j!({ "code": code, "key": key, "args": {}, "message": message }) } }

async fn serve(stream: tokio::net::TcpStream, mut rx: mpsc::UnboundedReceiver<Cmd>, calls: Arc<Mutex<Vec<(String, Val)>>>, queries: Arc<Mutex<Vec<String>>>, late: Duration) {
    let mut query = String::new();
    let Ok(ws) = tokio_tungstenite::accept_hdr_async(stream, |req: &Request, res: Response| {
        query = req.uri().query().unwrap_or("").to_string();
        Ok(res)
    })
    .await
    else {
        return;
    };
    queries.lock().unwrap().push(query.clone());
    let (mut sink, mut stream) = ws.split();
    let send = |p: &Pkt| Message::Binary(Bytes::from(p.encode()));
    let v = version_asked(Some(&query));
    if v != PROTOCOL_VERSION {
        let _ = sink.send(Message::Close(Some(CloseFrame { code: CloseCode::from(CLOSE_VERSION), reason: version_refusal(v).into() }))).await;
        return;
    }
    let schema: Vec<ClassSchema> = CLASSES.iter().map(|(n, r, e)| ClassSchema { name: n.to_string(), rpc: r.iter().map(|x| x.to_string()).collect(), events: e.iter().map(|x| x.to_string()).collect() }).collect();
    let info = j!({ "version": PROTOCOL_VERSION, "tick": 1, "time": 0, "google": Val::Null, "langs": ["ru", "en"], "lang": "ru", "content": content(), "clans": clans() });
    if sink.send(send(&Pkt::Hello { schema, info })).await.is_err() { return; }
    if !late.is_zero() { tokio::time::sleep(late).await; }
    let mut out = vec![send(&add(LOBBY, "Lobby", Val::map()))];
    // the mock's own mirror: the check sums a server would send
    let r = rules();
    let mut mirror = Mirror::new(Rules::from_setting(|k| r.get(k).and_then(Val::as_f64)));
    let list: Vec<_> = celestials().as_list().unwrap().iter().map(|c| {
        let p = c.get("pos").unwrap().as_list().unwrap();
        (c.get("id").unwrap().as_int().unwrap() as u32, Target { pos: [p[0].as_f64().unwrap(), p[1].as_f64().unwrap(), p[2].as_f64().unwrap()], radius: c.get("radius").unwrap().as_f64().unwrap() })
    }).collect();
    mirror.set_celestials(list);
    let mut tick = 0u64;
    loop {
        for m in out.drain(..) { if sink.send(m).await.is_err() { return; } }
        tokio::select! {
            m = stream.next() => {
                let Some(Ok(m)) = m else { return };
                let Message::Binary(b) = m else { continue };
                let Ok(p) = Pkt::decode(&b) else { return };
                match p {
                    Pkt::Ping { n } => out.push(send(&Pkt::Pong { n })),
                    Pkt::Call { call, id, method, args } => {
                        let class = match id { LOBBY => "Lobby", ACCOUNT => "Account", PILOT => "Pilot", SHIP => "Ship", MODULE => "Module", CARGO | HANGAR => "Inventory", STATION_OBJ => "Station", _ => "" };
                        let Some(c) = CLASSES.iter().find(|c| c.0 == class) else { out.push(send(&no(call, "no_object", "net.no_object", "Этого объекта уже нет"))); continue };
                        let name = c.1.get(method as usize).copied().unwrap_or("?");
                        calls.lock().unwrap().push((format!("{class}.{name}"), args.clone()));
                        for p in answer(class, name, call, &args) { out.push(send(&p)); }
                    }
                    _ => {}
                }
            }
            c = rx.recv() => match c {
                Some(Cmd::Send(p)) => out.push(send(&p)),
                Some(Cmd::Tick(mut view)) => {
                    tick += 1;
                    let ask = view.sum.is_some();
                    view.sum = None;
                    mirror.apply(tick, &view);
                    if ask { view.sum = Some(mirror.sum()); }
                    out.push(send(&Pkt::tick(tick, view)));
                }
                Some(Cmd::Close(code, reason)) => {
                    let _ = sink.send(Message::Close(Some(CloseFrame { code: CloseCode::from(code), reason: reason.into() }))).await;
                    return;
                }
                None => return,
            }
        }
    }
}

// what the stand-in answers: the account and its pilot on a good key, the pilot's objects on entering, true to orders
fn answer(class: &str, method: &str, call: u32, args: &Val) -> Vec<Pkt> {
    let s = |k: &str| args.get(k).and_then(Val::as_str).unwrap_or("").to_string();
    match (class, method) {
        ("Lobby", "loginKey") => {
            if s("key") != KEY { return vec![no(call, "bad_key", "key.bad", "Нет такого ключа API")]; }
            let pilots = j!([
                { "id": "p1", "name": "Стриж", "race": "earth", "locked": false },
                { "id": "p2", "name": "Ворон", "race": "earth", "locked": true }
            ]);
            let account = j!({ "id": "a1", "google": Val::Null, "pilots": pilots, "max": 20, "free": 3, "bot": "мой бот" });
            vec![add(ACCOUNT, "Account", account.clone()), ok(call, j!({ "account": account, "pilot": Val::Null }))]
        }
        ("Account", "enter") => {
            let id = s("pilot");
            if id != "p1" { return vec![no(call, "pilot_locked", "pilots.locked", "Пилот ждёт подписки")]; }
            let pilot = pilot_state();
            let ship = j!({ "id": "s1", "hull": "hull.t", "name": "Таран", "entity": SHIP_ENTITY, "cargo": CARGO, "modules": [MODULE], "targets": [],
                "stats": { "cargo": 100, "lockTime": 2, "lockRange": 30000, "maxTargets": 2, "maxSpeed": 300 } });
            let cargo = j!({ "kind": "cargo", "capacity": 100, "items": [{ "id": "i1", "type": "ore.x", "qty": 25 }] });
            let module = j!({ "type": "mod.drill", "slot": "big", "group": 0, "active": false, "stopping": false, "target": Val::Null, "cycleStart": 0, "cycle": 5 });
            vec![add(PILOT, "Pilot", pilot), add(SHIP, "Ship", ship), add(CARGO, "Inventory", cargo), add(MODULE, "Module", module), ok(call, j!({ "pilot": { "id": "p1", "name": "Стриж" } }))]
        }
        ("Account", "train") => vec![ok(call, Val::Bool(true))],
        ("Pilot", "trainPay") => vec![ok(call, j!({ "jetons": 0, "paid": args.get("amount").cloned().unwrap_or(Val::Null), "saved": 0, "opened": false }))],
        ("Ship", "resync") => vec![ok(call, Val::Bool(true))],
        ("Ship", _) | ("Module", _) | ("Station", _) => vec![ok(call, Val::Bool(true))],
        ("Inventory", "move") => vec![ok(call, j!({ "moved": 25 }))],
        _ => vec![no(call, "no_method", "net.no_method", "Нет такой команды")],
    }
}
