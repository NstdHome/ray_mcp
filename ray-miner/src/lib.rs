// The miner: an example bot for «Луч» on ray-client alone. Undock, warp to a belt, take the nearest asteroid nobody
// drills (another ship's drill on it, or a miner of the same fleet that took it — Claims), keep at 0.7 of the drill's range
// from it (not up close: the bodies collide), lock it, switch every drill on; the cargo nearly full — home to the station,
// the ore into its hangar; and again. Every rock in sight taken — another belt. Every step is logged in Russian. Its own
// connection; a connection lost — connects anew with a growing pause (1 → 30 s); the pilot waits for it in the game 2
// minutes.
//
// The agents' missions (missions, on by default): docked at a clan's station with none, it takes one from the highest
// agent its rating opens (HELLO info.clans); then mines only the mission's ore — the agent's belt first, else any belt
// with that ore — and flies to the clan's station as soon as the hold and the station's hangar have the units asked
// (or the hold is full), unloads, hands the mission in (missionDone: the clan pays, the rating grows) and takes the next.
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
use ray_client::{code, secs, val, CallError, Client, Mission, Options, State, Thing};

pub mod grow;
mod fight;
use ray_proto::Val;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
    /// waits and pauses are the game's time
    pub pace: f64,
    /// its work at the start: mining or fighting (switched on the way: Miner::switch)
    pub work: Work,
    /// docked, it grows the pilot toward its work's ship (books, skills, the ship, the modules)
    pub grow: bool,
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
        MinerOptions { url: "ws://127.0.0.1:8771/ws".into(), key: String::new(), pilot: None, belt: None, full: 0.95, once: false, max: None, lang: None, keep: KEEP, claims: Claims::default(), missions: true, hide: HIDE, rest: REST,
            pace: 1.0, work: Work::Mine, grow: true, tokens: true, kinds: vec!["clear".into(), "guard".into()], retreat: RETREAT }
    }
}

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
}

/// the share of the drill's range a miner keeps from its rock
pub const KEEP: f64 = 0.7;
/// away from a raid: the wait at the station before it flies again (the design's «ждёт минуту»)
pub const HIDE: Duration = Duration::from_secs(60);
/// no rocks in the belts it may mine: the wait at the station before it looks again
pub const REST: Duration = Duration::from_secs(600);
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
    pub reason: String,
}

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
    deadline: Option<Instant>,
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
    // the stations with no agents, said once
    no_agents: HashSet<String>,
    // flown home for want of rocks: docked, it waits rest before it undocks
    resting: bool,
    work: Arc<watch::Sender<Work>>,
    // the combat kinds asked so far (the next in turn)
    asked: usize,
    // the growth's refusals said once (a thing the server would not sell, fit…)
    refused: HashMap<String, Instant>,
}

impl Miner {
    pub fn new(o: MinerOptions) -> Miner {
        let deadline = o.max.map(|d| Instant::now() + d);
        let o = MinerOptions { full: o.full.clamp(0.05, 1.0), keep: o.keep.clamp(0.2, 0.9), retreat: o.retreat.clamp(0.1, 0.9), ..o };
        let n = MINERS.fetch_add(1, Ordering::Relaxed);
        let work = Arc::new(watch::channel(o.work).0);
        Miner {
            o, summary: Summary::default(), log: Box::new(|m| println!("{} {m}", now_s())), deadline, empty_belts: HashSet::new(), home: None, seen: 0, raid_seen: 0,
            stop: Arc::new(watch::channel(false).0), n, stock: Default::default(), no_agents: HashSet::new(), resting: false,
            work, asked: 0, refused: HashMap::new(),
        }
    }
    /// a handle to switch its work from outside (a fleet's modes)
    pub fn switch(&self) -> Switch { Switch(self.work.clone()) }
    fn work(&self) -> Work { *self.work.borrow() }
    /// a handle to stop it from outside, taken before run()
    pub fn stopper(&self) -> Stopper { Stopper(self.stop.clone()) }
    /// this miner among the ones that share Claims
    pub fn id(&self) -> u64 { self.n }
    fn stopped(&self) -> bool { *self.stop.borrow() }
    // a pause that a stop cuts short: false — stopped
    async fn pause(&self, d: Duration) -> bool {
        let mut stop = self.stop.subscribe();
        tokio::select! {
            _ = tokio::time::sleep(d) => !self.stopped(),
            _ = stop.wait_for(|s| *s) => false,
        }
    }
    fn say(&self, m: impl AsRef<str>) { (self.log)(m.as_ref()); }
    /// so many seconds of the game: the wall's time at the world's pace
    pub(crate) fn game(&self, s: f64) -> Duration { secs(s / self.o.pace.clamp(1e-3, 1e4)) }
    fn left(&self) -> Duration { self.deadline.map(|d| d.saturating_duration_since(Instant::now())).unwrap_or(Duration::MAX) }

    // wait for a condition, no longer than the miner has left; a raid on the ship cuts it short (Stop::Raid)
    async fn wait(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<(), Stop> {
        let seen = self.raid_seen;
        self.wait_as(c, move |s: &State| cond(s) || Miner::raid_in(s, seen).is_some(), t).await?;
        match Miner::raid_in(&c.state(), seen) {
            Some(why) => Err(Stop::Raid(why)),
            None => Ok(()),
        }
    }
    // wait for a condition whatever happens around (away from a raid)
    async fn wait_as(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<(), Stop> {
        if self.stopped() { return Err(Stop::Done(STOPPED)); }
        let left = self.left();
        if left.is_zero() { return Err(Stop::Done("время вышло")); }
        let mut stop = self.stop.subscribe();
        tokio::select! {
            r = c.until(cond, t.min(left)) => match r {
                Ok(()) => Ok(()),
                Err(e) if e.is(code::TIMEOUT) && self.left().is_zero() => Err(Stop::Done("время вышло")),
                Err(e) => Err(e.into()),
            },
            _ = stop.wait_for(|s| *s) => Err(Stop::Done(STOPPED)),
        }
    }
    // the same, out of time — false (not an error)
    async fn wait_up_to(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<bool, Stop> {
        match self.wait_as(c, cond, t).await {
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
    /// station counted off when the miner was last docked there —, the clan's station (not known — home), the agent's belt.
    pub fn goal(&self, s: &State, home: &str) -> Option<Goal> {
        if !self.o.missions { return None; }
        let m = s.mission().filter(|m| !m.is_combat())?;
        let station = s.clan(&m.clan).map(|k| k.station).unwrap_or_else(|| home.to_string());
        let stocked = if self.stock.0 == station { self.stock.1.get(&m.ore).copied().unwrap_or(0) } else { 0 };
        Some(Goal { need: (m.qty - stocked).max(0), ore: m.ore, station, belt: m.belt })
    }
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

    // docked at a clan's station with no mission: one from the highest agent the rating opens (refused — the next down)
    async fn take_mission(&mut self, c: &Client) -> Result<(), Stop> {
        let (clan, agents) = {
            let s = c.state();
            if s.mission().is_some() { return Ok(()); }
            let here = s.station_key().unwrap_or("").to_string();
            let Some(k) = s.clan_at(&here) else {
                let name = s.station().map(|x| x.str("name").to_string()).unwrap_or_default();
                drop(s);
                if self.no_agents.insert(here) { self.say(format!("На «{name}» нет агентов кланов — копаю без заданий")); }
                return Ok(());
            };
            let r = s.rating(&k.id);
            // (a fighter: the levels whose pilot it is)
            let top = if self.fighting(&s) { grow::ready(&s) } else { i64::MAX };
            let mut a: Vec<ray_client::Agent> = k.agents.iter().filter(|a| a.open && r >= a.need - 1e-9 && a.level <= top).cloned().collect();
            a.sort_by_key(|a| std::cmp::Reverse(a.level));
            (k, a)
        };
        let kind = if self.fighting(&c.state()) && !self.o.kinds.is_empty() { self.o.kinds[self.asked % self.o.kinds.len()].clone() } else { "mine".to_string() };
        for a in agents {
            match c.call("Pilot", "missionTake", val!({ "clan": clan.id.as_str(), "level": a.level, "kind": kind.as_str() })).await {
                Ok(r) => {
                    let Some(m) = r.get("mission").and_then(Mission::of) else { continue };
                    self.summary.missions += 1;
                    if m.is_combat() { self.summary.fights += 1; self.asked += 1; }
                    let what = Miner::mission_text(&c.state(), &m);
                    let belt = r.get("mission").and_then(|x| x.get("beltName")).and_then(Val::as_str).unwrap_or(&m.belt).to_string();
                    self.say(format!("Взял задание у агента «{}» ({}-й уровень, «{}»): {what}, пояс «{belt}»; награда — {}", a.name, a.level, clan.name, clan.money_text(m.reward)));
                    return self.wait(c, |s| s.mission().is_some(), self.game(10.0)).await;
                }
                Err(e) if e.is(err::MISSION) => self.say(format!("Агент «{}» не дал задания: {}", a.name, e.message)),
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
            if s.station_key() != Some(k.station.as_str()) { return Ok(()); }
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

    async fn warp_to_belt(&mut self, c: &Client, goal: Option<&Goal>) -> Result<(), Stop> {
        let (belt, d) = { let s = c.state(); let b = self.choose_belt(&s, goal)?; let d = s.distance_to(&b); (b, d) };
        self.say(format!("Варп к поясу «{}» ({}), до него {:.0} км", belt.name, belt.key, d / 1000.0));
        if let Err(e) = c.call("Ship", "warpTo", val!({ "target": belt.id })).await {
            if e.is(err::TOO_CLOSE) {
                self.say("Пояс рядом, но камней в обзоре нет — беру другой пояс");
                self.found_empty(&belt.key, goal.map(|g| g.ore.as_str()));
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
            Some(g) => self.say(format!("Вышел из варпа у «{}»; астероидов в обзоре: {n}, с рудой «{}»: {of}", belt.name, c.state().type_name(&g.ore))),
            None => self.say(format!("Вышел из варпа у «{}»; астероидов в обзоре: {n}", belt.name)),
        }
        if of == 0 { self.found_empty(&belt.key, goal.map(|g| g.ore.as_str())); }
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
            self.wait(c, move |s| d2(s).is_none_or(|d| d <= want), self.game(120.0)).await?;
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
        let (st, ore) = { let s = c.state(); (s.celestial(to), Miner::ore_units(&s)) };
        let Some(st) = st else { return Err(CallError::own(err::NO_TARGET, "", format!("Не нашёл станцию {to}")).into()) };
        self.say(format!("{why} — лечу на «{}»", st.name));
        // (docked at another: out first)
        let here = c.state().station().map(|s| s.id);
        if let Some(id) = here {
            c.call(id, "undock", Val::map()).await?;
            self.wait(c, State::in_space, self.game(30.0)).await?;
            self.summary.undocked += 1;
        }
        let on: Vec<u32> = c.state().modules().iter().filter(|m| m.flag("active") && !m.flag("stopping")).map(|m| m.id).collect();
        for m in on { c.call(m, "deactivate", Val::map()).await?; }
        c.call("Ship", "dock", val!({ "station": st.id })).await?;
        self.wait(c, State::docked, self.game(600.0)).await?;
        self.summary.docked += 1;
        if ore > 0 { self.summary.trips += 1; }
        self.say(format!("Причалил: «{}»", c.state().station().map(|s| s.str("name").to_string()).unwrap_or_default()));
        Ok(())
    }

    // A raid: to the station it unloads at (the mission's clan's, else home) at once — the pirates leave a ship that
    // warped off. Held by a scrambler: no warp — it waits till the scrambler is off (its pirate gone or killed), then asks
    // again; the ship lost, its pilot wakes docked at home. Docked: a wait of hide, then the work goes on.
    async fn flee(&mut self, c: &Client, home: &str, why: &str) -> Result<(), Stop> {
        self.summary.raids += 1;
        // (what came of it counted from the raid's notice: the ship may be lost before the miner could answer)
        let from = {
            let s = c.state();
            s.notices.iter().rev().find(|n| n.seq > self.raid_seen && RAIDS.contains(&n.key.as_str())).map(|n| n.seq - 1).unwrap_or(s.notice_seq)
        };
        self.raid_seen = c.state().notice_seq;
        let to = self.goal(&c.state(), home).map(|g| g.station).unwrap_or_else(|| home.to_string());
        let Some(st) = c.state().celestial(&to) else { return Err(CallError::own(err::NO_TARGET, "", format!("Не нашёл станцию {to}")).into()) };
        self.say(format!("Налёт: {why} — ухожу на «{}»", st.name));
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
            if !c.state().warping() {
                if let Err(e) = c.call("Ship", "dock", val!({ "station": st.id })).await {
                    if e.is(code::DISCONNECTED) { return Err(e.into()); }
                    self.say(format!("Не ухожу: {}", e.message));
                }
            }
            // the warp begun (then docked), docked, or held — else the dock asked again
            if !self.wait_up_to(c, |s| s.docked() || s.warping() || s.held_by().is_some(), self.game(60.0)).await? { continue; }
            if c.state().warping() { self.wait_as(c, State::docked, self.game(600.0)).await?; }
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
            if !self.pause(hide).await { return Err(Stop::Done(STOPPED)); }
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
                        _ => {}
                    }
                } else if c.state().drills().is_empty() {
                    self.no_tools(c, "на корабле нет буров").await?;
                    continue;
                }
                self.save_for_token(c).await?;
                if self.fighting(&c.state()) { return Ok(()); }
                // the next purchase wants a clan's money the pilot lacks: its agents are the ones to work for
                let earn = { let s = c.state(); if s.mission().is_some() || !self.o.missions || !self.o.grow { None } else { self.earn_at(&s) } };
                if let Some((station, why)) = earn {
                    if c.state().station_key() != Some(station.as_str()) { self.go_home(c, &station, why).await?; continue; }
                }
                if self.o.missions { self.take_mission(c).await?; }
                self.take_stock(&c.state());
                if self.resting {
                    let rest = self.game(self.o.rest.as_secs_f64()).min(self.left());
                    self.say(format!("Жду на станции {} с, пока отрастут камни", secs_text(rest)));
                    if !self.pause(rest).await { return Err(Stop::Done(STOPPED)); }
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
                let none = { let s = c.state(); self.o.belt.is_none() && !s.content("belt").is_empty() && s.belts_with(&g.ore).is_empty() };
                if none {
                    let name = c.state().type_name(&g.ore);
                    self.drop_mission(c, &format!("Руды «{name}» нет ни в одном поясе")).await?;
                    continue;
                }
            }
            let enough = goal.as_ref().is_some_and(|g| State::units(c.state().cargo(), &g.ore) >= g.need);
            let to = goal.as_ref().map(|g| g.station.clone()).unwrap_or_else(|| home.to_string());
            if c.state().cargo_fill() >= self.o.full || enough {
                let why = Miner::home_why(&c.state(), goal.as_ref().filter(|_| enough));
                self.go_home(c, &to, why).await?;
                continue;
            }
            let (rock, n) = self.choose_rock(&c.state(), goal.as_ref().map(|g| g.ore.as_str()));
            match rock {
                Some(r) if self.o.claims.take(r.id, self.n) => self.mine_rock(c, r, goal.as_ref()).await?,
                // (taken by another miner of the fleet between the look and the take: look again)
                Some(_) => {}
                None => {
                    if n > 0 {
                        let here = Miner::belt_here(&c.state());
                        self.say(format!("Все камни в обзоре заняты ({n} шт.) — беру другой пояс"));
                        if let Some(b) = here { self.found_empty(&b.key, goal.as_ref().map(|g| g.ore.as_str())); }
                    }
                    // nothing for it in any belt it may mine: home, and a wait there (rest) before it looks anew
                    let nowhere = self.nowhere(&c.state(), goal.as_ref());
                    match nowhere {
                        Some(why) => { self.resting = true; self.go_home(c, &to, why).await? }
                        None => self.warp_to_belt(c, goal.as_ref()).await?,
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
        if self.home.is_none() { self.home = c.state().home_station().map(|h| h.key); }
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
                    if !self.pause(self.game(2.0)).await { return Err(Stop::Done(STOPPED)); }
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
            let c = match Client::connect_with(&self.o.url, Options { lang: self.o.lang.clone(), ..Options::default() }).await {
                Ok(c) => c,
                Err(e) if e.is(code::VERSION) => { self.say(format!("Ошибка: {e}")); self.summary.reason = e.code; code = 1; break; }
                Err(e) => {
                    if self.left().is_zero() { self.summary.reason = "время вышло".into(); break; }
                    self.summary.reconnects += 1;
                    self.say(format!("Нет связи: {e} — переподключаюсь через {backoff} с"));
                    self.pause(secs(backoff).min(self.left())).await;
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
                    self.pause(secs(1.0)).await;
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
