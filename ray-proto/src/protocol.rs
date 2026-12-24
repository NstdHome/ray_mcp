// The wire protocol between the game server and its clients: binary WebSocket frames, one packet a frame, in postcard
// (serde) — numbers as varints, f64 as its 8 bytes (every bit kept: the clients fly by them), strings as UTF-8 with a
// length. Network objects: the server sends a schema first (class names with their method
// and event names), after that a call or an event travels as an index into its class's sorted list, never as a name.
//
//   Hello   S→C  schema, info           schema[classId] = { name, rpc: [...], events: [...] }; info: version, tick…
//   Add     S→C  objId, classId, state  a network object appears; state is the class's own snapshot
//   Remove  S→C  objId
//   Event   S→C  objId, eventIdx, data  the server calls the client ('changed' carries a patch of the state)
//   Call    C→S  callId, objId, rpcIdx, args
//   Result  S→C  callId, ok, value      ok: value is the result; not ok: value is { code, key, args, message, data }
//   Tick    S→C  tick, view             once a tick; world time is tick × TICK. In space: what changed in what the pilot
//                                       knows — the ships' courses, not their motion: the client flies them itself
//                                       (mirror.rs has what each part of a view is)
//   Ping    C→S  n   →   Pong S→C n
//
// States, arguments, results and events are Val — JSON's shapes, so the browser and the bots read them as before; the
// view, which goes every tick to every pilot, is typed and compact. Entities in space (celestials, ships, asteroids)
// have short numeric ids (motion.rs Id).
use crate::motion::{Id, Nav, V3, TICK};
use crate::val::Val;
use serde::de::{SeqAccess, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

// 2: binary frames (1 was JSON); 3: a ship's working modules in the view (Entity::Ship fx, the part fx) — what every
// pilot who sees the ship sees it do; 4: bodies collide (motion.rs collide) — a ship's mass (Entity::Ship), an
// asteroid's radius as it shrinks while mined (Upd); 5: ships can be lost — a ship's strength (Entity::Ship hp, the part
// hp: its shield, armour and structure, each a share of its whole), a lost ship's wreck (Entity::Wreck)
pub const PROTOCOL_VERSION: i64 = 5;
// A client says its version in the socket's address (/ws?v=5; none — 1, the JSON clients of before). Another version is
// accepted and closed at once with this code, the reason a message — {"key":"net.version","args":{"server":5,"client":1}}:
// a client of any age reads a close frame, and the key says what to do (a browser renders it, a bot shows it).
pub const VERSION_PARAM: &str = "v";
pub const CLOSE_VERSION: u16 = 4003;
// the other close codes: the pilot taken by another connection (or its key dropped); a packet the server could not
// read; the client does not read — its frames piled up past the server's queue, or one was not taken in time
pub const CLOSE_KICKED: u16 = 4001;
pub const CLOSE_BAD_PACKET: u16 = 4002;
pub const CLOSE_SLOW: u16 = 4004;
pub const VERSION_KEY: &str = "net.version";

/// the version a socket's query asks for (none — 1)
pub fn version_asked(query: Option<&str>) -> i64 {
    query.and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("v=")).and_then(|v| v.parse().ok())).unwrap_or(1)
}
/// the close frame's reason for a client of another version
pub fn version_refusal(client: i64) -> String {
    format!("{{\"key\":\"{VERSION_KEY}\",\"args\":{{\"server\":{PROTOCOL_VERSION},\"client\":{client}}}}}")
}
/// a close frame's reason as a message: its key and args (a reason not of that form — None)
pub fn refusal_of(reason: &str) -> Option<(String, Val)> {
    let v: serde_json::Value = serde_json::from_str(reason).ok()?;
    Some((v.get("key")?.as_str()?.to_string(), Val::from(v.get("args")?.clone())))
}
/// an address with a query parameter added (one the address has already is kept)
pub fn with_param(url: &str, k: &str, v: &str) -> String {
    let has = url.split_once('?').is_some_and(|(_, q)| q.split('&').any(|kv| kv.split('=').next() == Some(k)));
    if has { url.to_string() } else { format!("{url}{}{k}={v}", if url.contains('?') { '&' } else { '?' }) }
}
// the client asks for this many calls a second at most; more is a bot without a budget
pub const CALLS_PER_SECOND: u32 = 30;

/// world time at a tick
pub fn time_of(tick: u64) -> f64 { tick as f64 * TICK }

// error codes a call may end with; the words are a message (i18n.rs), the code is for the code
pub mod err {
    pub const BAD_REQUEST: &str = "bad_request";
    pub const NO_OBJECT: &str = "no_object";
    pub const NO_METHOD: &str = "no_method";
    pub const TOO_FAST: &str = "too_fast";
    pub const INTERNAL: &str = "internal";
    // the lobby
    pub const BAD_TOKEN: &str = "bad_token";
    pub const LOGGED_IN: &str = "logged_in";
    pub const REGISTER_LIMIT: &str = "register_limit";
    pub const GOOGLE_OFF: &str = "google_off";
    pub const GOOGLE_FAILED: &str = "google_failed";
    pub const GOOGLE_UNKNOWN: &str = "google_unknown";
    pub const GOOGLE_TAKEN: &str = "google_taken";
    pub const GOOGLE_OTHER: &str = "google_other";
    pub const BAD_KEY: &str = "bad_key"; // an API key not known
    pub const KEY_DENIED: &str = "key_denied"; // not by an API key: the account's own business (new pilots, keys, Google)
    pub const KEY_LIMIT: &str = "key_limit"; // past what the player lets this key do: its rights, its money a day, its least security
    pub const NO_KEY: &str = "no_key";
    pub const KEYS_FULL: &str = "keys_full";
    pub const NO_PILOT: &str = "no_pilot"; // not a pilot of the account
    pub const PILOTS_FULL: &str = "pilots_full";
    pub const PILOT_LOCKED: &str = "pilot_locked";
    pub const BAD_NAME: &str = "bad_name";
    pub const NAME_TAKEN: &str = "name_taken";
    pub const BAD_RACE: &str = "bad_race";
    pub const RACE_LOCKED: &str = "race_locked";
    pub const RACE_CHOSEN: &str = "race_chosen";
    pub const BAD_FACE: &str = "bad_face"; // a portrait not of the pilot's race
    // the game
    pub const DOCKED: &str = "docked";
    pub const IN_SPACE: &str = "in_space";
    pub const NO_TARGET: &str = "no_target";
    pub const OUT_OF_RANGE: &str = "out_of_range";
    pub const TOO_CLOSE: &str = "too_close";
    pub const IN_WARP: &str = "in_warp";
    pub const NOT_LOCKED: &str = "not_locked";
    pub const TOO_MANY_TARGETS: &str = "too_many_targets";
    pub const BUSY: &str = "busy";
    pub const CARGO_FULL: &str = "cargo_full";
    pub const NO_ITEM: &str = "no_item";
    // ships and fitting
    pub const NO_SHIP: &str = "no_ship";
    pub const CANT_FIT: &str = "cant_fit";
    pub const NOT_YET: &str = "not_yet";
    pub const PASSIVE: &str = "passive";
    pub const NO_CHEATS: &str = "no_cheats";
    pub const NO_BOOK: &str = "no_book"; // a skill not open: its book not read
    // the pilot's skills
    pub const NO_SKILL: &str = "no_skill";
    pub const BAD_SKILL: &str = "bad_skill";
    pub const BAD_ATTRS: &str = "bad_attrs";
    pub const RESPEC_WAIT: &str = "respec_wait";
    // the clans: their agents' missions and their shops
    pub const NO_CLAN: &str = "no_clan";
    pub const NOT_HERE: &str = "not_here"; // the clan's agents and shop are at its station
    pub const MISSION: &str = "mission"; // a mission may not be taken (the level, the rating, one already)
    pub const NO_MISSION: &str = "no_mission";
    pub const NOT_DONE: &str = "not_done"; // not all of the ore yet
    pub const NOT_SOLD: &str = "not_sold";
    pub const INSURE: &str = "insure"; // a ship not to be insured: a rookie one, one nobody sells, one insured already
    pub const NO_JETONS: &str = "no_jetons";
    pub const NO_TRAINING: &str = "no_training"; // every training place of the account is taken: a token opens one more
}

/// A class of network objects as the client learns it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassSchema {
    pub name: String,
    pub rpc: Vec<String>,
    pub events: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pkt {
    Hello { schema: Vec<ClassSchema>, info: Val },
    Add { id: u32, class: u32, state: Val },
    Remove { id: u32 },
    Event { id: u32, event: u32, data: Val },
    Call { call: u32, id: u32, method: u32, args: Val },
    Result { call: u32, ok: bool, value: Val },
    Tick { tick: u64, #[serde(with = "tick_view")] view: View },
    Ping { n: f64 },
    Pong { n: f64 },
}

impl Pkt {
    pub fn encode(&self) -> Vec<u8> { postcard::to_allocvec(self).expect("a packet encodes") }
    pub fn decode(b: &[u8]) -> Result<Pkt, postcard::Error> { postcard::from_bytes(b) }
}

// ---------------- the view ----------------
/// A ship's course from substep `at` of a tick on (0 — the tick's start, SUBSTEPS — its end): what turned — the order,
/// the top speed, τ; what did not is None (the client keeps what it had).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub id: Id,
    pub at: u8,
    pub nav: Option<Nav>,
    pub vmax: Option<f64>,
    pub tau: Option<f64>,
}

/// A ship as a pilot learns it (and anew: key).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub id: Id,
    pub pos: V3,
    pub vel: V3,
    pub vmax: f64,
    pub tau: f64,
    pub nav: Nav,
}

/// A module at work as everyone who sees its ship sees it: its type, what it works on (a drill's asteroid; none — a
/// module on the ship itself), its cycle — begun at `start` (world time), `cycle` s long. A cycle run on comes anew.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fx {
    #[serde(rename = "type")]
    pub ty: String,
    pub target: Option<Id>,
    pub start: f64,
    pub cycle: f64,
}
/// A ship's modules at work now (all of them: none — nothing works).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShipFx {
    pub id: Id,
    pub fx: Vec<Fx>,
}

/// A ship's strength as everyone who sees it sees it: its shield, armour and structure, each the share of its whole
/// (1 — whole, 0 — gone; the structure gone — the ship is lost).
pub type Hp = [f32; 3];
/// a ship whole
pub const HP_FULL: Hp = [1.0, 1.0, 1.0];

/// What comes into view: a ship, an asteroid, a wreck. A ship's look — the seed its model is built by (the hash of the
/// ship's own id: the same ship looks the same every time it is out in space); fx — its modules at work; hp — its
/// strength. A wreck — what is left of a lost ship: its pilot's name and its hull (what it was), where, how big.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Entity {
    Ship { name: String, hull: String, radius: f64, mass: f64, look: u32, motion: Motion, fx: Vec<Fx>, hp: Hp },
    Rock { id: Id, #[serde(rename = "type")] ty: String, name: String, pos: V3, radius: f64, qty: i64, seed: u32, belt: Id },
    Wreck { id: Id, name: String, hull: String, pos: V3, radius: f64 },
}
impl Entity {
    pub fn id(&self) -> Id {
        match self {
            Entity::Ship { motion, .. } => motion.id,
            Entity::Rock { id, .. } | Entity::Wreck { id, .. } => *id,
        }
    }
}

/// A ship's strength now (told when it changes; a ship added comes with its own).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShipHp {
    pub id: Id,
    pub hp: Hp,
}

/// An asteroid's ore now, and its radius: a rock shrinks as it is mined.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Upd {
    pub id: Id,
    pub qty: i64,
    pub radius: f64,
}

/// What changed in what a pilot knows, a tick (mirror.rs applies it in this order).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub reset: bool,
    pub gone: Vec<Id>,
    pub mv: Vec<Turn>,
    pub remove: Vec<Id>,
    pub add: Vec<Entity>,
    pub key: Vec<Motion>,
    pub upd: Vec<Upd>,
    pub sum: Option<u32>,
    pub fx: Vec<ShipFx>,
    pub hp: Vec<ShipHp>,
}

impl View {
    pub fn is_empty(&self) -> bool {
        !self.reset && self.gone.is_empty() && self.mv.is_empty() && self.remove.is_empty() && self.add.is_empty() && self.key.is_empty() && self.upd.is_empty() && self.sum.is_none()
            && self.fx.is_empty() && self.hp.is_empty()
    }
    /// nothing but the flight's sum: all goes on as the pilot knows it
    pub fn is_quiet(&self) -> bool { self.is_empty() || self.sum.is_some() && View { sum: None, ..self.clone() }.is_empty() }
}

// On the wire a view is the list of its parts that are there: a quiet tick is one byte.
#[derive(Serialize, Deserialize)]
enum Part {
    Reset,
    Gone(Vec<Id>),
    Mv(Vec<Turn>),
    Remove(Vec<Id>),
    Add(Vec<Entity>),
    Key(Vec<Motion>),
    Upd(Vec<Upd>),
    Sum(u32),
    Fx(Vec<ShipFx>),
    Hp(Vec<ShipHp>),
}
#[derive(Serialize)]
enum PartRef<'a> {
    Reset,
    Gone(&'a [Id]),
    Mv(&'a [Turn]),
    Remove(&'a [Id]),
    Add(&'a [Entity]),
    Key(&'a [Motion]),
    Upd(&'a [Upd]),
    Sum(u32),
    Fx(&'a [ShipFx]),
    Hp(&'a [ShipHp]),
}

/// the view on the wire (postcard): its parts
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireView(pub View);

struct PartsVisitor;
impl<'de> Visitor<'de> for PartsVisitor {
    type Value = WireView;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a view's parts") }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<WireView, A::Error> {
        let mut v = View::default();
        while let Some(p) = a.next_element::<Part>()? {
            match p {
                Part::Reset => v.reset = true,
                Part::Gone(x) => v.gone = x,
                Part::Mv(x) => v.mv = x,
                Part::Remove(x) => v.remove = x,
                Part::Add(x) => v.add = x,
                Part::Key(x) => v.key = x,
                Part::Upd(x) => v.upd = x,
                Part::Sum(x) => v.sum = Some(x),
                Part::Fx(x) => v.fx = x,
                Part::Hp(x) => v.hp = x,
            }
        }
        Ok(WireView(v))
    }
}
impl<'de> Deserialize<'de> for WireView {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<WireView, D::Error> { d.deserialize_seq(PartsVisitor) }
}

// (the Tick packet carries the view in its wire form)
mod tick_view {
    use super::*;
    pub fn serialize<S: Serializer>(v: &View, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() { return v.serialize(s); }
        // (a clone-free borrow: the parts refer into the view)
        WireViewRef(v).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<View, D::Error> {
        if d.is_human_readable() { return View::deserialize(d); }
        Ok(WireView::deserialize(d)?.0)
    }
    pub struct WireViewRef<'a>(pub &'a View);
    impl Serialize for WireViewRef<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            // the same as WireView's, without owning the view
            let v = self.0;
            let mut n = 0;
            n += v.reset as usize + !v.gone.is_empty() as usize + !v.mv.is_empty() as usize + !v.remove.is_empty() as usize;
            n += !v.add.is_empty() as usize + !v.key.is_empty() as usize + !v.upd.is_empty() as usize + v.sum.is_some() as usize;
            n += !v.fx.is_empty() as usize + !v.hp.is_empty() as usize;
            let mut seq = s.serialize_seq(Some(n))?;
            if v.reset { seq.serialize_element(&PartRef::Reset)?; }
            if !v.gone.is_empty() { seq.serialize_element(&PartRef::Gone(&v.gone))?; }
            if !v.mv.is_empty() { seq.serialize_element(&PartRef::Mv(&v.mv))?; }
            if !v.remove.is_empty() { seq.serialize_element(&PartRef::Remove(&v.remove))?; }
            if !v.add.is_empty() { seq.serialize_element(&PartRef::Add(&v.add))?; }
            if !v.key.is_empty() { seq.serialize_element(&PartRef::Key(&v.key))?; }
            if !v.upd.is_empty() { seq.serialize_element(&PartRef::Upd(&v.upd))?; }
            if let Some(x) = v.sum { seq.serialize_element(&PartRef::Sum(x))?; }
            if !v.fx.is_empty() { seq.serialize_element(&PartRef::Fx(&v.fx))?; }
            if !v.hp.is_empty() { seq.serialize_element(&PartRef::Hp(&v.hp))?; }
            seq.end()
        }
    }
}

/// A Tick packet's bytes for a view, without building the packet (the server sends the same view to every connection
/// of a pilot).
pub fn tick_bytes(tick: u64, view: &View) -> Vec<u8> {
    #[derive(Serialize)]
    enum P<'a> {
        Hello,
        Add,
        Remove,
        Event,
        Call,
        Result,
        Tick { tick: u64, #[serde(with = "tick_view")] view: &'a View },
    }
    let _ = (P::Hello, P::Add, P::Remove, P::Event, P::Call, P::Result);
    postcard::to_allocvec(&P::Tick { tick, view }).expect("a tick encodes")
}

impl Pkt {
    pub fn tick(tick: u64, view: View) -> Pkt { Pkt::Tick { tick, view } }
}
/// a view's bytes on the wire alone (what a tick costs a pilot)
pub fn view_bytes(view: &View) -> Vec<u8> { postcard::to_allocvec(&tick_view::WireViewRef(view)).expect("a view encodes") }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Mode;

    #[test]
    fn a_quiet_tick_is_a_few_bytes() {
        let b = tick_bytes(12345, &View::default());
        assert_eq!(b, vec![6, 0xb9, 0x60, 0]);
        let v = View { mv: vec![Turn { id: 1001, at: 0, nav: Some(Nav::ranged(Mode::Orbit, 7, 5000.0)), vmax: None, tau: None }], sum: Some(77), ..Default::default() };
        let b = tick_bytes(5, &v);
        match Pkt::decode(&b).unwrap() {
            Pkt::Tick { tick, view } => { assert_eq!(tick, 5); assert_eq!(view, v); }
            p => panic!("{p:?}"),
        }
        assert_eq!(Pkt::decode(&Pkt::tick(5, v.clone()).encode()).unwrap(), Pkt::Tick { tick: 5, view: v });
        // a ship's modules at work: the part fx goes and comes (and a ship told with its own)
        let fx = vec![Fx { ty: "mod.drill".into(), target: Some(2001), start: 12.5, cycle: 60.0 }, Fx { ty: "mod.afterburner".into(), target: None, start: 3.0, cycle: 10.0 }];
        let motion = Motion { id: 1001, pos: [1.0, 2.0, 3.0], vel: [0.0; 3], vmax: 200.0, tau: 2.0, nav: Nav::default() };
        let v = View { add: vec![Entity::Ship { name: "a".into(), hull: "h".into(), radius: 40.0, mass: 1.3e6, look: 1, motion, fx: fx.clone(), hp: HP_FULL }], fx: vec![ShipFx { id: 1002, fx: vec![] }, ShipFx { id: 1003, fx }], ..Default::default() };
        match Pkt::decode(&tick_bytes(6, &v)).unwrap() {
            Pkt::Tick { view, .. } => assert_eq!(view, v),
            p => panic!("{p:?}"),
        }
        // a ship's strength: the part hp goes and comes; a wreck comes into view
        let v = View { add: vec![Entity::Wreck { id: 3001, name: "Сокол-101".into(), hull: "hull.earth".into(), pos: [5.0, 6.0, 7.0], radius: 40.0 }], hp: vec![ShipHp { id: 1002, hp: [0.25, 1.0, 1.0] }], ..Default::default() };
        assert!(!v.is_empty());
        match Pkt::decode(&tick_bytes(7, &v)).unwrap() {
            Pkt::Tick { view, .. } => assert_eq!(view, v),
            p => panic!("{p:?}"),
        }
        assert_eq!(view_bytes(&View { hp: vec![ShipHp { id: 1002, hp: [0.5, 1.0, 1.0] }], ..Default::default() }).len(), 1 + 1 + 1 + 2 + 12, "a hit: a dozen bytes and its ship's id");
    }

    #[test]
    fn the_description_is_of_this_version() {
        // PROTOCOL.md is what a client in another language is written by: with an older version in its examples that
        // client is closed with 4003, without a part's row it cannot read the view
        let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../PROTOCOL.md")).expect("PROTOCOL.md");
        let v = PROTOCOL_VERSION;
        for s in [format!("Версия протокола — **{v}**"), format!("Нынешняя версия — **{v}**"), format!("\"server\":{v},"), format!("\"version\":{v},")] {
            assert!(doc.contains(&s), "PROTOCOL.md has no «{s}»");
        }
        for (at, _) in doc.match_indices("v=") {
            let n: String = doc[at + 2..].chars().take_while(char::is_ascii_digit).collect();
            assert!(n.is_empty() || n == v.to_string(), "PROTOCOL.md: v={n}, the version is {v}");
        }
        for (i, part) in ["reset", "gone", "mv", "remove", "add", "key", "upd", "sum", "fx", "hp"].iter().enumerate() {
            assert!(doc.contains(&format!("| {i} | `{part}` |")), "PROTOCOL.md: no part {i} «{part}»");
        }
    }

    #[test]
    fn the_version_is_asked_and_refused_as_a_message() {
        assert_eq!(version_asked(Some("lang=en&v=2")), 2);
        assert_eq!(version_asked(Some("lang=en")), 1);
        assert_eq!(version_asked(None), 1);
        let r = version_refusal(1);
        assert!(r.len() <= 123, "a close frame's reason fits: {r}");
        let (key, args) = refusal_of(&r).unwrap();
        assert_eq!(key, VERSION_KEY);
        assert_eq!(args, crate::val!({ "server": PROTOCOL_VERSION, "client": 1 }));
        assert_eq!(refusal_of("bye"), None);
        assert_eq!(with_param("ws://h/ws", "v", "2"), "ws://h/ws?v=2");
        assert_eq!(with_param("ws://h/ws?lang=en", "v", "2"), "ws://h/ws?lang=en&v=2");
        assert_eq!(with_param("ws://h/ws?v=1", "v", "2"), "ws://h/ws?v=1");
    }

    #[test]
    fn a_call_with_arguments_nested_without_end_does_not_decode() {
        // Call {call 1, id 1, method 0, args: [[[…]]]} — half a million lists, a megabyte: the reader's stack is not the limit
        let mut b = vec![4, 1, 1, 0];
        for _ in 0..500_000 { b.extend_from_slice(&[5, 1]); }
        b.push(0);
        assert!(b.len() <= 1 << 20);
        assert!(Pkt::decode(&b).is_err());
        let ok = (0..crate::val::MAX_DEPTH).fold(Val::Null, |v, _| Val::List(vec![v]));
        let p = Pkt::Call { call: 1, id: 1, method: 0, args: ok };
        assert_eq!(Pkt::decode(&p.encode()).unwrap(), p, "as deep as allowed");
    }

    #[test]
    fn packets_go_and_come() {
        let p = Pkt::Call { call: 3, id: 9, method: 2, args: crate::val!({ "target": 12, "range": 2500.5 }) };
        assert_eq!(Pkt::decode(&p.encode()).unwrap(), p);
        let p = Pkt::Ping { n: 1765400000123.0 };
        assert_eq!(Pkt::decode(&p.encode()).unwrap(), p);
    }
}
