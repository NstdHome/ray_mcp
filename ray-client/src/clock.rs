// The time a bot lives by. In the game it is the clock on the wall. In the sandbox (an address /lab/<task>, PROTOCOL.md →
// «Песочница») the world may wait for the bot instead — `turns=1` in the address: the world goes on only as far as the
// bot has let it (Ping n — «on to tick n», Pong n — «here»), so the bot's thinking costs it nothing and the same bot meets
// the same world every time. The client does this by itself: every wait of it (Client::wait, until, sleep) lets the world
// go tick by tick; a bot that waits by them, and reads the time from its clock (Clock::now), works in both the same way.
use ray_proto::motion::TICK;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

#[derive(Clone, Debug)]
pub struct Clock {
    // the wall's: the game's seconds at a moment, and how many more a second
    wall: Arc<Mutex<(Instant, f64, f64)>>,
    /// ticks in a turn; 0 — no turns
    turns: u64,
    // the last tick the world is known to have come to
    tick: Arc<AtomicU64>,
    gate: Option<Gate>,
}
impl Default for Clock {
    fn default() -> Clock { Clock::wall(1.0) }
}
impl Clock {
    /// the wall's, the world going `pace` times faster (1 — the game)
    pub fn wall(pace: f64) -> Clock { Clock { wall: Arc::new(Mutex::new((Instant::now(), 0.0, pace.clamp(1e-3, 1e4)))), turns: 0, tick: Arc::default(), gate: None } }
    /// the world's: it waits for the bot, going so many ticks a turn
    pub fn turns(n: u64) -> Clock { Clock { turns: n.max(1), ..Clock::wall(1.0) } }
    /// as the address says: turns=N of a sandbox's, else the wall's at the pace given (a sandbox tells its own: HELLO)
    pub fn of(url: &str, pace: f64) -> Clock {
        match param(url, "turns").and_then(|n| n.parse::<u64>().ok()) {
            Some(n) if n > 0 && in_lab(url) => Clock::turns(n),
            _ => Clock::wall(pace),
        }
    }
    /// the same clock going no further than its keeper allows
    pub fn with_gate(self, g: Gate) -> Clock { Clock { gate: Some(g), ..self } }
    /// another bot's of the same world: the same time on the wall, its own place in the world's
    pub fn fork(&self) -> Clock { Clock { tick: Arc::new(AtomicU64::new(self.tick())), ..self.clone() } }
    pub fn takes_turns(&self) -> bool { self.turns > 0 }
    pub fn pace(&self) -> f64 { self.wall.lock().unwrap().2 }
    pub(crate) fn set_pace(&self, p: f64) {
        let mut w = self.wall.lock().unwrap();
        *w = (Instant::now(), w.1 + w.0.elapsed().as_secs_f64() * w.2, p.clamp(1e-3, 1e4));
    }
    /// the game's seconds: the world's own (turns) or since the clock was made
    pub fn now(&self) -> f64 { if self.turns > 0 { return self.tick() as f64 * TICK; } let w = self.wall.lock().unwrap(); w.1 + w.0.elapsed().as_secs_f64() * w.2 }
    /// so many of the game's seconds as a wait takes them (Client::wait): the wall's time at the pace; the world's in turns
    pub fn wait_for(&self, s: f64) -> Duration { Duration::try_from_secs_f64(s.max(0.0) / self.pace()).unwrap_or(Duration::MAX) }

    /// something its keeper is to look at: the gate shut where the world is
    pub fn halt(&self) { if let Some(g) = &self.gate { g.halt(); } }

    pub(crate) fn step(&self) -> u64 { self.turns }
    pub(crate) fn tick(&self) -> u64 { self.tick.load(Ordering::Relaxed) }
    pub(crate) fn came(&self, tick: u64) {
        self.tick.fetch_max(tick, Ordering::Relaxed);
        if let Some(g) = &self.gate { g.seen.fetch_max(tick, Ordering::Relaxed); }
    }
    /// a tick as far as the gate lets now (waits till it lets any further than where the world is)
    pub(crate) async fn allowed(&self, tick: u64) -> u64 {
        let Some(g) = &self.gate else { return tick };
        let here = self.tick();
        let mut open = g.till.subscribe();
        let till = open.wait_for(|t| *t > here).await.map(|t| *t).unwrap_or(tick);
        tick.min(till)
    }
}

/// Who holds the world for several bots at once (a commander: ray-miner crew.rs): their clocks go no further than it lets.
#[derive(Clone, Debug)]
pub struct Gate {
    till: Arc<watch::Sender<u64>>,
    seen: Arc<AtomicU64>,
    halted: Arc<AtomicBool>,
}
impl Default for Gate {
    fn default() -> Gate { Gate { till: Arc::new(watch::channel(0).0), seen: Arc::default(), halted: Arc::default() } }
}
impl Gate {
    /// the game's seconds the bots have come to
    pub fn now(&self) -> f64 { self.seen.load(Ordering::Relaxed) as f64 * TICK }
    /// on till this second of the world (INFINITY — as they like, whatever happens)
    pub fn open(&self, till: f64) {
        self.halted.store(false, Ordering::Relaxed);
        self.till.send_replace((till / TICK).ceil().max(0.0) as u64);
    }
    /// no further than where they are
    pub fn shut(&self) { self.till.send_replace(self.seen.load(Ordering::Relaxed)); }
    pub fn is_open(&self) -> bool { *self.till.borrow() > self.seen.load(Ordering::Relaxed) }
    // a bot's: something to look at
    fn halt(&self) {
        if *self.till.borrow() == u64::MAX { return; }
        self.halted.store(true, Ordering::Relaxed);
        self.shut();
    }
    /// a bot shut it since it was opened (Clock::halt)
    pub fn halted(&self) -> bool { self.halted.load(Ordering::Relaxed) }
}

/// the sandbox's key: the same for everybody
pub const LAB_KEY: &str = "ray_sandbox";
/// The key an address is entered with: the sandbox's own for the sandbox — a pilot's real key is never sent there —, else
/// the one given.
pub fn key_for(url: &str, given: Option<String>) -> Option<String> { if in_lab(url) { Some(LAB_KEY.into()) } else { given } }
/// an address of the sandbox: …/lab/<task>
pub fn in_lab(url: &str) -> bool { url.split(['?', '#']).next().unwrap_or("").contains("/lab/") }
/// The sandbox's address with a `run` word (made up if it has none): every connection with the word comes to the same
/// world — a bot after a break, a fleet's pilots, a commander's. Any other address as it is.
pub fn run_url(url: &str) -> String {
    if !in_lab(url) || param(url, "run").is_some() { return url.to_string(); }
    use std::hash::{BuildHasher, Hasher};
    let word = std::collections::hash_map::RandomState::new().build_hasher().finish();
    ray_proto::protocol::with_param(url, "run", &format!("{:08x}", word as u32))
}
fn param<'a>(url: &'a str, k: &str) -> Option<&'a str> {
    let q = url.split_once('?')?.1.split('#').next()?;
    q.split('&').filter_map(|kv| kv.split_once('=')).find(|(n, v)| *n == k && !v.is_empty()).map(|x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_clock_is_the_walls_or_the_worlds_by_the_address() {
        assert!(!Clock::of("ws://h/ws?turns=1", 1.0).takes_turns(), "the game does not wait");
        let c = Clock::of("ws://h/lab/haul?name=a&turns=5", 1.0);
        assert!(c.takes_turns() && c.step() == 5);
        let w = Clock::of("ws://h/lab/haul", 1.0);
        w.set_pace(40.0);
        assert!(w.pace() == 40.0 && w.now() < 1.0 && !w.takes_turns());
        assert_eq!(c.now(), 0.0);
        c.came(90);
        c.came(80);
        assert_eq!(c.now(), 90.0 * TICK);
        assert_eq!(c.wait_for(60.0), Duration::from_secs(60));
        assert_eq!(Clock::wall(50.0).wait_for(100.0), Duration::from_secs(2));
        // a gate: no further than it lets, for every clock with it
        let g = Gate::default();
        let c = c.with_gate(g.clone());
        c.came(100);
        g.open(120.0 * TICK);
        assert_eq!((c.allowed(101).await, c.allowed(500).await, g.is_open()), (101, 120, true));
        assert!(!g.halted());
        c.halt();
        assert!(g.halted() && !g.is_open() && tokio::time::timeout(Duration::from_millis(20), c.allowed(101)).await.is_err());
    }
    #[test]
    fn a_runs_word_is_made_once_and_only_for_the_sandbox() {
        assert_eq!(run_url("wss://h/ws"), "wss://h/ws");
        assert_eq!(run_url("wss://h/lab/haul?run=x&name=a"), "wss://h/lab/haul?run=x&name=a");
        let a = run_url("wss://h/lab/haul?name=a");
        assert!(a.starts_with("wss://h/lab/haul?name=a&run=") && a != run_url("wss://h/lab/haul?name=a"));
        assert!(run_url("wss://h/lab/haul").contains("/lab/haul?run="));
    }
}
