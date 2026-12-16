// The miner: an example bot for «Луч» on ray-client alone. Undock, warp to a belt, take the nearest asteroid nobody
// drills (another ship's drill on it, or a miner of the same fleet that took it — Claims), keep at 0.7 of the drill's range
// from it (not up close: the bodies collide), lock it, switch every drill on; the cargo nearly full — home to the station,
// the ore into its hangar; and again. Every rock in sight taken — another belt. Every step is logged in Russian. Its own connection; a connection lost — connects anew with a growing pause (1 → 30 s); the pilot
// waits for it in the game 2 minutes.
//
//   let mut m = Miner::new(MinerOptions { url, key, pilot: Some("Стриж-137".into()), ..Default::default() });
//   let stop = m.stopper();                      // from another task: stop.stop() — the miner ends at once, «остановлен»
//   let (code, summary) = m.run().await;
use ray_client::protocol::err;
use ray_client::{code, secs, val, CallError, Client, Options, State, Thing};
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
}
impl Default for MinerOptions {
    fn default() -> MinerOptions { MinerOptions { url: "ws://127.0.0.1:8771/ws".into(), key: String::new(), pilot: None, belt: None, full: 0.95, once: false, max: None, lang: None, keep: KEEP, claims: Claims::default() } }
}

/// the share of the drill's range a miner keeps from its rock
pub const KEEP: f64 = 0.7;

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
}
impl From<CallError> for Stop { fn from(e: CallError) -> Stop { Stop::Err(e) } }

fn now_s() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("{:02}:{:02}:{:02}", t / 3600 % 24, t / 60 % 60, t % 60)
}

pub struct Miner {
    pub o: MinerOptions,
    pub summary: Summary,
    pub log: Box<dyn Fn(&str) + Send + Sync>,
    deadline: Option<Instant>,
    empty_belts: HashSet<String>,
    home: Option<String>,
    // the game's notices logged so far
    seen: u64,
    stop: Arc<watch::Sender<bool>>,
    // this miner among the ones that share Claims
    n: u64,
}

impl Miner {
    pub fn new(o: MinerOptions) -> Miner {
        let deadline = o.max.map(|d| Instant::now() + d);
        let o = MinerOptions { full: o.full.clamp(0.05, 1.0), keep: o.keep.clamp(0.2, 0.9), ..o };
        let n = MINERS.fetch_add(1, Ordering::Relaxed);
        Miner { o, summary: Summary::default(), log: Box::new(|m| println!("{} {m}", now_s())), deadline, empty_belts: HashSet::new(), home: None, seen: 0, stop: Arc::new(watch::channel(false).0), n }
    }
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
    fn left(&self) -> Duration { self.deadline.map(|d| d.saturating_duration_since(Instant::now())).unwrap_or(Duration::MAX) }

    // wait for a condition, no longer than the miner has left
    async fn wait(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<(), Stop> {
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

    fn ore_units(s: &State) -> i64 { State::items(s.cargo()).iter().filter(|(_, ty, _)| s.type_of(ty).and_then(|t| t.get("cat")).and_then(Val::as_str) == Some("ore")).map(|i| i.2).sum() }
    fn warp_min(s: &State) -> f64 { s.setting("rules").and_then(|r| r.get("warpMin")).and_then(Val::as_f64).unwrap_or(150_000.0) }

    fn choose_belt(&mut self, s: &State) -> Result<Thing, CallError> {
        let belts: Vec<Thing> = s.things().into_iter().filter(|t| t.kind == "belt").collect();
        if belts.is_empty() { return Err(CallError::own(err::NO_TARGET, "", "В системе нет поясов астероидов")); }
        if let Some(b) = &self.o.belt {
            let q = b.to_lowercase();
            return belts.iter().find(|x| &x.key == b || x.name.to_lowercase() == q).cloned().ok_or_else(|| CallError::own(err::NO_TARGET, "", format!("Нет пояса «{b}»")));
        }
        let mut fresh: Vec<Thing> = belts.iter().filter(|b| !self.empty_belts.contains(&b.key)).cloned().collect();
        if fresh.is_empty() { self.empty_belts.clear(); fresh = belts; }
        fresh.sort_by(|a, b| s.distance_to(a).total_cmp(&s.distance_to(b)));
        Ok(fresh.remove(0))
    }

    /// The rock to drill: the nearest with ore that no other ship drills and no other miner of the fleet took. None and
    /// how many rocks with ore are in sight (all of them taken — another belt).
    pub fn choose_rock(&self, s: &State) -> (Option<Thing>, usize) {
        let (drilled, taken) = (s.drilled_by_others(), self.o.claims.others(self.n));
        let ore: Vec<Thing> = s.asteroids().into_iter().filter(|a| a.qty > 0).collect();
        let n = ore.len();
        (ore.into_iter().find(|a| !drilled.contains(&a.id) && !taken.contains(&a.id)), n)
    }
    // the belt the ship is at: the nearest
    fn belt_here(s: &State) -> Option<Thing> { s.things().into_iter().filter(|t| t.kind == "belt").min_by(|a, b| s.distance_to(a).total_cmp(&s.distance_to(b))) }

    async fn warp_to_belt(&mut self, c: &Client) -> Result<(), Stop> {
        let (belt, d) = { let s = c.state(); let b = self.choose_belt(&s)?; let d = s.distance_to(&b); (b, d) };
        self.say(format!("Варп к поясу «{}» ({}), до него {:.0} км", belt.name, belt.key, d / 1000.0));
        if let Err(e) = c.call("Ship", "warpTo", val!({ "target": belt.id })).await {
            if e.is(err::TOO_CLOSE) {
                self.say("Пояс рядом, но камней в обзоре нет — беру другой пояс");
                self.empty_belts.insert(belt.key);
                return Ok(());
            }
            return Err(e.into());
        }
        self.wait(c, State::warping, secs(60.0)).await?;
        self.summary.warps += 1;
        self.say("Варп начался");
        self.wait(c, |s| s.me().is_some() && !s.warping(), secs(300.0)).await?;
        let n = c.state().asteroids().len();
        self.say(format!("Вышел из варпа у «{}»; астероидов в обзоре: {n}", belt.name));
        if n == 0 { self.empty_belts.insert(belt.key); }
        Ok(())
    }

    async fn mine_rock(&mut self, c: &Client, rock: Thing) -> Result<(), Stop> {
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
            self.wait(c, State::warping, secs(60.0)).await?;
            self.wait(c, |s| s.me().is_some() && !s.warping(), secs(300.0)).await?;
        }
        // kept at its distance from the rock (closer — backs off): not up close, the bodies collide
        let d = dist(&c.state()).unwrap_or(f64::INFINITY);
        self.say(format!("Держусь в {:.1} км от камня (бур берёт {:.1} км), сейчас {:.1} км", keep / 1000.0, range / 1000.0, d / 1000.0));
        c.call("Ship", "keepAtRange", val!({ "target": rock.id, "range": keep.round() })).await?;
        if d > want {
            let d2 = dist.clone();
            self.wait(c, move |s| d2(s).is_none_or(|d| d <= want), secs(120.0)).await?;
            if dist(&c.state()).is_none() { self.say("Астероид пропал из обзора"); return Ok(()); }
        }
        if !c.state().is_locked(rock.id) {
            self.say("Захватываю цель");
            if let Err(e) = c.call("Ship", "lock", val!({ "target": rock.id })).await {
                if !e.is(err::TOO_MANY_TARGETS) { return Err(e.into()); }
                let others: Vec<u32> = c.state().targets().iter().map(|t| t.0).filter(|&t| t != rock.id).collect();
                for t in others { c.call("Ship", "unlock", val!({ "target": t })).await?; }
                self.wait(c, |s| s.targets().is_empty(), secs(10.0)).await?;
                c.call("Ship", "lock", val!({ "target": rock.id })).await?;
            }
            let id = rock.id;
            let key = rock.key.clone();
            self.wait(c, move |s| s.is_locked(id) || s.thing(&key).is_none(), secs(15.0)).await?;
            if !c.state().is_locked(rock.id) { self.say("Захват сорвался — астероид пропал"); return Ok(()); }
            self.summary.locked += 1;
            self.say("Цель захвачена");
        }
        let start: Vec<u32> = c.state().drills().iter().filter(|m| !m.flag("active") || m.flag("stopping")).map(|m| m.id).collect();
        for &m in &start { c.call(m, "activate", val!({ "target": rock.id })).await?; }
        let id = rock.id as i64;
        let on = move |s: &State| s.drills().iter().filter(|m| m.flag("active") && !m.flag("stopping") && m.int("target") == Some(id)).count();
        let n = start.len();
        let _ = self.wait(c, move |s| on(s) >= n, secs(5.0)).await;
        self.say(format!("Буры работают: {} шт. по «{}»", on(&c.state()), rock.name));
        // dig till the cargo has its share, the rock is gone or the drills stop by themselves
        let (full, key) = (self.o.full, rock.key.clone());
        self.wait(c, move |s| s.cargo_fill() >= full || s.thing(&key).is_none() || s.drills().iter().all(|m| !m.flag("active")), secs(900.0)).await?;
        let s = c.state();
        self.say(format!("Трюм: {:.1} м³ из {:.1} м³ ({:.0} %)", s.volume_of(s.cargo()), s.cargo_capacity(), s.cargo_fill() * 100.0));
        Ok(())
    }

    async fn go_home(&mut self, c: &Client, home: &str) -> Result<(), Stop> {
        let (fill, st) = { let s = c.state(); (s.cargo_fill(), s.celestial(home)) };
        let Some(st) = st else { return Err(CallError::own(err::NO_TARGET, "", "Не нашёл домашнюю станцию").into()) };
        self.say(format!("Трюм заполнен на {:.0} % — лечу домой, на «{}»", fill * 100.0, st.name));
        let on: Vec<u32> = c.state().modules().iter().filter(|m| m.flag("active") && !m.flag("stopping")).map(|m| m.id).collect();
        for m in on { c.call(m, "deactivate", Val::map()).await?; }
        c.call("Ship", "dock", val!({ "station": st.id })).await?;
        self.wait(c, State::docked, secs(600.0)).await?;
        self.summary.docked += 1;
        self.summary.trips += 1;
        self.say(format!("Причалил: «{}»", c.state().station().map(|s| s.str("name").to_string()).unwrap_or_default()));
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
            for n in c.state().notices.iter().filter(|n| n.seq > self.seen) { (self.log)(&format!("Игра: {}", n.text)); }
            self.seen = c.state().notice_seq;
            if c.state().docked() {
                self.unload(c).await?;
                ore = Miner::ore_units(&c.state());
                if self.o.once && self.summary.trips > 0 { return Err(Stop::Done("рейс сделан")); }
                let st = c.state().station().map(|s| (s.id, s.str("name").to_string()));
                let Some((st, name)) = st else { continue };
                self.say(format!("Отстыковываюсь от «{name}»"));
                c.call(st, "undock", Val::map()).await?;
                self.wait(c, State::in_space, secs(30.0)).await?;
                self.summary.undocked += 1;
                self.say("В космосе");
                continue;
            }
            // (the ship in what the pilot knows: the view came — the rocks around it too)
            self.wait(c, State::in_space, secs(15.0)).await?;
            if c.state().warping() {
                self.say("Корабль в варпе — жду выхода");
                self.wait(c, |s| s.me().is_some() && !s.warping(), secs(300.0)).await?;
                continue;
            }
            if c.state().cargo_fill() >= self.o.full { self.go_home(c, home).await?; continue; }
            let (rock, n) = self.choose_rock(&c.state());
            match rock {
                Some(r) if self.o.claims.take(r.id, self.n) => self.mine_rock(c, r).await?,
                // (taken by another miner of the fleet between the look and the take: look again)
                Some(_) => {}
                None => {
                    if n > 0 {
                        let here = Miner::belt_here(&c.state());
                        self.say(format!("Все камни в обзоре заняты ({n} шт.) — беру другой пояс"));
                        if let Some(b) = here { self.empty_belts.insert(b.key); }
                    }
                    self.warp_to_belt(c).await?
                }
            }
        }
    }

    async fn session(&mut self, c: &Client) -> Result<(), Stop> {
        let r = c.login_key(&self.o.key, None).await?;
        let names: Vec<String> = c.state().pilots().iter().filter_map(|p| p.get("name").and_then(Val::as_str).map(str::to_string)).collect();
        self.say(format!("Вошёл по ключу «{}»; пилоты аккаунта: {}", r.get("account").and_then(|a| a.get("bot")).and_then(Val::as_str).unwrap_or("?"), names.join(", ")));
        let p = c.enter(self.o.pilot.as_deref()).await?;
        self.summary.pilot = p.get("name").and_then(Val::as_str).unwrap_or("").to_string();
        if self.home.is_none() { self.home = c.state().home_station().map(|h| h.key); }
        let Some(home) = self.home.clone() else { return Err(CallError::own(err::NO_TARGET, "", "Не нашёл домашнюю станцию").into()) };
        self.say(format!("Пилот «{}», {}; дом — {home}", self.summary.pilot, if c.state().docked() { "на станции" } else { "в космосе" }));
        let mut errors = 0;
        loop {
            match self.mine_loop(c, &home).await {
                Err(Stop::Err(e)) if !e.is(code::DISCONNECTED) && !FATAL.contains(&e.code.as_str()) && errors < 20 => {
                    errors += 1;
                    self.say(format!("Помеха: {} — начинаю шаг заново", e));
                    if !self.pause(secs(2.0)).await { return Err(Stop::Done(STOPPED)); }
                }
                r => return r,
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
        self.say(format!("Шахтёр запущен: {}{}; домой при трюме {:.0} %", self.o.url, if self.o.once { ", один рейс" } else { "" }, self.o.full * 100.0));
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
        self.say(format!("Итог: вылетов {}, варпов {}, захватов {}, добыто {} ед. руды, причаливаний {}, выгружено {} ед.; полёт сверен с сервером {} раз, расхождений {}{}",
            s.undocked, s.warps, s.locked, s.mined, s.docked, s.unloaded, s.sums, s.lost, if s.reason.is_empty() { String::new() } else { format!(" — {}", s.reason) }));
        (code, self.summary.clone())
    }
}
