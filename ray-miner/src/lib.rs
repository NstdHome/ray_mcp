// The miner: an example bot for «Луч» on ray-client alone. Undock, warp to a belt, take the nearest asteroid nobody
// drills (another ship's drill on it, or a miner of the same fleet that took it — Claims), keep at 0.7 of the drill's range
// from it (not up close: the bodies collide), lock it, switch every drill on; the cargo nearly full — home to the station,
// the ore into its hangar; and again. Every rock in sight taken — another belt. Every step is logged in Russian. Its own
// connection; a connection lost — connects anew with a growing pause (1 → 30 s); the pilot waits for it in the game 2
// minutes.
//
// The agents' missions (missions, on by default): docked at a station where agents sit with none, it takes one from the
// highest agent its rating opens (HELLO info.clans; several clans' agents may sit at one station — the one whose money its
// growth wants first); then mines only the mission's ore — the agent's belt first, else any belt with that ore, and only
// the belts that let its ship dig (the starting field lets only miners) — and flies to the agent's station as soon as the
// hold and the station's hangar have the units asked (or the hold is full), unloads, hands the mission in (missionDone: the
// clan pays, the rating grows) and takes the next. A newcomer's mission has a mine of its own, nobody else may dig there:
// it warps there by the mission's mark, and to the belts once the mine is dug out. The levels made for barges it takes in a
// barge only; in a barge it goes where such an agent sits, if none here has work for it.
//
// The systems: the agents of the higher levels, their belts and the clans' shops are in other systems — it flies there
// through the gates (travel: Ship.jump at each, the ship flies to it by itself), the fewest jumps, never into a system the
// key may not enter. By itself it looks for work where the station's guards come (GUARDED); into a less safe system it goes
// only for a mission taken there, or a belt asked: then it unloads at the station nearest to that belt, not at home. A raid —
// it leaves for the nearest station of the system it is in.
//
// Pirates: a raid on its ship — the game's notice «Пираты варпают к вам», «Засада пиратов»… (or ships in sight hitting
// it) — cuts whatever step the miner is at: it flies at once to the station it unloads at (the pirates leave a ship that
// warped off), waits there hide (a minute) and goes on. Held by a scrambler it cannot warp: it waits till the scrambler
// is off and goes; a ship lost — its pilot wakes at home, docked, and the miner goes on from there.
//
// The rocks run out: a belt with none (or none of the mission's ore, or every one taken by the fleet) is left for another;
// every belt it may mine found so — the one asked (belt), for a mission the ones with its ore, else all — it flies to the
// station it unloads at and waits there rest (10 minutes: a mined-out rock grows back whole after the content's regrow)
// before it looks at the belts anew.
//
// Its work (work): mining, or fighting — the agents' combat missions (fight.rs: «Зачистка» at the mission's place by its
// mark, the outpost's gates, the depot; «Охрана» of the clan's miners in the belt; away to be repaired when its strength
// runs low). Switched on the way (Switch: from another task — a fleet's modes); a fighter goes on mining till it flies
// a fighter's ship and its mining mission is handed in. Growth (grow, on by default; grow.rs): docked, the bot buys the
// books and reads them, puts the skills in the queue, buys the ship and the modules of its work and boards it — the
// money of the clan that sells the next thing is what it works for (that clan's agents give its missions).
//
//   let mut m = Miner::new(MinerOptions { url, key, pilot: Some("Стриж-137".into()), ..Default::default() });
//   let stop = m.stopper();                      // from another task: stop.stop() — the miner ends at once, «остановлен»
//   let work = m.switch();                       // work.set(Work::Fight) — to the combat missions once it may
//   let (code, summary) = m.run().await;
use ray_client::protocol::err;
use ray_client::{code, run_url, secs, system_of, val, CallError, Client, Clock, Look, Mission, Options, State, Thing};

pub mod crew;
pub mod grow;
mod fight;
use ray_proto::Val;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

#[derive(Clone, Debug)]
pub struct MinerOptions {
    pub url: String,
    pub key: String,
    /// the pilot: a name or an id (None — the first one free)
    pub pilot: Option<String>,
    /// a belt: its key or name (None — the nearest with rocks)
    pub belt: Option<String>,
    /// the cargo's share at which it flies home, 0.05…1
    pub full: f64,
    /// dig only this ore while there is no mission (ore.cinnabar); none — whatever is nearest
    pub ore: Option<String>,
    /// one trip and out
    pub once: bool,
    /// out after so long (None — no end)
    pub max: Option<Duration>,
    pub lang: Option<String>,
    /// where it keeps from the rock it drills: this share of the drill's range, 0.2…0.9 (the surfaces' distance)
    pub keep: f64,
    /// the rocks taken: one set for every miner of a fleet (a clone of it in each one's options); a miner alone — its own
    pub claims: Claims,
    /// the agents' missions: taken at a clan's station, its ore mined, handed in (false — any ore, home only)
    pub missions: bool,
    /// away from a raid: how long it stays docked before it flies again (the game's time)
    pub hide: Duration,
    /// no rocks in the belts it may mine: how long it waits docked before it looks again (the game's time)
    pub rest: Duration,
    /// the world's pace: the game's seconds a second of the wall (1 — a server; a simulation runs faster): the bot's
    /// waits and pauses are the game's time (a sandbox's world tells its own; one that waits for the bot — turns=1 in the
    /// address — goes by the bot's waits: ray-client clock.rs)
    pub pace: f64,
    /// the clock it lives by; None — as the address and the pace say
    pub clock: Option<Clock>,
    /// its work at the start: mining or fighting (switched on the way: Miner::switch)
    pub work: Work,
    /// docked, it grows the pilot toward its work's ship (books, skills, the ship, the modules)
    pub grow: bool,
    /// a miner grows toward a barge no clan sells yet too: its skills and its book, the ship once it is on sale (without
    /// it — only toward one on sale)
    pub ahead: bool,
    /// the clans' money its growth does not want goes into the account's saving for a training's token, while more of the
    /// account's pilots wait to learn than there are places
    pub tokens: bool,
    /// the combat missions it asks the agents for, in turn: «clear» (Зачистка), «guard» (Охрана)
    pub kinds: Vec<String>,
    /// the share of its strength at which a fighter goes to be repaired (a station repairs a ship docked there), 0.1…0.9
    pub retreat: f64,
}
impl Default for MinerOptions {
    fn default() -> MinerOptions {
        MinerOptions { url: "ws://127.0.0.1:8771/ws".into(), key: String::new(), pilot: None, belt: None, ore: None, full: 0.95, once: false, max: None, lang: None, keep: KEEP, claims: Claims::default(), missions: true, hide: HIDE, rest: REST,
            pace: 1.0, clock: None, work: Work::Mine, grow: true, ahead: false, tokens: true, kinds: vec!["clear".into(), "guard".into()], retreat: RETREAT }
    }
}

/// the least security at which a station's guards come to a pilot attacked: below it the bot looks for no work by itself
pub const GUARDED: f64 = 0.5;

/// The bot's work: mining (the agents' mining missions, or any ore), or fighting (their combat missions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Mine,
    Fight,
}
impl Work {
    pub fn name(self) -> &'static str { match self { Work::Mine => "добыча", Work::Fight => "бой" } }
}
/// the share of its strength at which a fighter goes to be repaired (the design's RETREAT)
pub const RETREAT: f64 = 0.4;

/// Switches a running bot's work from another task: it takes the new one up as soon as it may (a mining mission in hand
/// is done first; a fighter's ship is grown first).
#[derive(Clone)]
pub struct Switch(Arc<watch::Sender<Work>>);
impl Switch {
    pub fn set(&self, w: Work) { self.0.send_replace(w); }
    pub fn get(&self) -> Work { *self.0.borrow() }
}

/// The mission the miner works for: its ore, the units still to bring (what the station's hangar holds counted off), the
/// station it is handed in at, the belt the agent named.
#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub ore: String,
    pub need: i64,
    pub station: String,
    pub belt: String,
    /// its ore waits at the mission's own place (its mark — State::my_place)
    pub place: bool,
}

/// the share of the drill's range a miner keeps from its rock
pub const KEEP: f64 = 0.7;
/// away from a raid: the wait at the station before it flies again (the design's «ждёт минуту»)
pub const HIDE: Duration = Duration::from_secs(60);
/// no rocks in the belts it may mine: the wait at the station before it looks again
pub const REST: Duration = Duration::from_secs(600);
/// a mission's ore mined out everywhere: another ore is dug for the missions to come so long before the belts are looked
/// over for it anew (seen in sight on the way — at once), game seconds
pub const ASIDE: f64 = 1800.0;
/// an ore found mined out counts as such so long, unless seen again (rocks grow back in hours), game seconds
pub const OUT: f64 = 7200.0;
/// the game's notices of a raid on the pilot's ship: a usual one, an ambush (a scrambler in wait), a strong one, the lair's
pub const RAIDS: [&str; 4] = ["notice.raid", "notice.raid_ambush", "notice.raid_strong", "notice.raid_lair"];
// the game's notices of a ship lost: notice.lost, lost_by, lost_police
const LOST: &str = "notice.lost";

/// The rocks the miners of one fleet took: a rock taken is no other's choice till it is let go (the drilling over, the
/// miner home or stopped). Clones share the set.
#[derive(Clone, Debug, Default)]
pub struct Claims(Arc<Mutex<HashMap<u32, u64>>>);
impl Claims {
    /// take a rock for a miner: false — another one's
    pub fn take(&self, rock: u32, miner: u64) -> bool { *self.0.lock().unwrap().entry(rock).or_insert(miner) == miner }
    pub fn release(&self, rock: u32, miner: u64) {
        let mut m = self.0.lock().unwrap();
        if m.get(&rock) == Some(&miner) { m.remove(&rock); }
    }
    /// the rocks the other miners took
    pub fn others(&self, miner: u64) -> HashSet<u32> { self.0.lock().unwrap().iter().filter(|(_, &m)| m != miner).map(|(&r, _)| r).collect() }
}
// a rock taken while the miner is at it: let go however mine_rock ends (done, an error, the miner stopped)
struct Taken {
    claims: Claims,
    rock: u32,
    miner: u64,
}
impl Drop for Taken {
    fn drop(&mut self) { self.claims.release(self.rock, self.miner); }
}
static MINERS: AtomicU64 = AtomicU64::new(1);

/// What the miner did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub pilot: String,
    pub undocked: u32,
    pub warps: u32,
    pub locked: u32,
    pub mined: i64,
    pub docked: u32,
    pub unloaded: i64,
    pub trips: u32,
    pub reconnects: u32,
    /// the server's checks of the flight that matched, and the ticks it went another way (should be 0)
    pub sums: u64,
    pub lost: u64,
    /// the agents' missions taken and handed in, the clans' money they paid
    pub missions: u32,
    pub handed: u32,
    pub paid: i64,
    /// the raids on its ship, the ones it got away from, the ships it lost
    pub raids: u32,
    pub fled: u32,
    pub ships_lost: u32,
    /// the waits at a station for rocks to grow back (none in the belts it may mine)
    pub rests: u32,
    /// growth: the things bought, the books read, the skill levels put in the queue, the ships boarded
    pub bought: u32,
    pub read: u32,
    pub learnt: u32,
    pub boarded: u32,
    /// the clans' money paid into the account's saving for a training's token
    pub saved: i64,
    /// fighting: the combat missions taken and handed in, the pirates its guns hit away (seen gone while it shot them),
    /// the times it went to be repaired, the gates gone through
    pub fights: u32,
    pub fights_done: u32,
    pub kills: u32,
    pub retreats: u32,
    pub gates: u32,
    /// the jumps from a system to another
    pub jumps: u32,
    pub reason: String,
}

/// What happened to a bot's pilot, a line: its number, when, and is it worth looking at now (a ship lost, a purchase or a
/// flight refused, the goal reached).
#[derive(Clone, Debug)]
pub struct News {
    pub n: u64,
    /// the game's seconds by the bot's clock
    pub at: f64,
    pub text: String,
    pub big: bool,
}
/// A running bot as another task sees it (Miner::live): what it did so far, the latest news, and its pilot as it was last
/// docked — the clans' money (the clan's id, how much, in words), the ship, what is left to its goal, is it there.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub summary: Summary,
    pub news: VecDeque<News>,
    pub told: u64,
    pub money: Vec<(String, i64, String)>,
    pub ship: String,
    pub plan: String,
    pub done: bool,
}
/// the most news kept
const NEWS_KEPT: usize = 60;
// the game's notices that are news of a pilot (their keys' beginnings), and the ones worth looking at now
const NEWS: [&str; 15] = ["notice.lost", "notice.raid", "notice.bought", "notice.learned", "notice.queue_empty", "notice.clan_level", "notice.mission_expired", "notice.mission_failed", "notice.mission_dropped",
    "notice.train_", "notice.payout", "notice.insured", "notice.awake", "notice.skill_opened", "notice.police"];
const BIG: [&str; 3] = [LOST, "notice.queue_empty", "notice.mission_failed"];

/// errors after which trying again makes no sense
pub const FATAL: [&str; 5] = [err::BAD_KEY, err::KEY_DENIED, err::NO_PILOT, err::PILOT_LOCKED, err::BAD_REQUEST];

/// the summary's reason when it was stopped from outside
pub const STOPPED: &str = "остановлен";

/// Stops a running miner from another task: whatever it waits for, it ends now (the ship stays where it is).
#[derive(Clone)]
pub struct Stopper(Arc<watch::Sender<bool>>);
impl Stopper {
    pub fn stop(&self) { self.0.send_replace(true); }
}

enum Stop {
    Done(&'static str),
    Err(CallError),
    // a raid on the ship: its words
    Raid(String),
    // a fighter's strength ran low: its words
    Hurt(String),
}
impl From<CallError> for Stop { fn from(e: CallError) -> Stop { Stop::Err(e) } }

/// the raids and the waits for rocks in a summary's words: «; налётов 2, ушёл 1, кораблей потеряно 1; ожиданий на станции,
/// пока отрастут камни, — 3» (none — nothing)
pub fn raids_text(s: &Summary) -> String {
    let mut t = String::new();
    if s.raids > 0 || s.ships_lost > 0 { t += &format!("; налётов {}, ушёл {}, кораблей потеряно {}", s.raids, s.fled, s.ships_lost); }
    if s.rests > 0 { t += &format!("; ожиданий на станции, пока отрастут камни, — {}", s.rests); }
    if s.jumps > 0 { t += &format!("; прыжков между системами {}", s.jumps); }
    t
}
/// the growth and the fights in a summary's words (none — nothing)
pub fn work_text(s: &Summary) -> String {
    let mut t = String::new();
    if s.bought + s.read + s.learnt + s.boarded > 0 { t += &format!("; прокачка: куплено {}, книг прочитано {}, уровней в очередь {}, пересел {}", s.bought, s.read, s.learnt, s.boarded); }
    if s.saved > 0 { t += &format!("; на жетон обучения внесено {}", s.saved); }
    if s.fights > 0 { t += &format!("; боевых заданий взято {}, сдано {}, пиратов сбито {}, уходов чиниться {}, ворот пройдено {}", s.fights, s.fights_done, s.kills, s.retreats, s.gates); }
    t
}

// seconds in words: whole, else one decimal with a comma («60», «0,5»)
fn secs_text(d: Duration) -> String {
    let s = (d.as_secs_f64() * 10.0).round() / 10.0;
    if s.fract() == 0.0 { format!("{s:.0}") } else { format!("{s:.1}").replace('.', ",") }
}

// a clan's rating in words: two decimals, a comma («0,26»)
fn rating_text(r: f64) -> String { format!("{r:.2}").replace('.', ",") }

fn now_s() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("{:02}:{:02}:{:02}", t / 3600 % 24, t / 60 % 60, t % 60)
}

pub struct Miner {
    pub o: MinerOptions,
    pub summary: Summary,
    pub log: Box<dyn Fn(&str) + Send + Sync>,
    pub clock: Clock,
    // by its clock, as the times below
    deadline: Option<f64>,
    // the belts found with nothing for it: (belt, ore) — a mission's ore; "" — no rock at all it may mine
    empty_belts: HashSet<(String, String)>,
    home: Option<String>,
    // the game's notices logged so far, and the raids' ones answered (the connection's numbers: a new one counts anew)
    seen: u64,
    raid_seen: u64,
    stop: Arc<watch::Sender<bool>>,
    // this miner among the ones that share Claims
    n: u64,
    // the hangar of the station last docked at: its key, the ore units by type (a mission's count while in space)
    stock: (String, HashMap<String, i64>),
    // what each agent asked last: (clan, level) — the ore and the units (the next mission of its level is alike)
    asks: HashMap<(String, i64), (String, i64)>,
    // the ores found mined out in every belt it may mine, and when
    out: HashMap<String, f64>,
    // the mission's ore is out: the one dug meanwhile, since when
    aside: Option<(String, f64)>,
    // the pilot's other ships, as last seen: the hull — the station it is parked at
    berths: HashMap<String, String>,
    // the stations with no agents, said once
    no_agents: HashSet<String>,
    // flown home for want of rocks: docked, it waits rest before it undocks
    resting: bool,
    work: Arc<watch::Sender<Work>>,
    // the combat kinds asked so far (the next in turn)
    turn: usize,
    // the growth's refusals said once (a thing the server would not sell, fit…)
    refused: HashMap<String, f64>,
    live: Arc<Mutex<Live>>,
}

// The way out of a fight: the dock at a station of this system (the one it works for, else the nearest), or — no station
// here — the jump to the safest neighbour. By its call and its words.
pub(crate) struct WayOut {
    call: &'static str,
    id: u32,
    pub(crate) text: String,
}
impl WayOut {
    pub(crate) fn of(s: &State, want: &str) -> Result<WayOut, CallError> {
        let st = s.celestial(want).filter(|c| c.kind == "station")
            .or_else(|| s.celestials().into_iter().filter(|c| c.kind == "station").min_by(|a, b| s.distance_to_point(a.pos).total_cmp(&s.distance_to_point(b.pos))));
        if let Some(st) = st { return Ok(WayOut { call: "dock", id: st.id, text: format!("на «{}»", st.name) }); }
        let sec = |g: &str| s.content("gate").iter().find(|x| x.get("id").and_then(Val::as_str) == Some(g)).and_then(|x| x.get("to")).and_then(Val::as_str).and_then(|t| s.security_of(system_of(t))).unwrap_or(0.0);
        let g = s.celestials().into_iter().filter(|c| c.kind == "gate").max_by(|a, b| sec(&a.key).total_cmp(&sec(&b.key)));
        g.map(|g| WayOut { call: "jump", id: g.id, text: format!("через «{}»", g.name) }).ok_or_else(|| CallError::own(err::NO_TARGET, "", "В системе нет ни станции, ни ворот"))
    }
    pub(crate) async fn go(&self, c: &Client) -> Result<(), CallError> {
        let to = if self.call == "dock" { val!({ "station": self.id }) } else { val!({ "gate": self.id }) };
        c.call("Ship", self.call, to).await.map(|_| ())
    }
}

// the mission's own place among the belts found empty: by its mark
fn place_key(p: &ray_client::Place) -> String { format!("место {}", p.id) }

impl Miner {
    pub fn new(o: MinerOptions) -> Miner {
        let clock = o.clock.clone().unwrap_or_else(|| Clock::of(&o.url, o.pace));
        let deadline = o.max.map(|d| clock.now() + d.as_secs_f64() * clock.pace());
        // (a sandbox's run: a bot back after a break comes to the same world)
        let o = MinerOptions { url: run_url(&o.url), full: o.full.clamp(0.05, 1.0), keep: o.keep.clamp(0.2, 0.9), retreat: o.retreat.clamp(0.1, 0.9), ..o };
        let n = MINERS.fetch_add(1, Ordering::Relaxed);
        let work = Arc::new(watch::channel(o.work).0);
        Miner {
            o, summary: Summary::default(), log: Box::new(|m| println!("{} {m}", now_s())), clock, deadline, empty_belts: HashSet::new(), home: None, seen: 0, raid_seen: 0,
            stop: Arc::new(watch::channel(false).0), n, stock: Default::default(), asks: HashMap::new(), out: HashMap::new(), aside: None, berths: HashMap::new(), no_agents: HashSet::new(), resting: false,
            work, turn: 0, refused: HashMap::new(), live: Arc::default(),
        }
    }
    /// a handle to switch its work from outside (a fleet's modes)
    pub fn switch(&self) -> Switch { Switch(self.work.clone()) }
    fn work(&self) -> Work { *self.work.borrow() }
    /// a handle to stop it from outside, taken before run()
    pub fn stopper(&self) -> Stopper { Stopper(self.stop.clone()) }
    /// the bot as another task sees it while it runs
    pub fn live(&self) -> Arc<Mutex<Live>> { self.live.clone() }
    /// it goes on from another run of the same pilot: its counts and its news are added to
    pub fn go_on(mut self, live: Arc<Mutex<Live>>) -> Miner {
        self.summary = Summary { reason: String::new(), ..live.lock().unwrap().summary.clone() };
        self.live = live;
        self
    }
    pub(crate) fn news(&self, text: impl Into<String>, big: bool) {
        let mut l = self.live.lock().unwrap();
        l.told += 1;
        let n = l.told;
        l.news.push_back(News { n, at: self.clock.now(), text: text.into(), big });
        while l.news.len() > NEWS_KEPT { l.news.pop_front(); }
        // (its commander looks at it now: the world that waits for them goes no further)
        if big { self.clock.halt(); }
    }
    // docked: the pilot as it is now for the ones that look (live); its goal reached — news once
    pub(crate) fn look(&self, c: &Client) {
        let (money, ship, plan, done) = {
            let s = c.state();
            let money = s.clans().iter().map(|k| (k.id.clone(), s.money(&k.id), k.money_text(s.money(&k.id)))).filter(|m| m.1 > 0).collect();
            let t = self.target(&s);
            (money, s.type_name(&s.hull()), t.as_ref().map(|t| grow::plan(&s, t)).unwrap_or_default(), t.is_some_and(|t| grow::is_pilot(&s, &t)))
        };
        let new = { let mut l = self.live.lock().unwrap(); let new = done && !l.done; l.summary = self.summary.clone(); (l.money, l.ship, l.done) = (money, ship.clone(), done); l.plan = plan; new };
        if new { self.news(format!("Цель достигнута: пилот летает на «{ship}»"), true); }
    }
    /// this miner among the ones that share Claims
    pub fn id(&self) -> u64 { self.n }
    fn stopped(&self) -> bool { *self.stop.borrow() }
    // a pause that a stop cuts short: false — stopped
    async fn pause(&self, c: &Client, d: Duration) -> bool {
        let mut stop = self.stop.subscribe();
        tokio::select! {
            _ = c.sleep(d) => !self.stopped(),
            _ = stop.wait_for(|s| *s) => false,
        }
    }
    // the same with no connection: the wall's time
    async fn rest(&self, d: Duration) {
        let mut stop = self.stop.subscribe();
        tokio::select! {
            _ = tokio::time::sleep(d) => {}
            _ = stop.wait_for(|s| *s) => {}
        }
    }
    fn say(&self, m: impl AsRef<str>) {
        self.live.lock().unwrap().summary = self.summary.clone();
        (self.log)(m.as_ref());
    }
    /// so many seconds of the game: the wall's time at the world's pace
    pub(crate) fn game(&self, s: f64) -> Duration { self.clock.wait_for(s) }
    // so many seconds of the game since a moment of its clock
    pub(crate) fn since(&self, t: f64) -> f64 { self.clock.now() - t }
    fn left(&self) -> Duration { self.deadline.map(|d| self.clock.wait_for((d - self.clock.now()).max(0.0))).unwrap_or(Duration::MAX) }

    // wait for what the game tells (Look::News), no longer than the miner has left; a raid on the ship cuts it
    // short (Stop::Raid)
    async fn wait(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<(), Stop> { self.wait_for(c, cond, t, Look::News).await }
    async fn wait_for(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration, look: Look) -> Result<(), Stop> {
        let seen = self.raid_seen;
        self.wait_out(c, move |s: &State| cond(s) || Miner::raid_in(s, seen).is_some(), t, look).await?;
        match Miner::raid_in(&c.state(), seen) {
            Some(why) => Err(Stop::Raid(why)),
            None => Ok(()),
        }
    }
    // wait for a condition whatever happens around (away from a raid)
    async fn wait_as(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<(), Stop> { self.wait_out(c, cond, t, Look::News).await }
    pub(crate) async fn wait_out(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration, look: Look) -> Result<(), Stop> {
        if self.stopped() { return Err(Stop::Done(STOPPED)); }
        let left = self.left();
        if left.is_zero() { return Err(Stop::Done("время вышло")); }
        let mut stop = self.stop.subscribe();
        tokio::select! {
            r = c.until_for(cond, t.min(left), look) => match r {
                Ok(()) => Ok(()),
                Err(e) if e.is(code::TIMEOUT) && self.left().is_zero() => Err(Stop::Done("время вышло")),
                Err(e) => Err(e.into()),
            },
            _ = stop.wait_for(|s| *s) => Err(Stop::Done(STOPPED)),
        }
    }
    // the same, out of time — false (not an error)
    async fn wait_up_to(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<bool, Stop> { Miner::in_time(self.wait_as(c, cond, t).await) }
    fn in_time(r: Result<(), Stop>) -> Result<bool, Stop> {
        match r {
            Ok(()) => Ok(true),
            Err(Stop::Err(e)) if e.is(code::TIMEOUT) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// A raid on the own ship: the game's notice of one not answered yet (its number after seen), else ships in sight
    /// hitting it (a raid that came before this connection; a pilot). Its words for the log; none — calm.
    pub fn raid_in(s: &State, seen: u64) -> Option<String> {
        if let Some(n) = s.notices.iter().rev().find(|n| n.seq > seen && RAIDS.contains(&n.key.as_str())) { return Some(n.text.clone()); }
        let a = s.attackers();
        (!a.is_empty()).then(|| format!("по кораблю бьют: {}", a.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ")))
    }
    // the game's notices since the last look: into the log; a ship lost counted
    fn hear(&mut self, c: &Client) {
        let (new, seq): (Vec<(String, String)>, u64) = {
            let s = c.state();
            (s.notices.iter().filter(|n| n.seq > self.seen).map(|n| (n.key.clone(), n.text.clone())).collect(), s.notice_seq)
        };
        for (key, text) in new {
            if key.starts_with(LOST) { self.summary.ships_lost += 1; }
            self.say(format!("Игра: {text}"));
            if NEWS.iter().any(|k| key.starts_with(k)) { self.news(text, BIG.iter().any(|k| key.starts_with(k))); }
        }
        self.seen = seq;
    }

    fn ore_units(s: &State) -> i64 { State::items(s.cargo()).iter().filter(|(_, ty, _)| s.type_of(ty).and_then(|t| t.get("cat")).and_then(Val::as_str) == Some("ore")).map(|i| i.2).sum() }
    fn warp_min(s: &State) -> f64 { s.setting("rules").and_then(|r| r.get("warpMin")).and_then(Val::as_f64).unwrap_or(150_000.0) }

    /// The belt to warp to: the one asked (options), else — for a mission — the agent's belt, else the nearest one not
    /// found empty; for a mission only the belts with its ore (the content's belts say which).
    pub fn choose_belt(&mut self, s: &State, goal: Option<&Goal>) -> Result<Thing, CallError> {
        let mut belts: Vec<Thing> = s.things().into_iter().filter(|t| t.kind == "belt").collect();
        if belts.is_empty() { return Err(CallError::own(err::NO_TARGET, "", "В системе нет поясов астероидов")); }
        if self.o.belt.is_none() {
            belts.retain(|b| s.belt_allowed(&b.key));
            if belts.is_empty() { return Err(CallError::own(err::KEY_LIMIT, "", "Ни в один пояс системы ключу лететь нельзя: их безопасность ниже предела ключа")); }
            belts.retain(|b| s.belt_digs(&b.key));
            if belts.is_empty() { return Err(CallError::own(err::NO_TARGET, "", "Ни в одном поясе, куда можно лететь, этому кораблю копать нельзя")); }
        }
        if let Some(b) = &self.o.belt {
            let q = b.to_lowercase();
            return belts.iter().find(|x| &x.key == b || x.name.to_lowercase() == q).cloned().ok_or_else(|| CallError::own(err::NO_TARGET, "", format!("Нет пояса «{b}»")));
        }
        if let Some(g) = goal.filter(|_| !s.content("belt").is_empty()) {
            let with = s.belts_with(&g.ore);
            belts.retain(|b| with.contains(&b.key));
            if belts.is_empty() { return Err(CallError::own(err::NO_TARGET, "", format!("Руды «{}» нет ни в одном поясе системы", s.type_name(&g.ore)))); }
            if let Some(b) = belts.iter().find(|b| b.key == g.belt && !self.emptied(&b.key, Some(&g.ore))) { return Ok(b.clone()); }
        }
        let ore = goal.map(|g| g.ore.as_str());
        let mut fresh: Vec<Thing> = belts.iter().filter(|b| !self.emptied(&b.key, ore)).cloned().collect();
        // every one found empty: look anew (the marks of this ore and the ones of no rock at all)
        if fresh.is_empty() { self.empty_belts.retain(|(_, o)| !o.is_empty() && Some(o.as_str()) != ore); fresh = belts; }
        fresh.sort_by(|a, b| s.distance_to(a).total_cmp(&s.distance_to(b)));
        Ok(fresh.remove(0))
    }

    // where it unloads with no mission: home; a belt asked in another system than home — the station nearest to that belt
    fn base(&self, s: &State, home: &str) -> String {
        let id = |x: &Val| x.get("id").and_then(Val::as_str).unwrap_or("").to_string();
        let belt = self.o.belt.as_ref().and_then(|b| {
            let q = b.to_lowercase();
            s.content("belt").iter().find(|x| id(x) == *b || x.get("name").and_then(Val::as_str).is_some_and(|n| n.to_lowercase() == q)).map(id)
        });
        belt.filter(|b| system_of(b) != system_of(home)).and_then(|b| s.station_near(system_of(&b))).unwrap_or_else(|| home.to_string())
    }
    // a belt it may fly to and dig in, whatever the system: a way there for its key
    fn reachable(s: &State, belt: &str) -> bool { s.belt_open(belt) && (s.is_here(belt) || s.route(system_of(belt)).is_some()) }
    // a belt of this system for it: with the goal's ore, not found empty; asked by the options — that one, whatever is in it
    fn here_left(&self, s: &State, goal: Option<&Goal>) -> bool {
        let mut belts = s.things().into_iter().filter(|t| t.kind == "belt");
        if let Some(b) = &self.o.belt { let q = b.to_lowercase(); return belts.any(|x| &x.key == b || x.name.to_lowercase() == q); }
        let with = goal.filter(|_| !s.content("belt").is_empty()).map(|g| s.belts_with(&g.ore));
        belts.any(|b| s.belt_open(&b.key) && with.as_ref().is_none_or(|w| w.contains(&b.key)) && !self.emptied(&b.key, goal.map(|g| g.ore.as_str())))
    }
    /// A belt of another system to fly to, when none of this one is left for it: the one asked by the options; a mission's
    /// own, else the fewest jumps to one with its ore — in no system less safe than the mission's; no mission — only if no
    /// belt here lets its ship dig, and where the guards come. None — none.
    pub fn away(&self, s: &State, goal: Option<&Goal>) -> Option<String> {
        if self.here_left(s, goal) { return None; }
        let text = |b: &Val, f: &str| b.get(f).and_then(Val::as_str).unwrap_or("").to_string();
        if let Some(b) = &self.o.belt {
            let q = b.to_lowercase();
            return s.content("belt").iter().find(|x| text(x, "id") == *b || text(x, "name").to_lowercase() == q).map(|x| text(x, "id")).filter(|k| !s.is_here(k) && s.route(system_of(k)).is_some());
        }
        let ore = goal.map(|g| g.ore.as_str());
        let has = |b: &Val| ore.is_none_or(|o| b.get("ores").and_then(|x| x.get(o)).and_then(Val::as_f64).is_some_and(|w| w > 0.0));
        let own = goal.map(|g| g.belt.clone()).filter(|b| !b.is_empty());
        if own.is_none() && s.content("belt").iter().any(|b| has(b) && s.is_here(&text(b, "id")) && s.belt_open(&text(b, "id"))) { return None; }
        let sec = |k: &str| s.security_of(system_of(k)).unwrap_or(1.0);
        let floor = own.as_deref().map(sec).unwrap_or(GUARDED);
        s.content("belt").iter().filter(|b| has(b)).map(|b| text(b, "id"))
            .filter(|b| !s.is_here(b) && s.belt_open(b) && !self.emptied(b, ore) && sec(b) >= floor - 1e-9)
            .filter_map(|b| Some((own.as_ref() != Some(&b), s.route(system_of(&b))?.len(), b))).min().map(|x| x.2)
    }

    /// The mission's ore still waits at its own place, as far as it knows (not found mined out there); with a belt asked —
    /// only a place by that belt.
    pub fn place_left(&self, s: &State, goal: Option<&Goal>) -> bool {
        let Some(g) = goal.filter(|g| g.place) else { return false };
        if let Some(b) = &self.o.belt {
            if &g.belt != b && s.celestial(&g.belt).is_none_or(|x| x.name.to_lowercase() != b.to_lowercase()) { return false; }
        }
        s.my_place().is_none_or(|p| !self.emptied(&place_key(&p), Some(&g.ore)))
    }
    // where the ship digs, as the marks of the emptied ones name it: the mission's own place, if it is at it, else the belt
    fn field_here(s: &State) -> Option<String> {
        let at = s.my_place().filter(|p| s.distance_to_point(p.pos) < fight::AT_PLACE);
        at.map(|p| place_key(&p)).or_else(|| Miner::belt_here(s).map(|b| b.key))
    }

    /// The belt found with nothing for it: none of the ore (a mission's), or None — no rock it may mine at all (that one
    /// counts for every ore). An ore mined out is no reason to keep off the belt for another one.
    pub fn found_empty(&mut self, belt: &str, ore: Option<&str>) { self.empty_belts.insert((belt.to_string(), ore.unwrap_or("").to_string())); }
    // the belt found with nothing for it: none at all, or none of the ore
    fn emptied(&self, belt: &str, ore: Option<&str>) -> bool {
        let has = |o: &str| self.empty_belts.contains(&(belt.to_string(), o.to_string()));
        has("") || ore.is_some_and(has)
    }

    /// Every belt it may mine found with nothing for it since it last looked anew: the one asked; for a mission the ones
    /// with its ore; else all. The words why; None — a belt is left to try.
    pub fn nowhere(&self, s: &State, goal: Option<&Goal>) -> Option<String> {
        if self.place_left(s, goal) || self.away(s, goal).is_some() { return None; }
        let belts: Vec<Thing> = s.things().into_iter().filter(|t| t.kind == "belt").collect();
        if belts.is_empty() { return None; }
        if let Some(b) = &self.o.belt {
            let q = b.to_lowercase();
            let it = belts.iter().find(|x| &x.key == b || x.name.to_lowercase() == q)?;
            return self.emptied(&it.key, goal.map(|g| g.ore.as_str())).then(|| match goal {
                Some(g) => format!("В поясе «{}» нет камней с рудой «{}»", it.name, s.type_name(&g.ore)),
                None => format!("В поясе «{}» нет камней, которые можно копать", it.name),
            });
        }
        let belts: Vec<Thing> = belts.into_iter().filter(|b| s.belt_open(&b.key)).collect();
        let (with, ore) = match goal.filter(|_| !s.content("belt").is_empty()) {
            Some(g) => (s.belts_with(&g.ore), Some(s.type_name(&g.ore))),
            None => (belts.iter().map(|b| b.key.clone()).collect(), None),
        };
        let all = belts.iter().filter(|b| with.contains(&b.key)).all(|b| self.emptied(&b.key, goal.map(|g| g.ore.as_str())));
        all.then(|| match ore {
            Some(o) => format!("Ни в одном поясе с рудой «{o}» нет камней, которые можно копать"),
            None => "Ни в одном поясе нет камней, которые можно копать".to_string(),
        })
    }

    /// The rock to drill: the nearest with ore (of the type asked: a mission's) that no other ship drills and no other
    /// miner of the fleet took. None and how many rocks with that ore are in sight (all of them taken — another belt).
    pub fn choose_rock(&self, s: &State, ore: Option<&str>) -> (Option<Thing>, usize) {
        let (drilled, taken) = (s.drilled_by_others(), self.o.claims.others(self.n));
        let rocks: Vec<Thing> = s.asteroids().into_iter().filter(|a| a.qty > 0 && ore.is_none_or(|o| a.ore == o)).collect();
        let n = rocks.len();
        (rocks.into_iter().find(|a| !drilled.contains(&a.id) && !taken.contains(&a.id)), n)
    }

    /// The mission the miner works for (missions on, one taken): its ore, the units still to bring — the hangar of its
    /// station counted off when the miner was last docked there —, the agent's station (not known — home), its belt.
    pub fn goal(&self, s: &State, home: &str) -> Option<Goal> {
        let Some(m) = s.mission().filter(|m| self.o.missions && !m.is_combat()) else {
            return self.o.ore.clone().map(|ore| Goal { ore, need: i64::MAX, place: false, station: self.base(s, home), belt: String::new() });
        };
        let station = s.seat_of(&m.clan, m.level).unwrap_or_else(|| home.to_string());
        let stocked = if self.stock.0 == station { self.stock.1.get(&m.ore).copied().unwrap_or(0) } else { 0 };
        Some(Goal { need: (m.qty - stocked).max(0), place: m.has_place(), ore: m.ore, station, belt: m.belt })
    }
    /// What to dig now for the mission: its ore; while that is out in every belt — the other one it was told to dig
    /// meanwhile (dig_aside), till a rock of the mission's own is in sight or it is time to look for one anew.
    pub fn aim(&mut self, s: &State, goal: Option<&Goal>) -> Option<Goal> {
        let g = goal?;
        let Some((ore, since)) = self.aside.clone() else { return Some(g.clone()) };
        if ore == g.ore || self.since(since) >= ASIDE || self.choose_rock(s, Some(&g.ore)).0.is_some() {
            self.aside = None;
            self.empty_belts.retain(|(_, o)| *o != g.ore);
            return Some(g.clone());
        }
        Some(Goal { ore, need: i64::MAX, place: false, ..g.clone() })
    }
    /// The mission's ore found out in every belt: another one to dig meanwhile, for the missions to come — what this
    /// clan's other agents asked, else the commonest one of the belts it may mine. None — there is none (it rests).
    pub fn dig_aside(&mut self, s: &State, goal: &Goal) -> Option<String> {
        self.out.insert(goal.ore.clone(), self.clock.now());
        // (the one dug meanwhile is out too)
        if self.aside.take().is_some() || self.o.belt.is_some() || (self.o.ore.is_some() && s.mission().is_none()) { return None; }
        let clan = s.mission().map(|m| m.clan).unwrap_or_default();
        let there = |o: &str| o != goal.ore && !self.is_out(o) && s.belts_with(o).iter().any(|b| s.is_here(b) && s.belt_open(b) && !self.emptied(b, Some(o)));
        let mut asked: Vec<(&(String, i64), &String)> = self.asks.iter().filter(|(k, (o, _))| k.0 == clan && there(o)).map(|(k, (o, _))| (k, o)).collect();
        asked.sort_by_key(|(k, _)| std::cmp::Reverse(k.1));
        let ore = asked.first().map(|x| x.1.clone()).or_else(|| {
            let mut all: Vec<(String, f64)> = Vec::new();
            for b in s.content("belt").iter().filter(|b| b.get("id").and_then(Val::as_str).is_some_and(|k| s.is_here(k) && s.belt_open(k))) {
                let count = b.get("count").and_then(Val::as_f64).unwrap_or(1.0);
                let Some(Val::Map(ores)) = b.get("ores") else { continue };
                let sum: f64 = ores.iter().filter_map(|(_, w)| w.as_f64()).sum();
                for (o, w) in ores.iter().filter_map(|(o, w)| Some((o, w.as_f64()?))).filter(|(o, w)| *w > 0.0 && there(o)) {
                    let n = count * w / sum;
                    match all.iter_mut().find(|x| x.0 == **o) { Some(x) => x.1 += n, None => all.push((o.to_string(), n)) }
                }
            }
            all.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map(|x| x.0)
        })?;
        self.aside = Some((ore.clone(), self.clock.now()));
        Some(ore)
    }
    fn is_out(&self, ore: &str) -> bool { self.out.get(ore).is_some_and(|t| self.since(*t) < OUT) }
    // in a belt: the ores in sight are out no more
    fn seen_ores(&mut self, s: &State) {
        if self.out.is_empty() { return; }
        let seen: HashSet<String> = s.asteroids().into_iter().filter(|a| a.qty > 0).map(|a| a.ore).collect();
        let back: Vec<String> = self.out.keys().filter(|o| seen.contains(*o)).cloned().collect();
        for o in back { if self.choose_rock(s, Some(&o)).0.is_some() { self.out.remove(&o); self.empty_belts.retain(|(_, e)| *e != o); } }
    }
    /// A clan's agents that give this pilot mining missions now: offered, opened by its rating, made for its ship — a level for
    /// barges is taken in a barge only (a miner's hold and drills would be at it for hours).
    pub fn for_ship(s: &State, clan: &ray_client::Clan) -> Vec<ray_client::Agent> {
        let (r, fleet) = (s.rating(&clan.id), s.fleet());
        clan.agents.iter().filter(|a| a.open && r >= a.need - 1e-9 && (a.fleet.is_empty() || a.fleet == "miner" || a.fleet == fleet)).cloned().collect()
    }
    // of the agents that would give it work, the one to fly to: a way there, where the guards come rather than not, the highest level
    fn best<'a>(s: &State, agents: impl Iterator<Item = (&'a ray_client::Clan, ray_client::Agent)>) -> Option<(&'a ray_client::Clan, ray_client::Agent)> {
        let safe = |a: &ray_client::Agent| s.security_of(system_of(&a.station)).is_none_or(|x| x >= GUARDED - 1e-9);
        agents.filter(|(_, a)| s.route(system_of(&a.station)).is_some())
            .max_by(|(k, a), (l, b)| (safe(a), a.level).cmp(&(safe(b), b.level)).then(s.rating(&k.id).total_cmp(&s.rating(&l.id))).then(l.id.cmp(&k.id)))
    }
    /// In a barge at a station with no missions for barges for it: the station of the agent that has them (best) and why.
    /// None — here is as good as anywhere.
    pub fn work_at(&self, s: &State) -> Option<(String, String)> {
        let fleet = s.fleet();
        if self.work() != Work::Mine || fleet == "miner" { return None; }
        let work = |k: &ray_client::Clan| Miner::for_ship(s, k).into_iter().filter(|a| a.fleet == fleet).collect::<Vec<_>>();
        if s.station_key().is_some_and(|st| s.agents_at(st).iter().any(|k| !work(k).is_empty())) { return None; }
        let clans = s.clans();
        let (k, a) = Miner::best(s, clans.iter().flat_map(|k| work(k).into_iter().map(move |a| (k, a))))?;
        Some((a.station, format!("Задания для баржи даёт клан «{}»", k.name)))
    }
    /// the agents of a clan (of those given) that have work for it now: a miner's — for its ship; a fighter's — of the levels
    /// whose pilot it is
    pub(crate) fn work_of(&self, s: &State, k: &ray_client::Clan) -> Vec<ray_client::Agent> {
        if !self.fighting(s) { return Miner::for_ship(s, k); }
        let (r, top) = (s.rating(&k.id), grow::ready(s));
        k.agents.iter().filter(|a| a.open && r >= a.need - 1e-9 && a.level <= top).cloned().collect()
    }
    /// where it earns a clan's money: the station of the clan's agent that has the best work for it, else the clan's own
    pub(crate) fn earns_at(&self, s: &State, k: &ray_client::Clan) -> String {
        Miner::best(s, self.work_of(s, k).into_iter().map(|a| (k, a))).map(|(_, a)| a.station).unwrap_or_else(|| k.station.clone())
    }
    /// The order the agents here are asked in: of the clan whose money its growth wants (want) first; one whose ore lies here
    /// already for its whole mission, then the ones whose ore is not out and may be dug by its ship, the highest level first
    /// (what an agent asks is known from its last mission), the best rating.
    pub fn ask_order(&self, s: &State, want: Option<&str>, agents: &mut [(ray_client::Clan, ray_client::Agent)]) {
        agents.sort_by_cached_key(|(k, a)| {
            let ask = self.asks.get(&(k.id.clone(), a.level));
            let here = ask.is_some_and(|(o, q)| State::units(s.hangar(), o) >= *q);
            let rating = s.rating(&k.id);
            let dug = |o: &str| a.places(rating) || s.content("belt").is_empty() || s.belts_with(o).iter().any(|b| Miner::reachable(s, b));
            (want.is_some_and(|w| w != k.id), !here, !here && ask.is_some_and(|(o, _)| self.is_out(o) || !dug(o)), std::cmp::Reverse(a.level), std::cmp::Reverse((rating * 1000.0) as i64))
        });
    }
    /// what an agent asked (a mission taken): the ore and the units
    pub fn asked(&mut self, clan: &str, level: i64, ore: &str, qty: i64) { self.asks.insert((clan.to_string(), level), (ore.to_string(), qty)); }
    // docked: what the station's hangar holds of each ore
    fn take_stock(&mut self, s: &State) {
        let Some(here) = s.station_key() else { return };
        let mut by: HashMap<String, i64> = HashMap::new();
        for (_, ty, q) in State::items(s.hangar()) { *by.entry(ty).or_default() += q; }
        self.stock = (here.to_string(), by);
    }
    fn mission_text(s: &State, m: &Mission) -> String {
        if m.is_combat() { return fight::mission_text(s, m); }
        let vol = s.type_of(&m.ore).and_then(|t| t.get("volume")).and_then(Val::as_f64).unwrap_or(0.0) * m.qty as f64;
        format!("«{}» × {} ед. ({:.0} м³)", s.type_name(&m.ore), m.qty, vol)
    }

    // docked where agents sit with no mission: one from the highest agent the rating opens (refused — the next down)
    async fn take_mission(&mut self, c: &Client) -> Result<(), Stop> {
        let agents = {
            let s = c.state();
            if s.mission().is_some() { return Ok(()); }
            let here = s.station_key().unwrap_or("").to_string();
            let clans = s.agents_at(&here);
            if clans.is_empty() {
                let name = s.station().map(|x| x.str("name").to_string()).unwrap_or_default();
                drop(s);
                if self.no_agents.insert(here) { self.say(format!("На «{name}» нет агентов кланов — копаю без заданий")); }
                return Ok(());
            }
            let want = self.earns_for(&s);
            let mut a: Vec<_> = clans.iter().flat_map(|k| self.work_of(&s, k).into_iter().map(|a| (k.clone(), a))).collect();
            if self.fighting(&s) { a.sort_by_key(|(k, a)| (want.as_ref().is_some_and(|w| *w != k.id), std::cmp::Reverse(a.level))); } else { self.ask_order(&s, want.as_deref(), &mut a); }
            a
        };
        let kind = if self.fighting(&c.state()) && !self.o.kinds.is_empty() { self.o.kinds[self.turn % self.o.kinds.len()].clone() } else { "mine".to_string() };
        for (clan, a) in agents {
            match c.call("Pilot", "missionTake", val!({ "clan": clan.id.as_str(), "level": a.level, "kind": kind.as_str() })).await {
                Ok(r) => {
                    let Some(m) = r.get("mission").and_then(Mission::of) else { continue };
                    self.summary.missions += 1;
                    if m.is_combat() { self.summary.fights += 1; self.turn += 1; } else { self.asked(&clan.id, a.level, &m.ore, m.qty); }
                    let what = Miner::mission_text(&c.state(), &m);
                    let belt = r.get("mission").and_then(|x| x.get("beltName")).and_then(Val::as_str).unwrap_or(&m.belt).to_string();
                    let at = if !m.is_combat() && m.has_place() { "шахта клана у пояса" } else { "пояс" };
                    self.say(format!("Взял задание у агента «{}» ({}-й уровень, «{}»): {what}, {at} «{belt}»; награда — {}", a.name, a.level, clan.name, clan.money_text(m.reward)));
                    return self.wait(c, |s| s.mission().is_some(), self.game(10.0)).await;
                }
                Err(e) if e.is(err::MISSION) => self.say(format!("Агент «{}» не дал задания: {}", a.name, e.message)),
                // (its belt lies lower than the key may fly: the next agent down)
                Err(e) if e.is(err::KEY_LIMIT) => {
                    self.say(format!("Агент «{}»: задание не для этого ключа — {}", a.name, e.message));
                    if self.refused.insert(format!("агент {}", a.name), self.clock.now()).is_none() { self.news(format!("Не взял задание «{}»: {}", a.name, e.message), true); }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    // docked at the mission's clan's station with all its ore here (the hangar and the hold): handed in, the clan pays
    async fn hand_in(&mut self, c: &Client) -> Result<(), Stop> {
        let (m, have, clan, what) = {
            let s = c.state();
            let Some(m) = s.mission() else { return Ok(()) };
            let Some(k) = s.clan(&m.clan) else { return Ok(()) };
            if s.station_key().map(str::to_string) != s.seat_of(&m.clan, m.level) { return Ok(()); }
            let have = if m.is_combat() { i64::from(m.done()) } else { State::units(s.hangar(), &m.ore) + State::units(s.cargo(), &m.ore) };
            let what = Miner::mission_text(&s, &m);
            (m, have, k, what)
        };
        if m.is_combat() && have == 0 { return Ok(()); }
        if have < m.qty {
            self.say(format!("Задание: {what} — на станции {have} ед., не хватает {}", m.qty - have));
            return Ok(());
        }
        match c.call("Pilot", "missionDone", Val::map()).await {
            Ok(r) => {
                self.summary.handed += 1;
                self.summary.paid += m.reward;
                if m.is_combat() { self.summary.fights_done += 1; }
                let (all, rating) = (r.get("jetons").and_then(Val::as_int).unwrap_or(0), r.get("rating").and_then(Val::as_f64).unwrap_or(0.0));
                self.say(format!("Сдал задание агенту: {what}; «{}» заплатили {} (у пилота {}), рейтинг у клана {}", clan.name, clan.money_text(m.reward), clan.money_text(all), rating_text(rating)));
                self.wait(c, |s| s.mission().is_none(), self.game(10.0)).await?;
            }
            Err(e) if e.is(err::NOT_DONE) || e.is(err::NO_MISSION) || e.is(err::NOT_HERE) => self.say(format!("Агент не принял задание: {}", e.message)),
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    // a mission that cannot be done here (its ore in no belt): given up — the rating falls as for one out of time
    async fn drop_mission(&mut self, c: &Client, why: &str) -> Result<(), Stop> {
        self.say(format!("{why} — отказываюсь от задания"));
        match c.call("Pilot", "missionDrop", Val::map()).await {
            Ok(r) => self.say(format!("Задание брошено; рейтинг у клана {}", rating_text(r.get("rating").and_then(Val::as_f64).unwrap_or(0.0)))),
            Err(e) if e.is(err::NO_MISSION) => {}
            Err(e) => return Err(e.into()),
        }
        self.wait(c, |s| s.mission().is_none(), self.game(10.0)).await
    }
    // the belt the ship is at: the nearest
    fn belt_here(s: &State) -> Option<Thing> { s.things().into_iter().filter(|t| t.kind == "belt").min_by(|a, b| s.distance_to(a).total_cmp(&s.distance_to(b))) }

    // Through the gates to another system, a jump after a jump (the ship flies to each gate by itself); in space.
    pub(crate) async fn travel(&mut self, c: &Client, to: &str) -> Result<(), Stop> {
        loop {
            let (gate, name, next, left) = {
                let s = c.state();
                if s.is_here(to) { return Ok(()); }
                let no_way = || CallError::own(err::NO_TARGET, "", format!("Нет дороги через ворота в систему «{}»: её нет или ключу туда нельзя", s.place_name(to)));
                let way = s.route(to).ok_or_else(no_way)?;
                let g = way.first().and_then(|g| s.celestial(g)).ok_or_else(no_way)?;
                let next = s.content("gate").iter().find(|x| x.get("id").and_then(Val::as_str) == Some(g.key.as_str())).and_then(|x| x.get("to")).and_then(Val::as_str).map(|t| system_of(t).to_string()).unwrap_or_default();
                (g.id, g.name, next, way.len())
            };
            self.say(format!("Лечу к воротам «{name}»; прыжков до системы «{}»: {left}", c.state().place_name(to)));
            c.call("Ship", "jump", val!({ "gate": gate })).await?;
            let there = next.clone();
            self.wait(c, move |s| s.system_id() == there && s.in_space(), self.game(600.0)).await?;
            self.summary.jumps += 1;
            let words = { let s = c.state(); format!("Прыгнул: система «{}», безопасность {}", s.place_name(&next), s.security_of(&next).map(|x| format!("{x:.1}").replace('.', ",")).unwrap_or_else(|| "неизвестна".into())) };
            self.say(words);
        }
    }

    async fn warp_to_belt(&mut self, c: &Client, goal: Option<&Goal>) -> Result<(), Stop> {
        let own = { let s = c.state(); self.place_left(&s, goal) };
        // (the mine, or the only belts left for it — in another system: there first)
        let far = { let s = c.state(); if own { goal.map(|g| g.belt.clone()).filter(|b| !b.is_empty() && !s.is_here(b)) } else { self.away(&s, goal) } };
        if let Some(b) = far { return self.travel(c, system_of(&b)).await; }
        if own && c.state().my_place().is_none() {
            self.say("Метки шахты ещё нет — жду");
            self.wait_up_to(c, |s| s.my_place().is_some(), self.game(10.0)).await?;
        }
        // (the mission's own place first; its mark never came — the belts)
        let (own, id, key, name, d) = {
            let s = c.state();
            match s.my_place().filter(|_| own) {
                Some(p) => (true, p.id, place_key(&p), "шахта задания".to_string(), s.distance_to_point(p.pos)),
                None => { let b = self.choose_belt(&s, goal)?; let d = s.distance_to(&b); (false, b.id, b.key, b.name, d) }
            }
        };
        self.say(if own { format!("Варп к шахте задания, до неё {:.0} км", d / 1000.0) } else { format!("Варп к поясу «{name}» ({key}), до него {:.0} км", d / 1000.0) });
        if let Err(e) = c.call("Ship", "warpTo", val!({ "target": id })).await {
            if e.is(err::TOO_CLOSE) {
                self.say(if own { "Шахта рядом, но камней в ней не осталось — лечу в пояса" } else { "Пояс рядом, но камней в обзоре нет — беру другой пояс" });
                self.found_empty(&key, goal.map(|g| g.ore.as_str()));
                return Ok(());
            }
            return Err(e.into());
        }
        self.wait(c, State::warping, self.game(60.0)).await?;
        self.summary.warps += 1;
        self.say("Варп начался");
        self.wait(c, |s| s.me().is_some() && !s.warping(), self.game(300.0)).await?;
        let (n, of) = { let s = c.state(); (s.asteroids().len(), self.choose_rock(&s, goal.map(|g| g.ore.as_str())).1) };
        match goal {
            Some(g) => self.say(format!("Вышел из варпа у «{name}»; астероидов в обзоре: {n}, с рудой «{}»: {of}", c.state().type_name(&g.ore))),
            None => self.say(format!("Вышел из варпа у «{name}»; астероидов в обзоре: {n}")),
        }
        if of == 0 { self.found_empty(&key, goal.map(|g| g.ore.as_str())); }
        Ok(())
    }

    async fn mine_rock(&mut self, c: &Client, rock: Thing, goal: Option<&Goal>) -> Result<(), Stop> {
        let (range, d, warp_min) = {
            let s = c.state();
            let drills = s.drills();
            if drills.is_empty() { return Err(CallError::own(err::NO_ITEM, "", "На корабле нет буров — поставьте бур на станции").into()); }
            // (the shortest drill's; none known — 10 km)
            let range = drills.iter().filter_map(|m| s.type_of(m.str("type")).and_then(|t| t.get("range")).and_then(Val::as_f64)).reduce(f64::min).unwrap_or(10_000.0);
            (range, s.distance_to(&rock), Miner::warp_min(&s))
        };
        let (want, keep) = (range * 0.8, range * self.o.keep);
        let _taken = Taken { claims: self.o.claims.clone(), rock: rock.id, miner: self.n };
        self.say(format!("Цель: астероид «{}» {} — {} ед. руды, {:.1} км", rock.name, rock.id, rock.qty, d / 1000.0));
        let key = rock.key.clone();
        let dist = move |s: &State| s.thing(&key).map(|t| s.distance_to(&t));
        if d > warp_min {
            self.say("Далеко — варп к астероиду");
            c.call("Ship", "warpTo", val!({ "target": rock.id, "distance": keep })).await?;
            self.wait(c, State::warping, self.game(60.0)).await?;
            self.wait(c, |s| s.me().is_some() && !s.warping(), self.game(300.0)).await?;
        }
        // kept at its distance from the rock (closer — backs off): not up close, the bodies collide
        let d = dist(&c.state()).unwrap_or(f64::INFINITY);
        self.say(format!("Держусь в {:.1} км от камня (бур берёт {:.1} км), сейчас {:.1} км", keep / 1000.0, range / 1000.0, d / 1000.0));
        c.call("Ship", "keepAtRange", val!({ "target": rock.id, "range": keep.round() })).await?;
        if d > want {
            let d2 = dist.clone();
            self.wait_for(c, move |s| d2(s).is_none_or(|d| d <= want), self.game(120.0), Look::Near(rock.key.clone(), want)).await?;
            if dist(&c.state()).is_none() { self.say("Астероид пропал из обзора"); return Ok(()); }
        }
        if !c.state().is_locked(rock.id) {
            self.say("Захватываю цель");
            if let Err(e) = c.call("Ship", "lock", val!({ "target": rock.id })).await {
                if !e.is(err::TOO_MANY_TARGETS) { return Err(e.into()); }
                let others: Vec<u32> = c.state().targets().iter().map(|t| t.0).filter(|&t| t != rock.id).collect();
                for t in others { c.call("Ship", "unlock", val!({ "target": t })).await?; }
                self.wait(c, |s| s.targets().is_empty(), self.game(10.0)).await?;
                c.call("Ship", "lock", val!({ "target": rock.id })).await?;
            }
            let id = rock.id;
            let key = rock.key.clone();
            self.wait(c, move |s| s.is_locked(id) || s.thing(&key).is_none(), self.game(15.0)).await?;
            if !c.state().is_locked(rock.id) { self.say("Захват сорвался — астероид пропал"); return Ok(()); }
            self.summary.locked += 1;
            self.say("Цель захвачена");
        }
        let start: Vec<u32> = c.state().drills().iter().filter(|m| !m.flag("active") || m.flag("stopping")).map(|m| m.id).collect();
        for &m in &start { c.call(m, "activate", val!({ "target": rock.id })).await?; }
        let id = rock.id as i64;
        let on = move |s: &State| s.drills().iter().filter(|m| m.flag("active") && !m.flag("stopping") && m.int("target") == Some(id)).count();
        let n = start.len();
        let _ = self.wait(c, move |s| on(s) >= n, self.game(5.0)).await;
        self.say(format!("Буры работают: {} шт. по «{}»", on(&c.state()), rock.name));
        // dig till the cargo has its share (or the mission's ore), the rock is gone or the drills stop by themselves
        let (full, key, want) = (self.o.full, rock.key.clone(), goal.map(|g| (g.ore.clone(), g.need)));
        let enough = move |s: &State| want.as_ref().is_some_and(|(o, n)| State::units(s.cargo(), o) >= *n);
        self.wait(c, move |s| s.cargo_fill() >= full || enough(s) || s.thing(&key).is_none() || s.drills().iter().all(|m| !m.flag("active")), self.game(900.0)).await?;
        let s = c.state();
        self.say(format!("Трюм: {:.1} м³ из {:.1} м³ ({:.0} %)", s.volume_of(s.cargo()), s.cargo_capacity(), s.cargo_fill() * 100.0));
        Ok(())
    }

    // why home: the mission's ore all there (done), else the hold full
    fn home_why(s: &State, done: Option<&Goal>) -> String {
        match done {
            Some(g) => format!("Руды на задание хватает: «{}» в трюме {} ед.", s.type_name(&g.ore), State::units(s.cargo(), &g.ore)),
            None => format!("Трюм заполнен на {:.0} %", s.cargo_fill() * 100.0),
        }
    }
    // to a station (home, or the mission's clan's), docked; a trip made when it brings ore
    async fn go_home(&mut self, c: &Client, to: &str, why: String) -> Result<(), Stop> {
        let (name, jumps, ore) = {
            let s = c.state();
            let here = s.is_here(to);
            let name = if here { s.celestial(to).map(|x| x.name) } else { Some(s.place_name(to)).filter(|n| n != to) };
            (name, if here { 0 } else { s.route(system_of(to)).map(|w| w.len()).unwrap_or(0) }, Miner::ore_units(&s))
        };
        let Some(name) = name else { return Err(CallError::own(err::NO_TARGET, "", format!("Не нашёл станцию {to}")).into()) };
        self.say(format!("{why} — лечу на «{name}»{}", if jumps > 0 { format!(", прыжков: {jumps}") } else { String::new() }));
        // (docked at another: out first)
        let here = c.state().station().map(|s| s.id);
        if let Some(id) = here {
            c.call(id, "undock", Val::map()).await?;
            self.wait(c, State::in_space, self.game(30.0)).await?;
            self.summary.undocked += 1;
        }
        let on: Vec<u32> = c.state().modules().iter().filter(|m| m.flag("active") && !m.flag("stopping")).map(|m| m.id).collect();
        for m in on { c.call(m, "deactivate", Val::map()).await?; }
        self.travel(c, system_of(to)).await?;
        let st = c.state().celestial(to).map(|x| x.id);
        let Some(st) = st else { return Err(CallError::own(err::NO_TARGET, "", format!("Не нашёл станцию {to}")).into()) };
        c.call("Ship", "dock", val!({ "station": st })).await?;
        self.wait(c, State::docked, self.game(600.0)).await?;
        self.summary.docked += 1;
        if ore > 0 { self.summary.trips += 1; }
        self.say(format!("Причалил: «{}»", c.state().station().map(|s| s.str("name").to_string()).unwrap_or_default()));
        Ok(())
    }

    // A raid: to the station it unloads at (the mission's, else home), or the nearest one of the system it is in, at once —
    // the pirates leave a ship that warped off. Held by a scrambler: no warp — it waits till the scrambler is off (its pirate gone or killed), then asks
    // again; the ship lost, its pilot wakes docked at home. Docked: a wait of hide, then the work goes on.
    async fn flee(&mut self, c: &Client, home: &str, why: &str) -> Result<(), Stop> {
        self.summary.raids += 1;
        // (what came of it counted from the raid's notice: the ship may be lost before the miner could answer)
        let from = {
            let s = c.state();
            s.notices.iter().rev().find(|n| n.seq > self.raid_seen && RAIDS.contains(&n.key.as_str())).map(|n| n.seq - 1).unwrap_or(s.notice_seq)
        };
        self.raid_seen = c.state().notice_seq;
        let to = { let s = c.state(); self.goal(&s, home).map(|g| g.station).unwrap_or_else(|| self.base(&s, home)) };
        let out = WayOut::of(&c.state(), &to)?;
        self.say(format!("Налёт: {why} — ухожу {}", out.text));
        // (the drills off: nothing to wait for at the station)
        let on: Vec<u32> = c.state().modules().iter().filter(|m| m.flag("active") && !m.flag("stopping")).map(|m| m.id).collect();
        for m in on { c.call(m, "deactivate", Val::map()).await?; }
        let mut held = false;
        while !c.state().docked() {
            // (the state let go before the wait: it is the client's while it waits)
            let by = c.state().held_by();
            if let Some(h) = by {
                if !held { self.say(format!("«{}» держит глушителем — варп невозможен; жду, пока глушитель снимут", h.name)); }
                held = true;
                self.wait_up_to(c, |s| s.docked() || s.held_by().is_none(), self.game(600.0)).await?;
                continue;
            }
            // no own ship in space (just lost: its pilot about to wake docked) — nothing to fly yet
            if !c.state().in_space() {
                self.wait_up_to(c, |s| s.docked() || s.in_space(), self.game(10.0)).await?;
                continue;
            }
            // (through a gate — another system: looked anew)
            let sys = c.state().system_id().to_string();
            if !c.state().warping() {
                let out = WayOut::of(&c.state(), &to)?;
                if let Err(e) = out.go(c).await {
                    if e.is(code::DISCONNECTED) { return Err(e.into()); }
                    self.say(format!("Не ухожу: {}", e.message));
                }
            }
            // the warp begun (then docked), docked, or held — else the dock asked again
            if !self.wait_up_to(c, |s| s.docked() || s.warping() || s.held_by().is_some() || s.system_id() != sys, self.game(60.0)).await? { continue; }
            if c.state().warping() { self.wait_as(c, |s| s.docked() || s.system_id() != sys || (s.in_space() && !s.warping()), self.game(600.0)).await?; }
        }
        let lost = c.state().notices.iter().any(|n| n.seq > from && n.key.starts_with(LOST));
        self.raid_seen = c.state().notice_seq;
        self.hear(c);
        if lost {
            self.say("Корабль потерян в налёте — пилот дома");
        } else {
            self.summary.fled += 1;
            self.summary.docked += 1;
            let here = c.state().station().map(|s| s.str("name").to_string()).unwrap_or_default();
            self.say(format!("Ушёл от налёта: причалил на «{here}»"));
        }
        // (lost: the raid is over — its pirates leave a ship gone)
        let hide = if lost { Duration::ZERO } else { self.game(self.o.hide.as_secs_f64()).min(self.left()) };
        if !hide.is_zero() {
            self.say(format!("Жду на станции {} с, пока пираты уйдут", secs_text(hide)));
            if !self.pause(c, hide).await { return Err(Stop::Done(STOPPED)); }
        }
        Ok(())
    }

    async fn unload(&mut self, c: &Client) -> Result<(), Stop> {
        let (cargo, hangar, ore) = {
            let s = c.state();
            let (Some(cargo), Some(hangar)) = (s.cargo(), s.hangar()) else { return Ok(()) };
            let ore: Vec<(String, String, i64)> = State::items(Some(cargo)).into_iter().filter(|(_, ty, _)| s.type_of(ty).and_then(|t| t.get("cat")).and_then(Val::as_str) == Some("ore")).collect();
            (cargo.id, hangar.id, ore)
        };
        if ore.is_empty() { return Ok(()); }
        let what: Vec<String> = { let s = c.state(); ore.iter().map(|(_, ty, q)| format!("{} × {q}", s.type_name(ty))).collect() };
        let ids: Vec<String> = ore.into_iter().map(|i| i.0).collect();
        let r = c.call(cargo, "move", val!({ "items": ids, "to": hangar })).await?;
        let moved = r.get("moved").and_then(Val::as_int).unwrap_or(0);
        self.summary.unloaded += moved;
        self.say(format!("Выгрузил руду в ангар: {moved} ед. ({})", what.join(", ")));
        Ok(())
    }

    async fn mine_loop(&mut self, c: &Client, home: &str) -> Result<(), Stop> {
        let mut ore = Miner::ore_units(&c.state());
        loop {
            if self.stopped() { return Err(Stop::Done(STOPPED)); }
            if self.left().is_zero() { return Err(Stop::Done("время вышло")); }
            // the ore mined: what came into the cargo since the last look
            let n = Miner::ore_units(&c.state());
            if n > ore { self.summary.mined += n - ore; }
            ore = n;
            self.hear(c);
            if c.state().docked() {
                self.unload(c).await?;
                ore = Miner::ore_units(&c.state());
                if self.o.missions { self.hand_in(c).await?; }
                if self.o.once && self.summary.trips > 0 { return Err(Stop::Done("рейс сделан")); }
                if self.o.grow {
                    match self.grow(c).await? {
                        fight::Grown::Go(st, why) => { self.go_home(c, &st, why).await?; continue; }
                        fight::Grown::Stuck(why) => {
                            let bare = { let s = c.state(); s.drills().is_empty() && !self.fighting(&s) };
                            if bare { self.no_tools(c, &why).await?; continue; }
                        }
                        // (a barge just boarded, its drills not affordable yet: nothing to dig with)
                        _ => {
                            let bare = { let s = c.state(); s.drills().is_empty() && !self.fighting(&s) };
                            if bare { self.no_tools(c, "на корабле нет буров").await?; continue; }
                        }
                    }
                } else if c.state().drills().is_empty() {
                    self.no_tools(c, "на корабле нет буров").await?;
                    continue;
                }
                self.save_for_token(c).await?;
                self.look(c);
                if self.fighting(&c.state()) { return Ok(()); }
                // the next purchase wants a clan's money the pilot lacks: its agents are the ones to work for
                let earn = { let s = c.state(); if s.mission().is_some() || !self.o.missions || !self.o.grow { None } else { self.earn_at(&s) }.or_else(|| if s.mission().is_some() || !self.o.missions { None } else { self.work_at(&s) }) };
                if let Some((station, why)) = earn {
                    if c.state().station_key() != Some(station.as_str()) { self.go_home(c, &station, why).await?; continue; }
                }
                if self.o.missions {
                    self.take_mission(c).await?;
                    // (its ore lies here already: handed in at once, and the next one taken)
                    let handed = self.summary.handed;
                    let here = { let s = c.state(); s.mission().is_some_and(|m| !m.is_combat() && State::units(s.hangar(), &m.ore) >= m.qty) };
                    if here { self.hand_in(c).await?; if self.summary.handed > handed { continue; } }
                }
                self.take_stock(&c.state());
                if self.resting {
                    let rest = self.game(self.o.rest.as_secs_f64()).min(self.left());
                    self.say(format!("Жду на станции {} с, пока отрастут камни", secs_text(rest)));
                    if !self.pause(c, rest).await { return Err(Stop::Done(STOPPED)); }
                    self.summary.rests += 1;
                    self.resting = false;
                    self.empty_belts.clear();
                    continue;
                }
                let st = c.state().station().map(|s| (s.id, s.str("name").to_string()));
                let Some((st, name)) = st else { continue };
                self.say(format!("Отстыковываюсь от «{name}»"));
                c.call(st, "undock", Val::map()).await?;
                self.wait(c, State::in_space, self.game(30.0)).await?;
                self.summary.undocked += 1;
                self.say("В космосе");
                continue;
            }
            // (the ship in what the pilot knows: the view came — the rocks around it too)
            self.wait(c, State::in_space, self.game(15.0)).await?;
            if c.state().warping() {
                self.say("Корабль в варпе — жду выхода");
                self.wait(c, |s| s.me().is_some() && !s.warping(), self.game(300.0)).await?;
                continue;
            }
            let goal = self.goal(&c.state(), home);
            if let Some(g) = &goal {
                let none = { let s = c.state(); self.o.belt.is_none() && !self.place_left(&s, Some(g)) && !s.content("belt").is_empty() && !s.belts_with(&g.ore).iter().any(|b| Miner::reachable(&s, b)) };
                if none {
                    let name = c.state().type_name(&g.ore);
                    self.drop_mission(c, &format!("Руды «{name}» нет ни в одном поясе, где кораблю можно копать")).await?;
                    continue;
                }
            }
            { let s = c.state(); self.seen_ores(&s); }
            let enough = goal.as_ref().is_some_and(|g| State::units(c.state().cargo(), &g.ore) >= g.need);
            // (what it digs for the mission now: its ore, or another one while that is out)
            let aim = { let s = c.state(); self.aim(&s, goal.as_ref()) };
            let to = goal.as_ref().map(|g| g.station.clone()).unwrap_or_else(|| self.base(&c.state(), home));
            if c.state().cargo_fill() >= self.o.full || enough {
                let why = Miner::home_why(&c.state(), goal.as_ref().filter(|_| enough));
                self.go_home(c, &to, why).await?;
                continue;
            }
            let (rock, n) = self.choose_rock(&c.state(), aim.as_ref().map(|g| g.ore.as_str()));
            match rock {
                Some(r) if self.o.claims.take(r.id, self.n) => self.mine_rock(c, r, aim.as_ref()).await?,
                // (taken by another miner of the fleet between the look and the take: look again)
                Some(_) => {}
                None => {
                    if n > 0 {
                        let here = Miner::field_here(&c.state());
                        self.say(format!("Все камни в обзоре заняты ({n} шт.) — беру другой пояс"));
                        if let Some(b) = here { self.found_empty(&b, aim.as_ref().map(|g| g.ore.as_str())); }
                    }
                    // nothing for it in any belt it may mine: home, and a wait there (rest) before it looks anew
                    let nowhere = self.nowhere(&c.state(), aim.as_ref());
                    match nowhere {
                        Some(why) => {
                            let other = { let s = c.state(); aim.as_ref().and_then(|g| self.dig_aside(&s, g)) };
                            match other {
                                Some(ore) => { let name = c.state().type_name(&ore); self.say(format!("{why} — пока копаю впрок «{name}» для следующих заданий")); }
                                None => { self.resting = true; self.go_home(c, &to, why).await? }
                            }
                        }
                        None => self.warp_to_belt(c, aim.as_ref()).await?,
                    }
                }
            }
        }
    }

    async fn session(&mut self, c: &Client) -> Result<(), Stop> {
        let r = c.login_key(&self.o.key, None).await?;
        let names: Vec<String> = c.state().pilots().iter().filter_map(|p| p.get("name").and_then(Val::as_str).map(str::to_string)).collect();
        self.say(format!("Вошёл по ключу «{}»; пилоты аккаунта: {}", r.get("account").and_then(|a| a.get("bot")).and_then(Val::as_str).unwrap_or("?"), names.join(", ")));
        // (the notices' numbers are this connection's)
        (self.seen, self.raid_seen) = (0, 0);
        let p = c.enter(self.o.pilot.as_deref()).await?;
        self.summary.pilot = p.get("name").and_then(Val::as_str).unwrap_or("").to_string();
        if self.home.is_none() { let s = c.state(); self.home = s.home_key().filter(|k| s.celestial(k).is_some() || s.place_name(k) != *k).or_else(|| s.home_station().map(|h| h.key)); }
        let Some(home) = self.home.clone() else { return Err(CallError::own(err::NO_TARGET, "", "Не нашёл домашнюю станцию").into()) };
        self.say(format!("Пилот «{}», {}; дом — {home}", self.summary.pilot, if c.state().docked() { "на станции" } else { "в космосе" }));
        let held = { let s = c.state(); s.mission().filter(|_| self.o.missions).map(|m| (Miner::mission_text(&s, &m), s.clan(&m.clan).map(|k| k.name).unwrap_or(m.clan))) };
        if let Some((what, clan)) = held { self.say(format!("Задание у пилота: {what} для «{clan}»")); }
        let mut errors = 0;
        loop {
            let fighting = self.fighting(&c.state());
            if fighting { self.say("Работа: бой — боевые задания агентов"); }
            let r = if fighting { self.fight_loop(c, &home).await } else { self.mine_loop(c, &home).await };
            let r = match r {
                // a fighter answers a raid with its guns (its loop shoots the ones on it)
                Err(Stop::Raid(_)) if self.fighting(&c.state()) => Ok(()),
                Err(Stop::Raid(why)) => self.flee(c, &home, &why).await,
                Err(Stop::Hurt(why)) => self.retreat(c, &home, &why).await,
                r => r,
            };
            match r {
                // away from a raid: the work goes on
                Ok(()) => {}
                Err(Stop::Err(e)) if !e.is(code::DISCONNECTED) && !FATAL.contains(&e.code.as_str()) && errors < 20 => {
                    errors += 1;
                    self.say(format!("Помеха: {} — начинаю шаг заново", e));
                    if !self.pause(c, self.game(2.0)).await { return Err(Stop::Done(STOPPED)); }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Work till the end: one trip (once), the time out, or an error after which trying makes no sense. (0, summary) —
    /// done as asked; (1, …) — refused for good (a bad key, no such pilot), (2, …) — no key.
    pub async fn run(&mut self) -> (i32, Summary) {
        if self.o.key.is_empty() {
            self.say("Нет ключа API: задайте RAY_KEY (в игре: Профиль → Ключи API)");
            self.summary.reason = "нет ключа".into();
            return (2, self.summary.clone());
        }
        self.say(format!("Бот запущен: {}{}; работа — {}; домой при трюме {:.0} %{}{}", self.o.url, if self.o.once { ", один рейс" } else { "" }, self.work().name(), self.o.full * 100.0,
            if self.o.missions { "; берёт задания агентов" } else { "" }, if self.o.grow { "; растит пилота" } else { "" }));
        let (mut backoff, mut code) = (1.0, 0);
        loop {
            if self.stopped() { self.summary.reason = STOPPED.into(); break; }
            let c = match Client::connect_with(&self.o.url, Options { lang: self.o.lang.clone(), clock: Some(self.clock.clone()), ..Options::default() }).await {
                Ok(c) => c,
                Err(e) if e.is(code::VERSION) => { self.say(format!("Ошибка: {e}")); self.summary.reason = e.code; code = 1; break; }
                Err(e) => {
                    if self.left().is_zero() { self.summary.reason = "время вышло".into(); break; }
                    self.summary.reconnects += 1;
                    self.say(format!("Нет связи: {e} — переподключаюсь через {backoff} с"));
                    self.rest(secs(backoff).min(self.left())).await;
                    backoff = (backoff * 2.0).min(30.0);
                    continue;
                }
            };
            backoff = 1.0;
            let r = self.session(&c).await;
            {
                let s = c.state();
                self.summary.sums += s.sums;
                self.summary.lost += s.lost;
            }
            let kicked = c.state().kicked.clone();
            c.close();
            match r {
                Ok(()) => break,
                Err(Stop::Done(why)) => { self.summary.reason = why.into(); break; }
                // (a raid, a fighter's retreat are answered in the session: never out here)
                Err(Stop::Raid(why)) | Err(Stop::Hurt(why)) => { self.summary.reason = why; break; }
                Err(Stop::Err(e)) => {
                    if let Some(k) = kicked { self.say(format!("Сервер отключил бота: {}", k.get("text").and_then(Val::as_str).unwrap_or(""))); self.summary.reason = "отключён сервером".into(); code = 1; break; }
                    if FATAL.contains(&e.code.as_str()) { self.say(format!("Ошибка: {e}")); self.summary.reason = e.code; code = 1; break; }
                    if self.left().is_zero() { self.summary.reason = "время вышло".into(); break; }
                    self.summary.reconnects += 1;
                    self.say(format!("Сбой: {e} — переподключаюсь"));
                    self.rest(secs(1.0)).await;
                }
            }
        }
        let s = &self.summary;
        let missions = if self.o.missions { format!("; заданий взято {}, сдано {}, заплачено {}", s.missions, s.handed, s.paid) } else { String::new() };
        self.say(format!("Итог: вылетов {}, варпов {}, захватов {}, добыто {} ед. руды, причаливаний {}, выгружено {} ед.{missions}{}{}; полёт сверен с сервером {} раз, расхождений {}{}",
            s.undocked, s.warps, s.locked, s.mined, s.docked, s.unloaded, raids_text(s), work_text(s), s.sums, s.lost, if s.reason.is_empty() { String::new() } else { format!(" — {}", s.reason) }));
        (code, self.summary.clone())
    }
}
