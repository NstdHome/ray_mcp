// A client of the game «Луч» for bots: a WebSocket of binary frames (ray-proto protocol.rs), the network objects the
// server puts on the connection (their states kept, 'changed' merged), calls with their answers, events and the game's
// notices, and what the pilot knows of space — flown here as the server flies it, to the bit (ray-proto mirror.rs).
// Everything of the game's content a bot needs (ships, modules, ores, races, the rules of flight) comes from the server
// in HELLO; the game's messages come in words already (in the language asked: ?lang=en); nothing of the game is built in.
//
//   let c = Client::connect("ws://127.0.0.1:8771/ws").await?;      // the protocol's version goes along (?v=5)
//   c.login_key("ray_…", None).await?;                             // a bot: an API key (Профиль → Ключи API)
//   c.enter(Some("Стриж-137")).await?;                             // a pilot by name or id; None — the first one free
//   c.call("Station", "undock", val!({})).await?;
//   c.until(|s| s.in_space(), secs(15.0)).await?;                  // what the connection knows: c.state()
//
// The bots' side of the game (ray-mcp, ray-miner) is built on it, and it on ray-proto alone; the server's tests drive it
// too. Its own tests run against a stand-in server (mock.rs) — no game code needed.
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use ray_proto::mirror::{MShip, Mirror};
use ray_proto::motion::{dist, len, Id, Mode, Rules, Target, TICK, V3};
use ray_proto::protocol::{refusal_of, with_param, ClassSchema, Pkt, CALLS_PER_SECOND, CLOSE_VERSION, PROTOCOL_VERSION, VERSION_PARAM};
use ray_proto::val::Val;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio_tungstenite::tungstenite::Message;

pub use ray_proto::{self, protocol, val};

pub mod clock;
pub mod mock;
pub use clock::{in_lab, key_for, run_url, Clock, Gate, LAB_KEY};

/// The client's own error codes (the server's are ray-proto protocol.rs err).
pub mod code {
    pub const DISCONNECTED: &str = "disconnected";
    pub const TIMEOUT: &str = "timeout";
    pub const OFFLINE: &str = "offline";
    pub const VERSION: &str = "version";
    pub const NO_OBJECT: &str = "no_object";
    pub const NO_METHOD: &str = "no_method";
    pub const NO_PILOT: &str = "no_pilot";
    pub const BAD_REQUEST: &str = "bad_request";
}

pub const PING_EVERY: Duration = Duration::from_secs(10);
pub const DEAD_AFTER: Duration = Duration::from_secs(25);
const EVENTS_KEPT: usize = 10_000;
const NOTICES_KEPT: usize = 50;

/// A network object as the client has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Obj {
    pub id: u32,
    pub cls: String,
    pub class: u32,
    pub state: Val,
}
impl Obj {
    pub fn get(&self, k: &str) -> Option<&Val> { self.state.get(k) }
    pub fn str(&self, k: &str) -> &str { self.state.get(k).and_then(Val::as_str).unwrap_or("") }
    pub fn num(&self, k: &str) -> f64 { self.state.get(k).and_then(Val::as_f64).unwrap_or(0.0) }
    pub fn int(&self, k: &str) -> Option<i64> { self.state.get(k).and_then(Val::as_int) }
    pub fn flag(&self, k: &str) -> bool { self.state.get(k).is_some_and(Val::truthy) }
}

/// An event the server sent: the object's class, the event's name, its data.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub id: u32,
    pub cls: String,
    pub name: String,
    pub data: Val,
}

/// A notice of the game to the pilot (the event Pilot 'notice'): key and args for the code, text for a person.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub seq: u64,
    pub key: String,
    pub args: Val,
    pub text: String,
}

/// A call refused — by the server (its code, its message's key and args, the words in the connection's language) or by
/// the client itself (code::*).
#[derive(Clone, Debug, PartialEq)]
pub struct CallError {
    pub code: String,
    pub key: String,
    pub message: String,
    pub value: Val,
}
impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{} ({})", self.message, self.code) }
}
impl std::error::Error for CallError {}
impl CallError {
    pub fn of(v: Val) -> CallError {
        let s = |k: &str| v.get(k).and_then(Val::as_str).unwrap_or("").to_string();
        CallError { code: s("code"), key: s("key"), message: s("message"), value: v }
    }
    /// the client's own: its code, a key of the game's dictionaries where there is one, words for a person
    pub fn own(code: &str, key: &str, message: impl Into<String>) -> CallError {
        let message = message.into();
        CallError { code: code.into(), key: key.into(), message: message.clone(), value: val!({ "code": code, "key": key, "message": message }) }
    }
    pub fn is(&self, code: &str) -> bool { self.code == code }
}
fn disconnected() -> CallError { CallError::own(code::DISCONNECTED, "net.disconnected", "Связь с сервером потеряна") }

/// A celestial of the pilot's system (Pilot.state.system.celestials): its number, its key («yarilo.st1»), kind and name.
#[derive(Clone, Debug, PartialEq)]
pub struct Celestial {
    pub id: Id,
    pub key: String,
    pub kind: String,
    pub name: String,
    pub pos: V3,
    pub radius: f64,
}

/// Something in space the pilot knows: a ship, an asteroid (the mirror) or a celestial.
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub id: Id,
    /// a celestial's key; a ship's or an asteroid's number as text
    pub key: String,
    /// asteroid, ship, star, planet, station, belt
    pub kind: String,
    pub name: String,
    pub pos: V3,
    pub radius: f64,
    /// an asteroid's ore left
    pub qty: i64,
    /// a ship's hull
    pub hull: String,
    /// an asteroid's ore: its type («ore.siderite»)
    pub ore: String,
    /// a ship's strength: shield, armour, structure, each the share of its whole (none — not a ship)
    pub hp: Option<ray_proto::protocol::Hp>,
}

/// What a wait looks out for, where the world waits for the bot (in the game a condition is looked at as things come): how
/// far the world may be let go before the condition is looked at again.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// every tick: anything
    Tick,
    /// till there is news: what the game tells — a hold filled, a lock, a warp begun or ended, a raid
    News,
    /// the ship within so many metres of a thing (its key): as long as it cannot be there yet, and at any news
    Near(String, f64),
}

/// A pilot in the account's training: has it a place, how many levels its queue holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Learner {
    pub id: String,
    pub name: String,
    pub on: bool,
    pub queue: i64,
    /// waits for the subscription: it can't be chosen
    pub locked: bool,
}
/// Who of the account's pilots learns: so many places at once (one free, one more for each token's term), of max; the
/// saving for the next token, of its price.
#[derive(Clone, Debug, PartialEq)]
pub struct Training {
    pub places: usize,
    pub max: usize,
    pub saved: i64,
    pub price: i64,
    pub pilots: Vec<Learner>,
}
impl Training {
    /// the pilots that learn: a place and something in the queue
    pub fn learning(&self) -> Vec<&Learner> { self.pilots.iter().filter(|p| p.on && p.queue > 0).collect() }
    /// the pilots whose queue waits for a place
    pub fn waiting(&self) -> Vec<&Learner> { self.pilots.iter().filter(|p| !p.on && p.queue > 0 && !p.locked).collect() }
    /// more pilots wait than there are places nobody learns on, and a token would open one: worth saving for
    pub fn short(&self) -> bool { self.places < self.max && self.waiting().len() > self.places - self.learning().len().min(self.places) }
    /// what the saving still lacks for a token
    pub fn left(&self) -> i64 { (self.price - self.saved).max(0) }
    /// The places nobody learns on given to pilots that wait (the ones asked for, in the account's order): the whole list
    /// for Account.train; None — nothing to give. A pilot that learns keeps its place: whom the player chose stays.
    pub fn shared(&self, asked: impl Fn(&Learner) -> bool) -> Option<Vec<String>> {
        let mut on: Vec<String> = self.learning().iter().map(|p| p.id.clone()).collect();
        let had = on.len();
        for p in self.waiting().into_iter().filter(|p| asked(p)) {
            if on.len() < self.places { on.push(p.id.clone()); }
        }
        if on.len() == had { return None; }
        // (one with a place and nothing to learn keeps it while there is room)
        for p in self.pilots.iter().filter(|p| p.on && p.queue == 0) {
            if on.len() < self.places { on.push(p.id.clone()); }
        }
        Some(on)
    }
}

/// What the player lets the API key do (Account.rights; the server holds the bot to it, refusing with key_limit): buy in
/// the clans' shops and insure, pay for a training's token, spend so much of the clans' money a day (all its pilots
/// together; spent — today's), fly no lower than a security.
#[derive(Clone, Debug, PartialEq)]
pub struct Rights {
    pub buy: bool,
    pub token: bool,
    pub day: Option<i64>,
    pub safe: Option<f64>,
    pub spent: i64,
}

/// A clan of the game (HELLO info.clans): its agents sit at its station — a mission is taken and handed in there, the
/// clan pays in its own money (`money` — its words: one, a few, many, the plural: «слиток», «слитка», «слитков», «слитки»),
/// spent in its shop only (Pilot.shopBuy, docked there).
#[derive(Clone, Debug, PartialEq)]
pub struct Clan {
    pub id: String,
    pub name: String,
    pub race: String,
    /// the station's key («yarilo.st1»)
    pub station: String,
    pub money: Vec<String>,
    pub agents: Vec<Agent>,
    pub shop: Vec<Ware>,
}
/// A thing of a clan's shop: its type, the price in the clan's money, why it is not sold yet (None — it is), and the
/// skill levels it asks — with every level those ask in turn, from none: [(skill, level)] (a skill's book is
/// «book.<skill>»).
#[derive(Clone, Debug, PartialEq)]
pub struct Ware {
    pub ty: String,
    pub price: i64,
    pub later: Option<String>,
    pub needs: Vec<(String, i64)>,
}
impl Clan {
    /// so much of the clan's money in words: 1 слиток, 3 слитка, 100 слитков
    pub fn money_text(&self, n: i64) -> String {
        let (a, b) = (n.abs() % 100, n.abs() % 10);
        let i = if (11..20).contains(&a) { 2 } else if b == 1 { 0 } else if (2..=4).contains(&b) { 1 } else { 2 };
        format!("{n} {}", self.money.get(i).map(String::as_str).unwrap_or(""))
    }
}
/// A clan's agent: its level, the rating with the clan it gives missions from (need), offered now (open), the m³ of ore
/// a mining mission asks, what a mission pays, the fleet of the ship its mining missions are made for («miner», «barge»;
/// empty — not told), and whether such a mission has a place of its own with its ore (Mission.has_place).
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub level: i64,
    pub name: String,
    pub need: f64,
    pub open: bool,
    pub volume: f64,
    pub reward: i64,
    pub fleet: String,
    /// its mining missions open a place of their own by the belt — to a pilot whose rating is below place_to (a newcomer's;
    /// None — to any): places()
    pub place: bool,
    pub place_to: Option<f64>,
    /// where it sits, its missions taken and handed in there (a station's key: the clan's own, or one all clans share)
    pub station: String,
}
impl Agent {
    /// a mining mission taken from it now has a place of its own
    pub fn places(&self, rating: f64) -> bool { self.place && self.place_to.is_none_or(|t| rating < t - 1e-9) }
}
/// The pilot's mission (Pilot.mission), handed in where its agent sits (State::seat_of) by `until` (ms since 1970). Its
/// kind: «mine» — so many units of an ore, from the belt named or any (a newcomer's ore waits at a place of the mission's
/// own by that belt, «шахта», its mark among the pilot's places: nobody else may mine there); a combat one (the setting «combat») — «den», «outpost», «depot»
/// («Зачистка»: pirates at a place of the mission's own by the belt, its mark among the pilot's places) or «guard»
/// («Охрана»: the clan's miners in the belt, kept from the raids for so many minutes); done when the server says so
/// (site.done).
#[derive(Clone, Debug, PartialEq)]
pub struct Mission {
    pub clan: String,
    pub level: i64,
    pub kind: String,
    pub ore: String,
    pub qty: i64,
    /// the belt's key the agent named («yarilo.b1»), its name
    pub belt: String,
    pub belt_name: String,
    pub reward: i64,
    pub until: f64,
    /// a combat mission's size: the waves, the depot's strength, the guard's minutes
    pub size: f64,
    /// the mission's place as the server plays it: a combat one's, a mining one's own (where it is)
    pub site: Option<Site>,
}
/// The mission kinds a pilot asks an agent for (missionTake's kind): mining, «Зачистка» (the agent draws its
/// architecture: den, outpost, depot), «Охрана».
pub const ASK: [&str; 3] = ["mine", "clear", "guard"];
impl Mission {
    /// a mission as the server sends it (Pilot.mission, missionTake's answer); None — none
    pub fn of(m: &Val) -> Option<Mission> {
        m.get("clan")?;
        let s = |f: &str| m.get(f).and_then(Val::as_str).unwrap_or("").to_string();
        let i = |f: &str| m.get(f).and_then(Val::as_int).unwrap_or(0);
        let kind = Some(s("kind")).filter(|k| !k.is_empty()).unwrap_or_else(|| "mine".into());
        Some(Mission { clan: s("clan"), level: i("level"), kind, ore: s("ore"), qty: i("qty"), belt: s("belt"), belt_name: s("beltName"), reward: i("reward"),
            until: m.get("until").and_then(Val::as_f64).unwrap_or(0.0), size: m.get("size").and_then(Val::as_f64).unwrap_or(0.0), site: m.get("site").and_then(Site::of) })
    }
    /// a combat mission: «Зачистка» or «Охрана»
    pub fn is_combat(&self) -> bool { self.kind != "mine" }
    /// at a place of its own (a mark): «Зачистка», a mining mission with its mine
    pub fn has_place(&self) -> bool { matches!(self.kind.as_str(), "den" | "outpost" | "depot") || (self.kind == "mine" && self.site.is_some()) }
    /// the server says it is done: hand it in
    pub fn done(&self) -> bool { self.site.as_ref().is_some_and(|s| s.done) }
}
/// A combat mission's place as the server plays it (Pilot.mission.site): the waves come (wave of waves, alive of the
/// last), the outpost's gates open, the depot's strength left (a share), the guard's seconds left and miners alive
/// (running — the pilot is in the belt), done or failed.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Site {
    pub pos: Option<V3>,
    pub wave: i64,
    pub waves: i64,
    pub alive: i64,
    pub open: bool,
    pub depot: f64,
    pub left: f64,
    pub miners: i64,
    pub running: bool,
    pub done: bool,
    pub failed: bool,
}
impl Site {
    pub fn of(v: &Val) -> Option<Site> {
        if !matches!(v, Val::Map(_)) { return None; }
        let i = |f: &str| v.get(f).and_then(Val::as_int).unwrap_or(0);
        let n = |f: &str| v.get(f).and_then(Val::as_f64).unwrap_or(0.0);
        let b = |f: &str| v.get(f).is_some_and(Val::truthy);
        let pos = v.get("pos").and_then(Val::as_list).and_then(|p| Some([p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?]));
        Some(Site { pos, wave: i("wave"), waves: i("waves"), alive: i("alive"), open: b("open"), depot: n("depot"), left: n("left"), miners: i("miners"), running: b("running"), done: b("done"), failed: b("failed") })
    }
}
/// A mission's place the pilot knows (Pilot.places): its mark — the id of its first building, a warp's target from
/// anywhere in the system —, its kind and level, the system, where it is, the pilot's own mission's (mine) or one its
/// ship saw another warp to.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: Id,
    pub kind: String,
    pub level: i64,
    pub sys: String,
    pub pos: V3,
    pub mine: bool,
}
/// A ship parked at the station (Station.ships): another of the pilot's, boarded by Station.board; its modules' types.
#[derive(Clone, Debug, PartialEq)]
pub struct Parked {
    pub id: String,
    pub hull: String,
    pub name: String,
    pub fit: Vec<String>,
}

/// the system a place is in, by its key («lada.b1» → «lada»)
pub fn system_of(key: &str) -> &str { key.split('.').next().unwrap_or("") }

/// the distance between surfaces (what the game's ranges are measured by)
pub fn surface(a: V3, ar: f64, b: V3, br: f64) -> f64 { (dist(a, b) - ar - br).max(0.0) }

// a ship in the view as a thing (one with no name of its own — a clan's miner — goes by its hull's)
fn ship_thing(st: &State, s: &MShip) -> Thing {
    let name = if s.name.is_empty() { st.type_name(&s.hull) } else { s.name.clone() };
    Thing { id: s.craft.id, key: s.craft.id.to_string(), kind: "ship".into(), name, pos: s.craft.pos, radius: s.craft.radius, qty: 0, hull: s.hull.clone(), ore: String::new(), hp: Some(s.hp) }
}

/// What the connection knows.
pub struct State {
    pub schema: Vec<ClassSchema>,
    pub info: Val,
    pub objects: BTreeMap<u32, Obj>,
    pub removed: Vec<u32>,
    /// the server's events, the latest EVENTS_KEPT (take_events takes them)
    pub events: Vec<Event>,
    /// the game's notices to the pilot, the latest NOTICES_KEPT
    pub notices: VecDeque<Notice>,
    pub notice_seq: u64,
    pub mirror: Mirror,
    /// the system the mirror has the celestials of
    pub system: Option<String>,
    /// ticks whose flight was found to differ from the server's (mirror.lost); the client asks for the view anew itself
    pub lost: u64,
    /// the server's checks of the flight (view.sum) that matched
    pub sums: u64,
    pub ticks: u64,
    /// the bytes of the ticks' frames, and of all frames
    pub tick_bytes: u64,
    /// the ships told anew whole (keyframes) so far
    pub keys: u64,
    pub bytes: u64,
    /// the server let the connection go: why (Lobby 'kicked': {key, args, text})
    pub kicked: Option<Val>,
    pub closed: Option<(u16, String)>,
    pub pongs: Vec<f64>,
    pong_at: Instant,
    // turns ended (the world waits for the bot: Client::turn)
    turns: u64,
    // by Client::beat
    resync_at: Option<f64>,
    auto_resync: bool,
    clock: Clock,
    began: Instant,
    next_call: u32,
    pending: HashMap<u32, oneshot::Sender<Result<Val, CallError>>>,
    out: mpsc::UnboundedSender<Wire>,
}

impl State {
    pub fn find(&self, cls: &str) -> Option<&Obj> { self.objects.values().find(|o| o.cls == cls) }
    pub fn all(&self, cls: &str) -> Vec<&Obj> { self.objects.values().filter(|o| o.cls == cls).collect() }
    pub fn obj(&self, id: Option<i64>) -> Option<&Obj> { id.and_then(|i| u32::try_from(i).ok()).and_then(|i| self.objects.get(&i)) }
    /// the sandbox's run this world is (HELLO's info.lab); None — the game
    pub fn lab(&self) -> Option<LabRun> {
        let l = self.info.get("lab")?;
        let word = |k: &str| l.get(k).and_then(Val::as_str).unwrap_or("").to_string();
        Some(LabRun { task: word("task"), name: word("name"), goal: word("goal"), count: word("count"), end: l.get("end").and_then(Val::as_f64).unwrap_or(0.0) * TICK })
    }
    /// the sandbox's last words: its run is over (the count and the run's id in them) or stopped
    pub fn lab_over(&self) -> Option<String> {
        let k = self.kicked.as_ref()?;
        k.get("key").and_then(Val::as_str).filter(|k| k.starts_with("lab."))?;
        Some(k.get("text").and_then(Val::as_str).unwrap_or("").to_string())
    }
    pub fn lobby(&self) -> Option<&Obj> { self.find("Lobby") }
    pub fn account(&self) -> Option<&Obj> { self.find("Account") }
    pub fn pilot(&self) -> Option<&Obj> { self.find("Pilot") }
    /// the ship the pilot sits in (after boarding another the Ship object is new)
    pub fn ship(&self) -> Option<&Obj> { self.obj(self.pilot().and_then(|p| p.int("ship"))).or_else(|| self.all("Ship").last().copied()) }
    pub fn cargo(&self) -> Option<&Obj> { self.obj(self.ship().and_then(|s| s.int("cargo"))) }
    pub fn modules(&self) -> Vec<&Obj> {
        let ids = self.ship().and_then(|s| s.get("modules")).and_then(Val::as_list).unwrap_or(&[]);
        ids.iter().filter_map(|i| self.obj(i.as_int())).collect()
    }
    pub fn station(&self) -> Option<&Obj> { self.obj(self.pilot().and_then(|p| p.int("station"))) }
    pub fn hangar(&self) -> Option<&Obj> { self.obj(self.station().and_then(|s| s.int("hangar"))) }
    /// the pilot's own ship in space (its entity id)
    pub fn me(&self) -> Option<Id> { self.ship().and_then(|s| s.int("entity")).and_then(|i| Id::try_from(i).ok()) }
    pub fn docked(&self) -> bool { self.pilot().is_some_and(|p| !p.flag("inSpace")) && self.station().is_some() }
    /// in space, and the ship already in what the pilot knows
    pub fn in_space(&self) -> bool { self.pilot().is_some_and(|p| p.flag("inSpace")) && self.me().is_some_and(|m| self.mirror.ship(m).is_some()) }
    pub fn warping(&self) -> bool { self.me().and_then(|m| self.mirror.ship(m)).is_some_and(|s| s.craft.nav.mode == Mode::Warp) }

    /// the game's content from HELLO: a table (type, race, system, station, belt, setting) by its name
    pub fn content(&self, table: &str) -> &[Val] { self.info.get("content").and_then(|c| c.get(table)).and_then(Val::as_list).unwrap_or(&[]) }
    /// an item's type from the content: volume, a drill's yield and range, a hull's cargo…
    pub fn type_of(&self, id: &str) -> Option<&Val> { self.content("type").iter().find(|t| t.get("id").and_then(Val::as_str) == Some(id)) }
    /// a skill's name (the content's skills; not there — its book's: the types «book.<skill>»)
    pub fn skill_name(&self, id: &str) -> String {
        let book = format!("book.{id}");
        self.content("skill").iter().find(|k| k.get("id").and_then(Val::as_str) == Some(id)).filter(|k| k.get("name").is_some()).or_else(|| self.type_of(&book)).and_then(|t| t.get("name")).and_then(Val::as_str).map(str::to_string).unwrap_or_else(|| id.to_string())
    }
    pub fn type_name(&self, id: &str) -> String {
        let t = self.type_of(id);
        t.and_then(|t| t.get("short").or(t.get("name"))).and_then(Val::as_str).unwrap_or(id).to_string()
    }
    /// a setting of the content (rules, start, starter…)
    pub fn setting(&self, id: &str) -> Option<&Val> { self.content("setting").iter().find(|s| s.get("id").and_then(Val::as_str) == Some(id)) }

    /// the celestials of the pilot's system
    pub fn celestials(&self) -> Vec<Celestial> {
        let sys = self.pilot().and_then(|p| p.get("system"));
        let list = sys.and_then(|s| s.get("celestials")).and_then(Val::as_list).unwrap_or(&[]);
        list.iter().filter_map(celestial_of).collect()
    }
    /// a celestial by its key or its number
    pub fn celestial(&self, which: &str) -> Option<Celestial> {
        let n: Option<Id> = which.parse().ok();
        self.celestials().into_iter().find(|c| c.key == which || Some(c.id) == n)
    }
    /// the pilot's home: the key of its race's station, else of the starting one — wherever the pilot is
    pub fn home_key(&self) -> Option<String> {
        let race = self.pilot().map(|p| p.str("race").to_string()).unwrap_or_default();
        let home = self.content("race").iter().find(|r| r.get("id").and_then(Val::as_str) == Some(race.as_str())).and_then(|r| r.get("home")).and_then(Val::as_str);
        home.or_else(|| self.setting("start").and_then(|s| s.get("station")).and_then(Val::as_str)).map(str::to_string)
    }
    /// the home station in this system, else the first station of the system (another system's home — home_key)
    pub fn home_station(&self) -> Option<Celestial> {
        self.home_key().and_then(|h| self.celestial(&h)).or_else(|| self.celestials().into_iter().find(|c| c.kind == "station"))
    }

    /// what the pilot knows near it: ships, asteroids and wrecks within the grid (not the far ones), and the celestials
    pub fn things(&self) -> Vec<Thing> {
        let m = &self.mirror;
        let mut out: Vec<Thing> = m.ships.iter().filter(|s| !s.far).map(|s| ship_thing(self, s)).collect();
        out.extend(m.rocks.values().filter(|r| !r.far).map(|r| Thing {
            id: r.id, key: r.id.to_string(), kind: "asteroid".into(), name: r.name.clone(), pos: r.pos, radius: r.radius, qty: r.qty, hull: String::new(), ore: r.ty.clone(), hp: None,
        }));
        out.extend(m.wrecks.values().filter(|w| !w.far).map(|w| Thing {
            id: w.id, key: w.id.to_string(), kind: "wreck".into(), name: w.name.clone(), pos: w.pos, radius: w.radius, qty: 0, hull: w.hull.clone(), ore: String::new(), hp: None,
        }));
        out.extend(self.celestials().into_iter().map(|c| Thing { id: c.id, key: c.key, kind: c.kind, name: c.name, pos: c.pos, radius: c.radius, qty: 0, hull: String::new(), ore: String::new(), hp: None }));
        out
    }
    /// a thing by its key: a celestial's («yarilo.b1») or a ship's or an asteroid's number
    pub fn thing(&self, key: &str) -> Option<Thing> { self.things().into_iter().find(|t| t.key == key) }
    /// the asteroids near, the nearest first
    pub fn asteroids(&self) -> Vec<Thing> {
        let mut a: Vec<Thing> = self.things().into_iter().filter(|t| t.kind == "asteroid").collect();
        a.sort_by(|x, y| self.distance_to(x).total_cmp(&self.distance_to(y)));
        a
    }
    /// a hull of the content's pirates (npc, not a building): its ships are hostile to every pilot
    pub fn is_pirate(&self, hull: &str) -> bool { self.type_of(hull).is_some_and(|t| t.get("npc").is_some_and(Val::truthy) && !t.get("building").is_some_and(Val::truthy)) }
    /// a mission place's building (the content's building hulls: the bunker, the gate, the depot): it does not move; a
    /// strength of 0 — no weapon breaks it
    pub fn is_building(&self, hull: &str) -> bool { self.type_of(hull).and_then(|t| t.get("building")).is_some_and(Val::truthy) }
    /// the pirates in sight
    pub fn pirates(&self) -> Vec<Thing> { self.things().into_iter().filter(|t| t.kind == "ship" && self.is_pirate(&t.hull)).collect() }
    /// the buildings in sight (a mission's place)
    pub fn buildings(&self) -> Vec<Thing> { self.things().into_iter().filter(|t| t.kind == "ship" && self.is_building(&t.hull)).collect() }
    /// a hull's whole strength: shield + armour + structure (0 — a building no weapon breaks)
    pub fn strength_of(&self, hull: &str) -> f64 {
        let t = self.type_of(hull);
        ["shield", "armor", "structure"].iter().map(|k| t.and_then(|t| t.get(k)).and_then(Val::as_f64).unwrap_or(0.0)).sum()
    }
    /// the own ship's strength left, a share of its whole (its three layers weighed by their size: Ship.stats); None —
    /// not in space
    pub fn strength(&self) -> Option<f64> {
        let hp = self.mirror.ship(self.me()?)?.hp;
        let st = self.ship().and_then(|s| s.get("stats"));
        let whole: Vec<f64> = ["shield", "armor", "structure"].iter().map(|k| st.and_then(|s| s.get(k)).and_then(Val::as_f64).unwrap_or(1.0)).collect();
        let sum: f64 = whole.iter().sum();
        Some(if sum > 0.0 { hp.iter().zip(&whole).map(|(h, w)| *h as f64 * w).sum::<f64>() / sum } else { 1.0 })
    }
    /// the setting «combat» of the content (the places, the levels' belts and waves, the gates' range…)
    pub fn combat(&self) -> Option<&Val> { self.setting("combat") }
    /// the places of missions the pilot knows (Pilot.places), of its system
    pub fn places(&self) -> Vec<Place> {
        let list = self.pilot().and_then(|p| p.get("places")).and_then(Val::as_list).unwrap_or(&[]);
        list.iter().filter_map(|p| {
            let pos = p.get("pos")?.as_list()?;
            Some(Place { id: Id::try_from(p.get("id")?.as_int()?).ok()?, kind: p.get("kind").and_then(Val::as_str).unwrap_or("").into(), level: p.get("level").and_then(Val::as_int).unwrap_or(0),
                sys: p.get("sys").and_then(Val::as_str).unwrap_or("").into(), pos: [pos.first()?.as_f64()?, pos.get(1)?.as_f64()?, pos.get(2)?.as_f64()?], mine: p.get("mine").is_some_and(Val::truthy) })
        }).collect()
    }
    /// the own mission's place (its mark)
    pub fn my_place(&self) -> Option<Place> { self.places().into_iter().find(|p| p.mine) }
    /// from the own ship to a point, m (infinite — not in space)
    pub fn distance_to_point(&self, p: V3) -> f64 { self.me().and_then(|m| self.mirror.ship(m)).map(|s| dist(s.craft.pos, p)).unwrap_or(f64::INFINITY) }
    /// the pilot's level of a skill (0 — none)
    pub fn skill(&self, id: &str) -> i64 { self.pilot().and_then(|p| p.get("skills")).and_then(|s| s.get(id)).and_then(Val::as_int).unwrap_or(0) }
    /// the highest level of a skill in the pilot's queue (0 — none queued)
    pub fn queued(&self, id: &str) -> i64 {
        let q = self.pilot().and_then(|p| p.get("queue")).and_then(Val::as_list).unwrap_or(&[]);
        q.iter().filter(|e| e.get("skill").and_then(Val::as_str) == Some(id)).filter_map(|e| e.get("level").and_then(Val::as_int)).max().unwrap_or(0)
    }
    /// the skills the pilot has opened by reading their books (beyond the ones it has a level of)
    pub fn books(&self) -> Vec<String> {
        self.pilot().and_then(|p| p.get("books")).and_then(Val::as_list).unwrap_or(&[]).iter().filter_map(|b| b.as_str().map(str::to_string)).collect()
    }
    /// a skill open: a level of it, or its book read
    pub fn skill_open(&self, id: &str) -> bool { self.skill(id) > 0 || self.books().iter().any(|b| b == id) }
    /// the ships parked at the station the pilot is docked at (Station.ships): not the one it sits in
    pub fn parked(&self) -> Vec<Parked> {
        let list = self.station().and_then(|s| s.get("ships")).and_then(Val::as_list).unwrap_or(&[]);
        let s = |v: &Val, k: &str| v.get(k).map(json_text).unwrap_or_default();
        list.iter().map(|v| Parked { id: s(v, "id"), hull: s(v, "hull"), name: s(v, "name"),
            fit: v.get("fit").and_then(Val::as_list).unwrap_or(&[]).iter().filter_map(|f| f.as_str().map(str::to_string)).collect() }).collect()
    }
    /// the hull the pilot sits in
    pub fn hull(&self) -> String { self.ship().map(|s| s.str("hull").to_string()).unwrap_or_default() }
    /// the module types fitted on the ship
    pub fn fitted(&self) -> Vec<String> { self.modules().iter().map(|m| m.str("type").to_string()).collect() }
    /// the weapons: modules whose type does damage
    pub fn weapons(&self) -> Vec<&Obj> { self.modules().into_iter().filter(|m| self.type_of(m.str("type")).and_then(|t| t.get("damage")).and_then(Val::as_f64).is_some_and(|d| d > 0.0)).collect() }
    /// the repairs: modules whose type gives a layer back (a shield booster, an armour repairer)
    pub fn repairs(&self) -> Vec<&Obj> {
        self.modules().into_iter().filter(|m| self.type_of(m.str("type")).is_some_and(|t| ["shieldRep", "armorRep"].iter().any(|k| t.get(k).and_then(Val::as_f64).is_some_and(|x| x > 0.0)))).collect()
    }
    /// the clan that sells a thing, and its ware
    pub fn seller(&self, ty: &str) -> Option<(Clan, Ware)> {
        self.clans().into_iter().find_map(|k| { let w = k.shop.iter().find(|w| w.ty == ty).cloned()?; Some((k, w)) })
    }
    // a module of a type that harms the ship it aims at: a weapon (damage), a scrambler (noWarp)
    fn harms(&self, ty: &str) -> bool {
        self.type_of(ty).is_some_and(|t| t.get("damage").and_then(Val::as_f64).is_some_and(|d| d > 0.0) || t.get("noWarp").is_some_and(Val::truthy))
    }
    // the other ships in the view whose modules at work aim at the own ship and are of a type that passes
    fn aiming(&self, at_me: impl Fn(&str) -> bool) -> Vec<Thing> {
        let Some(me) = self.me() else { return Vec::new() };
        self.mirror.ships.iter().filter(|s| s.craft.id != me && s.fx.iter().any(|f| f.target == Some(me) && at_me(&f.ty))).map(|s| ship_thing(self, s)).collect()
    }
    /// the ships hitting the own one now: a weapon or a scrambler of theirs at work aims at it (pirates, or a pilot)
    pub fn attackers(&self) -> Vec<Thing> { self.aiming(|ty| self.harms(ty)) }
    /// the ship that holds the own one with a scrambler (its module of noWarp at work aims at it): no warp while it does
    pub fn held_by(&self) -> Option<Thing> {
        self.aiming(|ty| self.type_of(ty).and_then(|t| t.get("noWarp")).is_some_and(Val::truthy)).into_iter().next()
    }
    /// the asteroids other ships work at now (a module of theirs at work aimed at one: a drill) — what a miner leaves to them
    pub fn drilled_by_others(&self) -> std::collections::HashSet<Id> {
        let (m, me) = (&self.mirror, self.me());
        m.ships.iter().filter(|s| Some(s.craft.id) != me).flat_map(|s| s.fx.iter().filter_map(|f| f.target)).filter(|t| m.rocks.contains_key(t)).collect()
    }
    /// where distances are measured from: the own ship, and docked — the station
    pub fn origin(&self) -> Option<(V3, f64)> {
        if let Some(s) = self.me().and_then(|m| self.mirror.ship(m)) { return Some((s.craft.pos, s.craft.radius)); }
        let st = self.station()?.int("id")?;
        self.celestials().into_iter().find(|c| c.id as i64 == st).map(|c| (c.pos, c.radius))
    }
    /// from the own ship (docked — the station) to a thing's surface, m (infinite — nothing to measure from)
    pub fn distance_to(&self, t: &Thing) -> f64 { self.origin().map(|(p, r)| surface(p, r, t.pos, t.radius)).unwrap_or(f64::INFINITY) }

    /// The ticks before which the own ship cannot be within so many metres of a thing (both at their top speed towards each
    /// other); 0 — it is there, or there is nothing to tell by.
    pub fn ticks_to(&self, key: &str, m: f64) -> u64 {
        let Some(t) = self.thing(key) else { return 0 };
        let top = |id: Id| self.mirror.ship(id).map_or(0.0, |s| s.craft.vmax.max(len(s.craft.vel)));
        let v = self.me().map_or(0.0, top) + top(t.id);
        let gap = self.distance_to(&t) - m;
        if v > 0.0 && gap.is_finite() && gap > 0.0 { (gap / v / TICK).floor() as u64 } else { 0 }
    }

    /// the cargo's items: (stack id, type, qty)
    pub fn items(inv: Option<&Obj>) -> Vec<(String, String, i64)> {
        let list = inv.and_then(|i| i.get("items")).and_then(Val::as_list).unwrap_or(&[]);
        list.iter().map(|it| (it.get("id").map(json_text).unwrap_or_default(), it.get("type").and_then(Val::as_str).unwrap_or("").to_string(), it.get("qty").and_then(Val::as_int).unwrap_or(0))).collect()
    }
    /// the volume in an inventory, m³
    pub fn volume_of(&self, inv: Option<&Obj>) -> f64 {
        State::items(inv).iter().map(|(_, ty, q)| self.type_of(ty).and_then(|t| t.get("volume")).and_then(Val::as_f64).unwrap_or(0.0) * *q as f64).sum()
    }
    pub fn cargo_capacity(&self) -> f64 {
        let c = self.cargo().map(|c| c.num("capacity")).unwrap_or(0.0);
        if c > 0.0 { c } else { self.ship().and_then(|s| s.get("stats")).and_then(|s| s.get("cargo")).and_then(Val::as_f64).unwrap_or(0.0) }
    }
    /// how full the cargo is, 0…1
    pub fn cargo_fill(&self) -> f64 {
        let cap = self.cargo_capacity();
        if cap > 0.0 { self.volume_of(self.cargo()) / cap } else { 0.0 }
    }
    /// the drills: modules whose type has a yield
    pub fn drills(&self) -> Vec<&Obj> { self.modules().into_iter().filter(|m| self.type_of(m.str("type")).and_then(|t| t.get("yield")).is_some_and(Val::truthy)).collect() }
    /// the ship's targets: (id, locked)
    pub fn targets(&self) -> Vec<(Id, bool)> {
        let list = self.ship().and_then(|s| s.get("targets")).and_then(Val::as_list).unwrap_or(&[]);
        list.iter().filter_map(|t| Some((Id::try_from(t.get("id")?.as_int()?).ok()?, t.get("locked").is_some_and(Val::truthy)))).collect()
    }
    pub fn is_locked(&self, id: Id) -> bool { self.targets().iter().any(|&(t, l)| t == id && l) }
    /// the account's pilots (up to 20: 3 free, the rest with a subscription; the ones waiting are locked)
    pub fn pilots(&self) -> Vec<Val> { self.account().and_then(|a| a.get("pilots")).and_then(Val::as_list).map(<[Val]>::to_vec).unwrap_or_default() }
    /// the account's training (None — a game without the rule: every pilot learns)
    pub fn training(&self) -> Option<Training> {
        let t = self.account()?.get("training")?;
        let n = |k: &str| t.get(k).and_then(Val::as_f64).unwrap_or(0.0);
        let places = n("places") as usize;
        let on: Vec<String> = t.get("on")?.as_list()?.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
        let pilots = self.pilots().iter().map(|p| {
            let s = |k: &str| p.get(k).and_then(Val::as_str).unwrap_or("").to_string();
            Learner {
                id: s("id"),
                name: s("name"),
                on: on.iter().take(places).any(|x| *x == s("id")),
                queue: p.get("train").and_then(|x| x.get("queue")).and_then(Val::as_int).unwrap_or(0),
                locked: p.get("locked").is_some_and(Val::truthy),
            }
        }).collect();
        Some(Training { places, max: n("max") as usize, saved: n("saved") as i64, price: n("price") as i64, pilots })
    }
    /// what the key may do (None — everything: a key without rights, or the player's own connection)
    pub fn rights(&self) -> Option<Rights> {
        let r = self.account()?.get("rights").filter(|r| matches!(r, Val::Map(_)))?;
        let on = |k: &str| r.get(k).is_some_and(Val::truthy);
        Some(Rights { buy: on("buy"), token: on("token"), day: r.get("day").and_then(Val::as_int), safe: r.get("safe").and_then(Val::as_f64), spent: r.get("spent").and_then(Val::as_int).unwrap_or(0) })
    }
    // ---------------- the systems and the gates between them ----------------
    /// the system the pilot is in («yarilo»; not in a game yet — empty)
    pub fn system_id(&self) -> &str { self.pilot().and_then(|p| p.get("system")).and_then(|s| s.get("id")).and_then(Val::as_str).unwrap_or("") }
    /// a place of the system the pilot is in, by its key
    pub fn is_here(&self, key: &str) -> bool { self.system_id().is_empty() || system_of(key) == self.system_id() }
    /// a place's name by its key in any system: a station's, a belt's, a gate's (not known — the key)
    pub fn place_name(&self, key: &str) -> String {
        let row = |t: &str| self.content(t).iter().find(|x| x.get("id").and_then(Val::as_str) == Some(key)).and_then(|x| x.get("name")).and_then(Val::as_str).map(str::to_string);
        ["station", "belt", "gate", "system"].iter().find_map(|t| row(t)).unwrap_or_else(|| key.to_string())
    }
    /// a system's security (not known — None)
    pub fn security_of(&self, system: &str) -> Option<f64> {
        self.content("system").iter().find(|s| s.get("id").and_then(Val::as_str) == Some(system)).and_then(|s| s.get("security")).and_then(Val::as_f64)
    }
    /// a system the key may jump into: no less safe than its limit
    pub fn system_allowed(&self, system: &str) -> bool {
        let Some(safe) = self.rights().and_then(|r| r.safe) else { return true };
        self.security_of(system).is_none_or(|x| x >= safe - 1e-9)
    }
    /// The way to a system by the gates, the fewest jumps, through none the key may not enter: the gates' keys in turn
    /// (Ship.jump each: the ship flies to it by itself). Empty — it is here; None — no way.
    pub fn route(&self, to: &str) -> Option<Vec<String>> { self.route_from(self.system_id(), to) }
    /// the same from any system
    pub fn route_from(&self, from: &str, to: &str) -> Option<Vec<String>> {
        if from.is_empty() || from == to { return Some(Vec::new()); }
        let s = |g: &Val, f: &str| g.get(f).and_then(Val::as_str).unwrap_or("").to_string();
        let sec = |k: &str| self.security_of(system_of(k)).unwrap_or(1.0);
        // (a key's limit keeps out of a system less safe than the one before it — never in one)
        let open = |g: &str, t: &str| self.system_allowed(system_of(t)) || sec(t) >= sec(g);
        let gates: Vec<(String, String)> = self.content("gate").iter().map(|g| (s(g, "id"), s(g, "to"))).filter(|(g, t)| open(g, t)).collect();
        // (a system reached → the gate it was entered by)
        let mut came: Vec<(String, Option<String>)> = vec![(from.to_string(), None)];
        let mut i = 0;
        while i < came.len() {
            let at = came[i].0.clone();
            for (g, t) in gates.iter().filter(|(g, _)| system_of(g) == at) {
                if came.iter().any(|(k, _)| k == system_of(t)) { continue; }
                came.push((system_of(t).to_string(), Some(g.clone())));
                if system_of(t) != to { continue; }
                let mut way = Vec::new();
                let mut by = Some(g.clone());
                while let Some(g) = by {
                    by = came.iter().find(|(k, _)| k == system_of(&g)).and_then(|x| x.1.clone());
                    way.insert(0, g);
                }
                return Some(way);
            }
            i += 1;
        }
        None
    }

    /// the station nearest to a system by its key: one of that system, else the one the fewest jumps from it
    pub fn station_near(&self, system: &str) -> Option<String> {
        self.content("station").iter().filter_map(|x| x.get("id").and_then(Val::as_str))
            .filter_map(|k| Some((self.route_from(system, system_of(k))?.len(), k))).min_by_key(|x| x.0).map(|x| x.1.to_string())
    }

    /// a belt the key may fly to: its security no lower than the key's limit (the belt's own, else its system's; not
    /// known — allowed: the server says)
    pub fn belt_allowed(&self, key: &str) -> bool {
        let Some(safe) = self.rights().and_then(|r| r.safe) else { return true };
        let row = |table: &str, id: &str| self.content(table).iter().find(|b| b.get("id").and_then(Val::as_str) == Some(id));
        let sec = |v: &Val| v.get("security").and_then(Val::as_f64);
        let belt = row("belt", key);
        belt.and_then(sec).or_else(|| belt.and_then(|b| row("system", b.get("system").and_then(Val::as_str)?)).and_then(sec)).is_none_or(|x| x >= safe - 1e-9)
    }
    /// the fleet of the hull the pilot sits in: «miner» (the starting ships: a hull that names none), «barge», «frigate»…
    pub fn fleet(&self) -> String { self.type_of(&self.hull()).and_then(|t| t.get("fleet")).and_then(Val::as_str).unwrap_or("miner").to_string() }
    /// a belt whose rocks the own ship may drill: one that names the fleets that may (its mine: the starting field lets only
    /// miners) has the own ship's among them
    pub fn belt_digs(&self, key: &str) -> bool {
        let fleet = self.fleet();
        let mine = self.content("belt").iter().find(|b| b.get("id").and_then(Val::as_str) == Some(key)).and_then(|b| b.get("mine")).and_then(Val::as_list).unwrap_or(&[]);
        mine.is_empty() || mine.iter().any(|f| f.as_str() == Some(fleet.as_str()))
    }
    /// a belt open to the own ship and the key: it may be flown to and its rocks drilled
    pub fn belt_open(&self, key: &str) -> bool { self.belt_allowed(key) && self.belt_digs(key) }
    /// units of an item's type in an inventory
    pub fn units(inv: Option<&Obj>, ty: &str) -> i64 { State::items(inv).iter().filter(|(_, t, _)| t == ty).map(|i| i.2).sum() }

    /// the game's clans (HELLO info.clans), each at its station
    pub fn clans(&self) -> Vec<Clan> {
        let list = self.info.get("clans").and_then(Val::as_list).unwrap_or(&[]);
        list.iter().map(|k| {
            let s = |v: &Val, f: &str| v.get(f).and_then(Val::as_str).unwrap_or("").to_string();
            let agents = k.get("agents").and_then(Val::as_list).unwrap_or(&[]).iter().map(|a| Agent {
                level: a.get("level").and_then(Val::as_int).unwrap_or(0),
                name: s(a, "name"),
                need: a.get("need").and_then(Val::as_f64).unwrap_or(0.0),
                open: a.get("open").is_some_and(Val::truthy),
                volume: a.get("volume").and_then(Val::as_f64).unwrap_or(0.0),
                reward: a.get("reward").and_then(Val::as_int).unwrap_or(0),
                fleet: s(a, "fleet"),
                place: a.get("place").is_some_and(Val::truthy),
                place_to: a.get("placeTo").and_then(Val::as_f64),
                station: Some(s(a, "station")).filter(|x| !x.is_empty()).unwrap_or_else(|| s(k, "station")),
            }).collect();
            let money = k.get("money").and_then(Val::as_list).unwrap_or(&[]).iter().filter_map(|w| w.as_str().map(str::to_string)).collect();
            let shop = k.get("shop").and_then(Val::as_list).unwrap_or(&[]).iter().map(|w| Ware {
                ty: s(w, "type"),
                price: w.get("price").and_then(Val::as_int).unwrap_or(0),
                later: w.get("later").and_then(Val::as_str).map(str::to_string),
                needs: w.get("needs").and_then(Val::as_list).unwrap_or(&[]).iter().filter_map(|n| {
                    let n = n.as_list()?;
                    Some((n.first()?.as_str()?.to_string(), n.get(1)?.as_int()?))
                }).collect(),
            }).collect();
            Clan { id: s(k, "id"), name: s(k, "name"), race: s(k, "race"), station: s(k, "station"), money, agents, shop }
        }).collect()
    }
    pub fn clan(&self, id: &str) -> Option<Clan> { self.clans().into_iter().find(|k| k.id == id) }
    /// the station the agent of a clan's level sits at: its missions are taken and handed in there
    pub fn seat_of(&self, clan: &str, level: i64) -> Option<String> {
        let k = self.clan(clan)?;
        Some(k.agents.iter().find(|a| a.level == level).map(|a| a.station.clone()).unwrap_or(k.station))
    }
    /// the clans with agents at a station (its key), each with those that sit there
    pub fn agents_at(&self, station: &str) -> Vec<Clan> {
        self.clans().into_iter().map(|mut k| { k.agents.retain(|a| a.station == station); k }).filter(|k| !k.agents.is_empty()).collect()
    }
    /// the clan whose home a station is (its key): its shop is there
    pub fn clan_at(&self, station: &str) -> Option<Clan> { self.clans().into_iter().find(|k| k.station == station) }
    /// the pilot's rating with a clan, 0…10 (none yet — 0): it opens the agents of the higher levels
    pub fn rating(&self, clan: &str) -> f64 { self.standing(clan, "rating").and_then(Val::as_f64).unwrap_or(0.0) }
    /// the clan's money the pilot has
    pub fn money(&self, clan: &str) -> i64 { self.standing(clan, "jetons").and_then(Val::as_int).unwrap_or(0) }
    fn standing(&self, clan: &str, f: &str) -> Option<&Val> { self.pilot()?.get("clans")?.get(clan)?.get(f) }
    /// the agent of a clan the pilot may take a mission from now: the highest level offered whose rating it has
    pub fn agent_for(&self, clan: &Clan) -> Option<Agent> {
        let r = self.rating(&clan.id);
        clan.agents.iter().filter(|a| a.open && r >= a.need - 1e-9).max_by_key(|a| a.level).cloned()
    }
    /// the pilot's mission, None — none taken
    pub fn mission(&self) -> Option<Mission> { self.pilot()?.get("mission").and_then(Mission::of) }
    /// the station the pilot is docked at: its key («yarilo.st1»)
    pub fn station_key(&self) -> Option<&str> { self.station().map(|s| s.str("key")).filter(|k| !k.is_empty()) }
    /// the belts of the content with an ore (their keys): where a mission's ore is mined
    pub fn belts_with(&self, ore: &str) -> Vec<String> {
        self.content("belt").iter().filter(|b| b.get("ores").and_then(|o| o.get(ore)).and_then(Val::as_f64).is_some_and(|w| w > 0.0))
            .filter_map(|b| b.get("id").and_then(Val::as_str).map(str::to_string)).collect()
    }

    fn receive(&mut self, b: &[u8]) {
        self.bytes += b.len() as u64;
        let Ok(p) = Pkt::decode(b) else { return };
        match p {
            Pkt::Hello { schema, info } => {
                self.schema = schema;
                self.info = info;
                // the rules of flight from the content, as the server has them
                let rules = self.setting("rules").cloned().unwrap_or(Val::Null);
                self.mirror = Mirror::new(Rules::from_setting(|k| rules.get(k).and_then(Val::as_f64)));
                self.system = None;
                // the sandbox's world: where it is, how fast it goes
                if let Some(l) = self.info.get("lab") {
                    let time = self.info.get("time").and_then(Val::as_f64).unwrap_or(0.0);
                    if self.clock.takes_turns() { self.clock.came((time / TICK).round() as u64); }
                    if let Some(p) = l.get("pace").and_then(Val::as_f64) { self.clock.set_pace(p); }
                }
            }
            Pkt::Add { id, class, state } => {
                let cls = self.schema.get(class as usize).map(|s| s.name.clone()).unwrap_or_default();
                self.objects.insert(id, Obj { id, cls, class, state });
            }
            Pkt::Remove { id } => {
                self.objects.remove(&id);
                self.removed.push(id);
            }
            Pkt::Event { id, event, data } => {
                let Some(o) = self.objects.get_mut(&id) else { return };
                let name = self.schema.get(o.class as usize).and_then(|s| s.events.get(event as usize)).cloned().unwrap_or_default();
                if name == "changed" {
                    if let (Val::Map(st), Val::Map(patch)) = (&mut o.state, &data) {
                        for (k, v) in patch {
                            match st.iter_mut().find(|(x, _)| x == k) {
                                Some(e) => e.1 = v.clone(),
                                None => st.push((k.clone(), v.clone())),
                            }
                        }
                    }
                    // docked: nothing in view any more (the next view starts with reset)
                    if o.cls == "Ship" && data.get("entity").is_some_and(Val::is_null) { self.mirror.clear(); }
                }
                let cls = o.cls.clone();
                if cls == "Pilot" && name == "notice" {
                    self.notice_seq += 1;
                    let s = |k: &str| data.get(k).and_then(Val::as_str).unwrap_or("").to_string();
                    self.notices.push_back(Notice { seq: self.notice_seq, key: s("key"), args: data.get("args").cloned().unwrap_or(Val::map()), text: s("text") });
                    if self.notices.len() > NOTICES_KEPT { self.notices.pop_front(); }
                }
                if cls == "Lobby" && name == "kicked" { self.kicked = Some(data.clone()); }
                self.events.push(Event { id, cls, name, data });
                if self.events.len() > EVENTS_KEPT { self.events.drain(..self.events.len() - EVENTS_KEPT); }
            }
            Pkt::Result { call, ok, value } => {
                if let Some(tx) = self.pending.remove(&call) { let _ = tx.send(if ok { Ok(value) } else { Err(CallError::of(value)) }); }
            }
            Pkt::Tick { tick, view } => {
                self.ticks += 1;
                self.tick_bytes += b.len() as u64;
                self.keys += view.key.len() as u64;
                let sid = self.pilot().and_then(|p| p.get("system")).and_then(|s| s.get("id")).and_then(Val::as_str).map(str::to_string);
                if sid.is_some() && sid != self.system {
                    let list: Vec<(Id, Target)> = self.celestials().into_iter().map(|c| (c.id, Target { pos: c.pos, radius: c.radius })).collect();
                    self.mirror.set_celestials(list);
                    self.system = sid;
                }
                self.mirror.me = self.me();
                self.mirror.apply(tick, &view);
                if self.mirror.lost {
                    self.lost += 1;
                    self.resync();
                } else if view.sum.is_some() {
                    self.sums += 1;
                }
            }
            Pkt::Ping { n } => self.send(&Pkt::Pong { n }),
            Pkt::Pong { n } => {
                self.pong_at = Instant::now();
                if self.clock.takes_turns() && n >= 1.0 {
                    self.clock.came(n as u64);
                    self.turns += 1;
                }
                self.pongs.push(n);
                if self.pongs.len() > 100 { self.pongs.remove(0); }
            }
            Pkt::Call { .. } => {}
        }
    }

    // the flight went another way than the server's: the whole view anew (Ship.resync; the server allows it once in 2 s)
    fn resync(&mut self) {
        if !self.auto_resync || self.resync_at.is_some_and(|t| self.beat() - t < 2.0) { return; }
        let Some(ship) = self.ship().filter(|s| s.int("entity").is_some()) else { return };
        let Some(method) = self.schema.get(ship.class as usize).and_then(|c| c.rpc.iter().position(|m| m == "resync")) else { return };
        let (id, method) = (ship.id, method as u32);
        self.resync_at = Some(self.beat());
        let call = self.call_id();
        self.send(&Pkt::Call { call, id, method, args: Val::map() });
    }
    // the seconds the server's budgets are counted in: the wall's, the world's where it takes turns
    fn beat(&self) -> f64 { if self.clock.takes_turns() { self.clock.now() } else { self.began.elapsed().as_secs_f64() } }
    fn call_id(&mut self) -> u32 {
        self.next_call += 1;
        self.next_call
    }
    fn send(&self, p: &Pkt) { let _ = self.out.send(Wire::Frame(Bytes::from(p.encode()))); }
}

fn celestial_of(c: &Val) -> Option<Celestial> {
    let p = c.get("pos")?.as_list()?;
    Some(Celestial {
        id: Id::try_from(c.get("id")?.as_int()?).ok()?,
        key: c.get("key").and_then(Val::as_str).unwrap_or("").to_string(),
        kind: c.get("kind").and_then(Val::as_str).unwrap_or("").to_string(),
        name: c.get("name").and_then(Val::as_str).unwrap_or("").to_string(),
        pos: [p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?],
        radius: c.get("radius").and_then(Val::as_f64).unwrap_or(0.0),
    })
}
// a value as the text a person or a call takes (a string as it is)
fn json_text(v: &Val) -> String { v.as_str().map(str::to_string).unwrap_or_else(|| serde_json::Value::from(v).to_string()) }

enum Wire {
    Frame(Bytes),
    Close,
}

/// A run of the sandbox: its task, in the connection's language what is to be done and how it is counted, and how many of
/// the game's seconds it lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct LabRun {
    pub task: String,
    pub name: String,
    pub goal: String,
    pub count: String,
    pub end: f64,
}

/// How to connect.
#[derive(Clone, Debug)]
pub struct Options {
    /// the address the connection says it comes from (X-Forwarded-For, as the portal passes it on; the server's tests)
    pub from: Option<String>,
    /// the language of the server's words, the content's names among them: ru, en, es, pt (?lang=; none — ru)
    pub lang: Option<String>,
    /// calls a second the client allows itself (the server refuses what is over 30)
    pub calls_per_second: u32,
    pub call_timeout: Duration,
    pub connect_timeout: Duration,
    /// the flight found to differ — the view asked anew by itself (Ship.resync)
    pub resync: bool,
    /// the time the bot lives by (clock.rs), its own over its connections; None — as the address says
    pub clock: Option<Clock>,
}
impl Default for Options {
    fn default() -> Options {
        Options { from: None, lang: None, calls_per_second: CALLS_PER_SECOND - 5, call_timeout: secs(20.0), connect_timeout: secs(10.0), resync: true, clock: None }
    }
}

/// A connection to the game.
#[derive(Clone)]
pub struct Client {
    state: Arc<Mutex<State>>,
    out: mpsc::UnboundedSender<Wire>,
    changed: Arc<Notify>,
    sent: Arc<tokio::sync::Mutex<VecDeque<f64>>>,
    opts: Options,
    clock: Clock,
}

pub fn secs(s: f64) -> Duration { Duration::from_secs_f64(s) }

// wss://: TLS by rustls (ring) with the Mozilla roots (webpki-roots) — the same on every system, no OpenSSL; one config
// for all the connections of a program
fn tls() -> tokio_tungstenite::Connector {
    static CONFIG: std::sync::OnceLock<Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // ring, as the game server's TLS (a second provider in one program makes rustls's ClientConfig::builder() refuse;
        // aws-lc-rs, with the post-quantum key exchange, wants cmake and NASM to build): rustls 0.23.48 deprecates it for that
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().expect("TLS 1.2, 1.3")
            .with_root_certificates(roots).with_no_client_auth())
    });
    tokio_tungstenite::Connector::Rustls(config.clone())
}

impl Client {
    /// a connection; back when the server's HELLO is here
    pub async fn connect(url: &str) -> Result<Client, CallError> { Client::connect_with(url, Options::default()).await }
    /// a connection that says it comes from an address (X-Forwarded-For, as the portal passes it on)
    pub async fn connect_from(url: &str, from: Option<&str>) -> Result<Client, CallError> {
        Client::connect_with(url, Options { from: from.map(str::to_string), ..Options::default() }).await
    }
    pub async fn connect_with(url: &str, opts: Options) -> Result<Client, CallError> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let clock = opts.clock.clone().unwrap_or_else(|| Clock::of(url, 1.0));
        let mut url = with_param(url, VERSION_PARAM, &PROTOCOL_VERSION.to_string());
        if let Some(l) = &opts.lang { url = with_param(&url, "lang", l); }
        let offline = |why: String| CallError::own(code::OFFLINE, "net.offline", format!("Нет связи с сервером {url}: {why}"));
        let mut req = url.as_str().into_client_request().map_err(|e| offline(e.to_string()))?;
        if let Some(ip) = &opts.from { req.headers_mut().insert("x-forwarded-for", ip.parse().map_err(|_| offline("bad address".into()))?); }
        let tls = url.starts_with("wss:").then(tls);
        let (ws, _) = tokio::time::timeout(opts.connect_timeout, tokio_tungstenite::connect_async_tls_with_config(req, None, false, tls))
            .await.map_err(|_| offline("no answer".into()))?.map_err(|e| offline(e.to_string()))?;
        let (mut sink, mut stream) = ws.split();
        let (out, mut rx) = mpsc::unbounded_channel::<Wire>();
        let state = Arc::new(Mutex::new(State {
            schema: vec![],
            info: Val::Null,
            objects: BTreeMap::new(),
            removed: vec![],
            events: vec![],
            notices: VecDeque::new(),
            notice_seq: 0,
            mirror: Mirror::new(Rules::from_setting(|_| None)),
            system: None,
            lost: 0,
            sums: 0,
            ticks: 0,
            tick_bytes: 0,
            keys: 0,
            bytes: 0,
            kicked: None,
            closed: None,
            pongs: vec![],
            pong_at: Instant::now(),
            turns: 0,
            resync_at: None,
            auto_resync: opts.resync,
            clock: clock.clone(),
            began: Instant::now(),
            next_call: 0,
            pending: HashMap::new(),
            out: out.clone(),
        }));
        let changed = Arc::new(Notify::new());
        tokio::spawn(async move {
            while let Some(w) = rx.recv().await {
                let r = match w {
                    Wire::Frame(b) => sink.send(Message::Binary(b)).await,
                    Wire::Close => {
                        let _ = sink.close().await;
                        break;
                    }
                };
                if r.is_err() { break; }
            }
        });
        let (st, ch) = (state.clone(), changed.clone());
        tokio::spawn(async move {
            while let Some(m) = stream.next().await {
                match m {
                    Ok(Message::Binary(b)) => st.lock().unwrap().receive(&b),
                    Ok(Message::Close(f)) => {
                        st.lock().unwrap().closed = Some(f.map(|f| (u16::from(f.code), f.reason.to_string())).unwrap_or((1005, String::new())));
                        break;
                    }
                    Err(_) => break,
                    _ => {}
                }
                ch.notify_waiters();
            }
            let mut s = st.lock().unwrap();
            if s.closed.is_none() { s.closed = Some((1006, String::new())); }
            // the calls still waiting are answered: the connection is gone
            for (_, tx) in s.pending.drain() { let _ = tx.send(Err(disconnected())); }
            drop(s);
            ch.notify_waiters();
        });
        let c = Client { state, out, changed, sent: Arc::default(), opts, clock };
        // connected once the Lobby is here: it comes in a packet of its own after HELLO, and the login is its call
        c.wait_here(|s| s.lobby().is_some() || s.closed.is_some(), c.opts.connect_timeout).await;
        let (closed, hello, lobby) = { let s = c.state(); (s.closed.clone(), !s.schema.is_empty(), s.lobby().is_some()) };
        if !lobby {
            c.close();
            return Err(match closed {
                // another version of the protocol: the server said so as it closed
                Some((code, reason)) if code == CLOSE_VERSION => {
                    let (key, args) = refusal_of(&reason).unwrap_or(("net.version".into(), Val::map()));
                    let n = |k: &str| args.get(k).and_then(Val::as_int).unwrap_or(0);
                    let message = format!("Клиент устарел: он говорит на протоколе {}, сервер — на {}", n("client"), n("server"));
                    CallError { code: code::VERSION.into(), key: key.clone(), message: message.clone(), value: val!({ "code": code::VERSION, "key": key, "args": args, "message": message }) }
                }
                Some((code, reason)) => offline(format!("закрыто ({code} {reason})")),
                None => offline(if hello { "нет объекта Lobby" } else { "нет HELLO" }.into()),
            });
        }
        let pinger = c.clone();
        tokio::spawn(async move { pinger.keep_alive().await });
        Ok(c)
    }

    // a ping every PING_EVERY; no answer for DEAD_AFTER — the connection is closed (a server gone silent)
    async fn keep_alive(self) {
        let mut n = 0.0;
        loop {
            tokio::time::sleep(PING_EVERY).await;
            if self.state().closed.is_some() { return; }
            if self.state().pong_at.elapsed() > DEAD_AFTER {
                self.close();
                return;
            }
            n += 1.0;
            // (a sandbox that waits for the bot would take a number ahead of its world for a turn)
            self.send(&Pkt::Ping { n: if self.clock.takes_turns() { 0.0 } else { n } });
        }
    }

    /// what the connection knows now (hold it briefly: the frames wait while it is held)
    pub fn state(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap() }

    /// the time the bot lives by
    pub fn clock(&self) -> &Clock { &self.clock }
    /// wait till cond holds (false — not in time); where the world waits for the bot — the world let go till then
    pub async fn wait(&self, cond: impl Fn(&State) -> bool, timeout: Duration) -> bool { self.wait_for(cond, timeout, Look::Tick).await }
    /// the same, the world let go as far as it may before the condition can hold (Look): fewer exchanges, the same moment
    pub async fn wait_for(&self, cond: impl Fn(&State) -> bool, timeout: Duration, look: Look) -> bool {
        if !self.clock.takes_turns() { return self.wait_here(cond, timeout).await; }
        let end = self.clock.now() + timeout.as_secs_f64();
        loop {
            if cond(&self.state()) { return true; }
            let left = ((end - self.clock.now()) / TICK - 1e-9).ceil();
            if left < 1.0 || self.closed() { return false; }
            let step = match &look {
                Look::Tick => self.clock.step(),
                Look::News => u64::MAX,
                Look::Near(key, m) => self.state().ticks_to(key, *m).max(self.clock.step()),
            };
            self.turn(self.clock.tick() + step.min(left as u64)).await;
        }
    }
    /// nothing done for so long (of the world's time where it waits for the bot); at once when the connection is gone
    pub async fn sleep(&self, d: Duration) {
        if !self.clock.takes_turns() {
            self.wait_here(|s| s.closed.is_some(), d).await;
            return;
        }
        let end = self.clock.tick().saturating_add((d.as_secs_f64() / TICK - 1e-9).ceil().max(1.0) as u64);
        while self.clock.tick() < end && !self.closed() { self.turn(end).await; }
    }
    /// The world let go to a tick (no further than the clock's gate lets now); back when it is there or has something to
    /// tell — it is in the state —, or the connection is gone.
    pub async fn turn(&self, tick: u64) {
        let n = tokio::select! {
            n = self.clock.allowed(tick) => n,
            _ = self.gone() => return,
        };
        let was = self.state().turns;
        self.send(&Pkt::Ping { n: n as f64 });
        self.wait_here(move |s| s.closed.is_some() || s.turns > was, Duration::MAX).await;
    }
    async fn gone(&self) { self.wait_here(|s| s.closed.is_some(), Duration::MAX).await; }

    // the wait by the wall's clock
    async fn wait_here(&self, cond: impl Fn(&State) -> bool, timeout: Duration) -> bool {
        let end = tokio::time::Instant::now() + timeout.min(Duration::from_secs(10 * 365 * 86_400));
        loop {
            let n = self.changed.notified();
            tokio::pin!(n);
            n.as_mut().enable();
            if cond(&self.state()) { return true; }
            if tokio::time::timeout_at(end, n).await.is_err() { return cond(&self.state()); }
        }
    }
    /// wait till cond holds: not in time — timeout, the connection gone — disconnected
    pub async fn until(&self, cond: impl Fn(&State) -> bool, timeout: Duration) -> Result<(), CallError> { self.until_for(cond, timeout, Look::Tick).await }
    /// the same by what it looks out for (wait_for)
    pub async fn until_for(&self, cond: impl Fn(&State) -> bool, timeout: Duration, look: Look) -> Result<(), CallError> {
        if self.wait_for(|s| cond(s) || s.closed.is_some(), timeout, look).await {
            if cond(&self.state()) { Ok(()) } else { Err(disconnected()) }
        } else {
            Err(CallError::own(code::TIMEOUT, "net.timeout", format!("Не дождались за {} с", timeout.as_secs())))
        }
    }
    /// till the client has had tick n
    pub async fn wait_tick(&self, n: u64) -> bool { self.wait(|s| s.mirror.tick >= n, secs(10.0)).await }

    /// a call to an object: by its class (the first of it) or its id
    pub async fn call(&self, obj: impl Into<ObjRef>, method: &str, args: Val) -> Result<Val, CallError> {
        let (id, idx) = {
            let s = self.state();
            let o = match obj.into() {
                ObjRef::Cls(c) => s.find(&c).cloned(),
                ObjRef::Id(i) => s.objects.get(&i).cloned(),
            };
            let Some(o) = o else { return Err(CallError::own(code::NO_OBJECT, "net.no_object", "Этого объекта уже нет")) };
            let Some(idx) = s.schema.get(o.class as usize).and_then(|c| c.rpc.iter().position(|m| m == method)) else {
                return Err(CallError::own(code::NO_METHOD, "net.no_method", format!("Нет команды {}.{method}", o.cls)));
            };
            (o.id, idx as u32)
        };
        self.call_raw(id, idx, args).await
    }
    /// a call by the object's id and the method's index, as they travel
    pub async fn call_raw(&self, id: u32, method: u32, args: Val) -> Result<Val, CallError> {
        self.throttle().await;
        let (tx, rx) = oneshot::channel();
        {
            let mut s = self.state();
            if s.closed.is_some() { return Err(disconnected()); }
            let call = s.call_id();
            s.pending.insert(call, tx);
            s.send(&Pkt::Call { call, id, method, args });
        }
        match tokio::time::timeout(self.opts.call_timeout, rx).await {
            Ok(r) => r.unwrap_or_else(|_| Err(disconnected())),
            Err(_) => Err(CallError::own(code::TIMEOUT, "net.timeout", "Сервер не ответил")),
        }
    }
    // no more than calls_per_second in any second: the rest wait their turn
    async fn throttle(&self) {
        if self.opts.calls_per_second == 0 { return; }
        let mut sent = self.sent.lock().await;
        loop {
            let now = self.state().beat();
            while sent.front().is_some_and(|t| now - t >= 1.0) { sent.pop_front(); }
            if sent.len() < self.opts.calls_per_second as usize {
                sent.push_back(now);
                return;
            }
            let wait = secs((1.0 - (now - sent.front().unwrap())).max(0.0) + 0.005);
            if self.clock.takes_turns() { self.turn(self.clock.tick() + 1).await; } else { tokio::time::sleep(wait).await; }
            if self.closed() { return; }
        }
    }
    /// everything the server sent before now is here: a ping and its pong (the server answers in order)
    pub async fn sync(&self) -> bool {
        let n = {
            let mut s = self.state();
            -(s.call_id() as f64)
        };
        self.send(&Pkt::Ping { n });
        self.wait_here(|s| s.pongs.contains(&n) || s.closed.is_some(), secs(10.0)).await
    }
    pub fn send(&self, p: &Pkt) { let _ = self.out.send(Wire::Frame(Bytes::from(p.encode()))); }
    pub fn send_bytes(&self, b: Vec<u8>) { let _ = self.out.send(Wire::Frame(Bytes::from(b))); }

    /// a device's token: its account, then into its pilot (the one asked, or the last one flown, or the first)
    pub async fn login_token(&self, token: &str, pilot: Option<&str>) -> Result<(Val, Option<Val>), CallError> {
        let r = self.call("Lobby", "loginToken", val!({ "token": token })).await?;
        let acc = r.get("account").cloned().unwrap_or(Val::Null);
        let id = pilot.map(str::to_string).or_else(|| acc.get("last").and_then(Val::as_str).map(str::to_string)).or_else(|| {
            acc.get("pilots").and_then(Val::as_list).and_then(|l| l.first()).and_then(|p| p.get("id")).and_then(Val::as_str).map(str::to_string)
        });
        let pilot = match id {
            Some(id) => Some(self.call("Account", "enter", val!({ "pilot": id })).await?.get("pilot").cloned().unwrap_or(Val::Null)),
            None => None,
        };
        Ok((acc, pilot))
    }
    /// an API key (a bot); pilot — enter it at once (its id)
    pub async fn login_key(&self, key: &str, pilot: Option<&str>) -> Result<Val, CallError> {
        let mut a = val!({ "key": key });
        if let Some(p) = pilot { a.set("pilot", p); }
        self.call("Lobby", "loginKey", a).await
    }
    /// the account's pilot by id or name (any case); None — the first not locked
    pub fn pick_pilot(&self, which: Option<&str>) -> Result<Val, CallError> {
        let list = self.state().pilots();
        let s = |p: &Val, k: &str| p.get(k).and_then(Val::as_str).unwrap_or("").to_string();
        if list.is_empty() { return Err(CallError::own(code::NO_PILOT, "", "В аккаунте нет пилотов — заведите пилота в игре")); }
        let Some(w) = which.map(str::trim).filter(|w| !w.is_empty()) else {
            return Ok(list.iter().find(|p| !p.get("locked").is_some_and(Val::truthy)).unwrap_or(&list[0]).clone());
        };
        let q = w.to_lowercase();
        list.iter().find(|p| s(p, "id") == w).or_else(|| list.iter().find(|p| s(p, "name").to_lowercase() == q)).cloned().ok_or_else(|| {
            let names: Vec<String> = list.iter().map(|p| s(p, "name")).collect();
            CallError::own(code::NO_PILOT, "", format!("Нет пилота «{w}»; в аккаунте: {}", names.join(", ")))
        })
    }
    /// into a pilot of the account (by id or name; None — the first free) and wait for its objects
    pub async fn enter(&self, which: Option<&str>) -> Result<Val, CallError> {
        let p = self.pick_pilot(which)?;
        let id = p.get("id").and_then(Val::as_str).unwrap_or("").to_string();
        if self.pilot().map(|x| x.str("id").to_string()) != Some(id.clone()) {
            self.call("Account", "enter", val!({ "pilot": id.as_str() })).await?;
            self.until(|s| s.pilot().is_some_and(|x| x.str("id") == id) && s.ship().is_some(), secs(15.0)).await?;
        }
        Ok(p)
    }

    pub fn find(&self, cls: &str) -> Option<Obj> { self.state().find(cls).cloned() }
    pub fn pilot(&self) -> Option<Obj> { self.find("Pilot") }
    pub fn ship(&self) -> Option<Obj> { self.state().ship().cloned() }
    pub fn account(&self) -> Option<Obj> { self.find("Account") }
    pub fn me(&self) -> Option<Id> { self.state().me() }
    /// the events so far, taken
    pub fn take_events(&self) -> Vec<Event> { std::mem::take(&mut self.state().events) }
    pub fn closed(&self) -> bool { self.state().closed.is_some() }
    /// the flight found to differ: the view asked anew by the client itself (on by default) or left to the caller
    pub fn auto_resync(&self, on: bool) { self.state().auto_resync = on; }
    pub fn close(&self) { let _ = self.out.send(Wire::Close); }
}

/// An object to call: its class's name (the first of it) or its id.
pub enum ObjRef {
    Cls(String),
    Id(u32),
}
impl From<&str> for ObjRef { fn from(s: &str) -> ObjRef { ObjRef::Cls(s.to_string()) } }
impl From<u32> for ObjRef { fn from(i: u32) -> ObjRef { ObjRef::Id(i) } }
impl From<&Obj> for ObjRef { fn from(o: &Obj) -> ObjRef { ObjRef::Id(o.id) } }
