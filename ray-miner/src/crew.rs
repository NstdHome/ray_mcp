// An account's pilots under one command: whoever commands them — an AI by the MCP server's tools, a program — says rarely
// and largely what each pilot is to do (Goal: grow to a barge, mine, fight, save for a training's token), and a bot (Miner)
// of its own flies the pilot every second toward it; now and then the commander asks what came of it (report). What the
// API key may do is the player's to say, and the game's server holds every bot to it (Rights): a refusal is in the
// report, in the server's words.
//
//   let crew = Crew::new(CrewOptions { url, key, ..Default::default() });
//   crew.order("Сокол-101", Goal::Barge, None).await?;            // a name, an id or «все»
//   println!("{}", crew.report(Duration::ZERO).await?);
//
// One connection watches the account (no pilot entered): the pilots, who learns, the key's rights; the training's places
// nobody learns on go to the ordered pilots that wait. The bots live as long as the crew: leave() stops them and sends
// their ships home.
use crate::{Claims, Live, Miner, MinerOptions, Stopper, Summary, Work};
use ray_client::protocol::err;
use ray_client::{code, run_url, secs, val, CallError, Client, Clock, Gate, Options, State};
use ray_proto::motion::TICK;
use ray_proto::Val;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;

/// where a bot's lines go: the pilot's name, the line
pub type Log = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Clone)]
pub struct CrewOptions {
    pub url: String,
    pub key: String,
    pub lang: Option<String>,
    /// the world's pace (MinerOptions.pace)
    pub pace: f64,
    pub log: Log,
}
impl Default for CrewOptions {
    fn default() -> CrewOptions { CrewOptions { url: MinerOptions::default().url, key: String::new(), lang: None, pace: 1.0, log: Arc::new(|_, _| {}) } }
}

/// What a pilot is to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    /// mine for the agents and grow to a barge (books, skills, the ship, its drills); then mine in it
    Barge,
    /// mine for the agents; buy nothing
    Mine,
    /// grow a fighter's ship and take the agents' combat missions
    Fight,
    /// mine for the agents; the money — into the account's saving for a training's token
    Token,
}
impl Goal {
    pub const ALL: [Goal; 4] = [Goal::Barge, Goal::Mine, Goal::Fight, Goal::Token];
    /// its word in a command
    pub fn id(self) -> &'static str { match self { Goal::Barge => "barge", Goal::Mine => "mine", Goal::Fight => "fight", Goal::Token => "token" } }
    pub fn of(s: &str) -> Option<Goal> { Goal::ALL.into_iter().find(|g| g.id() == s) }
    pub fn name(self) -> &'static str {
        match self {
            Goal::Barge => "вырастить до баржи",
            Goal::Mine => "копать по заданиям",
            Goal::Fight => "бой по заданиям",
            Goal::Token => "копить на жетон обучения",
        }
    }
}

// an ordered pilot: its bot, and what the commander was told of it
struct Hand {
    name: String,
    goal: Goal,
    belt: Option<String>,
    stop: Stopper,
    live: Arc<Mutex<Live>>,
    task: Option<JoinHandle<(i32, Summary)>>,
    // the bot ended by itself: why
    ended: Option<String>,
    // at the last report: the counts, the news' number, the money
    told: Summary,
    news: u64,
    money: Vec<(String, i64, String)>,
}

/// A pilot's order, to be kept and given again (orders).
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub pilot: String,
    pub goal: Goal,
    pub belt: Option<String>,
}

pub struct Crew {
    o: CrewOptions,
    hands: Mutex<BTreeMap<String, Hand>>,
    account: tokio::sync::Mutex<Option<Client>>,
    claims: Claims,
    // the time its bots live by (each has a fork of it); where the world waits for them (a sandbox, turns=1) they go no
    // further than the gate lets: the world stands while the commander thinks, and goes while it waits for a report
    clock: Clock,
    gate: Gate,
    told_at: Mutex<f64>,
    // the sandbox's run came to its end: its last words
    over: Mutex<Option<String>>,
}

fn own(code: &str, m: impl Into<String>) -> CallError { CallError::own(code, "", m) }
fn word(v: &Val, k: &str) -> String { v.get(k).and_then(Val::as_str).unwrap_or("").to_string() }
/// 1 задание, 2 задания, 5 заданий
fn plural(n: i64, one: &str, few: &str, many: &str) -> String {
    let (a, b) = (n.abs() % 100, n.abs() % 10);
    format!("{n} {}", if (11..20).contains(&a) { many } else if b == 1 { one } else if (2..=4).contains(&b) { few } else { many })
}
/// so many seconds of the game in words: «40 с», «12 мин», «3 ч 5 мин»
fn span(s: f64) -> String {
    let m = (s / 60.0).round() as i64;
    if s < 60.0 { format!("{} с", s.round()) } else if m < 60 { format!("{m} мин") } else if m % 60 == 0 { format!("{} ч", m / 60) } else { format!("{} ч {} мин", m / 60, m % 60) }
}
/// what the key may do, in words
pub fn rights_text(s: &State) -> String {
    let Some(r) = s.rights() else { return "Права ключа: всё, без пределов.".into() };
    let yes = |b: bool| if b { "можно" } else { "нельзя" };
    let day = match r.day { Some(d) => format!("не больше {d} денег кланов в день на всех пилотов, сегодня потрачено {}", r.spent), None => format!("траты в день не ограничены, сегодня потрачено {}", r.spent) };
    let safe = match r.safe { Some(x) => format!("летать — где безопасность не ниже {}", x.to_string().replace('.', ",")), None => "летать — везде".into() };
    format!("Права ключа (ставит игрок): покупать — {}, платить за жетон обучения — {}; {day}; {safe}.", yes(r.buy), yes(r.token))
}

// what was done between two looks at a bot's counts
fn done_text(a: &Summary, b: &Summary) -> String {
    let mut t = Vec::new();
    let d = |x: u32, y: u32| (y.saturating_sub(x)) as i64;
    let handed = d(a.handed, b.handed);
    if handed > 0 { t.push(format!("сдано {}, заплатили {}", plural(handed, "задание", "задания", "заданий"), b.paid - a.paid)); }
    if b.unloaded > a.unloaded { t.push(format!("привезено руды {} ед. за {}", b.unloaded - a.unloaded, plural(d(a.trips, b.trips), "рейс", "рейса", "рейсов"))); }
    if d(a.kills, b.kills) > 0 { t.push(format!("сбито пиратов {}", d(a.kills, b.kills))); }
    if d(a.raids, b.raids) > 0 { t.push(format!("налётов {}, ушёл {}", d(a.raids, b.raids), d(a.fled, b.fled))); }
    if d(a.ships_lost, b.ships_lost) > 0 { t.push(format!("потеряно кораблей {}", d(a.ships_lost, b.ships_lost))); }
    if d(a.bought, b.bought) > 0 { t.push(format!("покупок {}", d(a.bought, b.bought))); }
    if b.saved > a.saved { t.push(format!("на жетон внесено {}", b.saved - a.saved)); }
    if d(a.rests, b.rests) > 0 { t.push(format!("ждал, пока отрастут камни, {}", plural(d(a.rests, b.rests), "раз", "раза", "раз"))); }
    if t.is_empty() { "пока ничего не сдал".into() } else { t.join("; ") }
}

impl Crew {
    pub fn new(o: CrewOptions) -> Crew {
        // (a sandbox's run: all of its connections come to one world)
        let o = CrewOptions { url: run_url(&o.url), ..o };
        let gate = Gate::default();
        let clock = Clock::of(&o.url, o.pace).with_gate(gate.clone());
        Crew { o, hands: Mutex::default(), account: Default::default(), claims: Claims::default(), told_at: Mutex::new(clock.now()), clock, gate, over: Mutex::default() }
    }
    /// the world waits for the commander (a sandbox, turns=1): it goes on only while a report is waited for
    pub fn holds_world(&self) -> bool { self.clock.takes_turns() }
    /// the world's gate: a ship flown by hand beside the bots opens it for its own waits
    pub fn gate(&self) -> &Gate { &self.gate }
    // the game's seconds
    fn now(&self) -> f64 { if self.holds_world() { self.gate.now() } else { self.clock.now() } }

    // a connection signed in by the key, no pilot entered
    async fn sign_in(&self) -> Result<Client, CallError> {
        // (a sandbox's run is over: coming again would begin another)
        if let Some(w) = self.over() { return Err(own("lab_over", w)); }
        if self.o.key.is_empty() { return Err(own(err::BAD_KEY, "Нет ключа API: он делается в игре — Профиль → Ключи API")); }
        let c = Client::connect_with(&self.o.url, Options { lang: self.o.lang.clone(), clock: Some(self.clock.fork()), ..Options::default() }).await?;
        if let Err(e) = c.login_key(&self.o.key, None).await { c.close(); return Err(e); }
        Ok(c)
    }
    /// the sandbox's run is over: its last words, once any of its connections heard them
    pub fn over(&self) -> Option<String> { self.over.lock().unwrap().clone() }
    /// a connection of the same run looked at: did it hear the last words
    pub fn heard(&self, c: &Client) {
        if let Some(w) = c.state().lab_over() { self.over.lock().unwrap().get_or_insert(w); }
    }
    /// the sandbox's task and how far the run is, in words; None — the game
    pub fn lab_text(&self, c: &Client) -> Option<String> {
        let l = c.state().lab()?;
        let now = if self.holds_world() { self.gate.now().max(c.clock().now()) } else { c.clock().now() };
        Some(format!("Песочница, задача «{}»: {} Счёт — {}. Прошло {} из {}.", l.name, l.goal, l.count, span(now), span(l.end)))
    }
    /// the account as the game tells it now (the connection opened, or anew when it is gone)
    pub async fn account(&self) -> Result<Client, CallError> {
        let mut slot = self.account.lock().await;
        if let Some(c) = slot.as_ref().filter(|c| !c.closed()) { return Ok(c.clone()); }
        if let Some(c) = slot.as_ref() { self.heard(c); }
        let c = self.sign_in().await?;
        *slot = Some(c.clone());
        Ok(c)
    }

    // the pilots meant: a name or an id, or all of them («все»): (id, name)
    fn pilots(c: &Client, who: &str) -> Result<Vec<(String, String)>, CallError> {
        let of = |p: &Val| (word(p, "id"), word(p, "name"));
        if ["все", "all", "*"].contains(&who.trim().to_lowercase().as_str()) {
            return Ok(c.state().pilots().iter().filter(|p| !p.get("locked").is_some_and(Val::truthy)).map(of).collect());
        }
        if who.trim().is_empty() { return Err(own(err::NO_PILOT, "Не сказано, какому пилоту: имя или «все»")); }
        let p = c.pick_pilot(Some(who))?;
        if p.get("locked").is_some_and(Val::truthy) { return Err(own(err::PILOT_LOCKED, format!("Пилот «{}» ждёт подписки", word(&p, "name")))); }
        Ok(vec![of(&p)])
    }

    /// A pilot (or all of them) given a goal: its bot goes on to it at once, whatever it did. The belt — only that one
    /// (else the agents' and the nearest). The answer in words.
    pub async fn order(&self, who: &str, goal: Goal, belt: Option<&str>) -> Result<String, CallError> {
        let c = self.account().await?;
        let belt = match belt.map(str::trim).filter(|b| !b.is_empty()) {
            None => None,
            Some(b) => {
                let s = c.state();
                let q = b.to_lowercase();
                let row = s.content("belt").iter().find(|x| word(x, "id") == b || word(x, "name").to_lowercase() == q).cloned();
                let Some(row) = row else {
                    return Err(own(err::NO_TARGET, format!("Нет пояса «{b}»; есть: {}", s.content("belt").iter().map(|x| format!("{} ({})", word(x, "name"), word(x, "id"))).collect::<Vec<_>>().join(", "))));
                };
                let id = word(&row, "id");
                if !s.belt_allowed(&id) { return Err(own(err::KEY_LIMIT, format!("В пояс «{}» ключу нельзя: его безопасность ниже предела, который поставил игрок", word(&row, "name")))); }
                Some(id)
            }
        };
        let list = Crew::pilots(&c, who)?;
        let mut out = Vec::new();
        for (id, name) in &list {
            self.release(id).await;
            // (another bot — the player's fleet — in the same pilot: they would pull it two ways)
            let other = c.state().pilots().iter().find(|p| word(p, "id") == *id).and_then(|p| p.get("links").and_then(Val::as_list).map(|l| l.iter().filter(|x| word(x, "kind") == "bot").map(|x| word(x, "name")).collect::<Vec<_>>())).unwrap_or_default();
            self.start(id, name, goal, belt.clone());
            out.push(format!("«{name}»: {}{}", goal.name(), if other.is_empty() { String::new() } else { format!(" (внимание: этим пилотом уже летает бот «{}» — вместе они будут мешать друг другу)", other.join("», «")) }));
        }
        Ok(format!("Приказ принят. {}. Дальше боты работают сами — смотрите report.", out.join("; ")))
    }

    // the bot of a pilot started; what the pilot's bot did before stays in its counts
    fn start(&self, id: &str, name: &str, goal: Goal, belt: Option<String>) {
        let mut hands = self.hands.lock().unwrap();
        let old = hands.remove(id);
        let live = old.as_ref().map(|h| h.live.clone()).unwrap_or_default();
        // (another goal: not reached yet)
        { let mut l = live.lock().unwrap(); l.done = false; l.plan = String::new(); }
        let mut m = Miner::new(MinerOptions {
            url: self.o.url.clone(), key: self.o.key.clone(), pilot: Some(id.to_string()), belt: belt.clone(), lang: self.o.lang.clone(), pace: self.o.pace, clock: Some(self.clock.fork()), claims: self.claims.clone(),
            work: if goal == Goal::Fight { Work::Fight } else { Work::Mine }, grow: matches!(goal, Goal::Barge | Goal::Fight), ahead: goal == Goal::Barge, tokens: goal == Goal::Token, ..Default::default()
        }).go_on(live.clone());
        let (log, who) = (self.o.log.clone(), name.to_string());
        m.log = Box::new(move |s| log(&who, s));
        let stop = m.stopper();
        let task = Some(tokio::spawn(async move { m.run().await }));
        let (told, news, money) = old.map(|h| (h.told, h.news, h.money)).unwrap_or_default();
        hands.insert(id.to_string(), Hand { name: name.to_string(), goal, belt, stop, live, task, ended: None, told, news, money });
    }
    // the bot of a pilot stopped and gone (the pilot's counts stay)
    async fn release(&self, id: &str) {
        let task = { let mut h = self.hands.lock().unwrap(); h.get_mut(id).and_then(|h| { h.stop.stop(); h.task.take() }) };
        if let Some(mut t) = task { if tokio::time::timeout(secs(10.0), &mut t).await.is_err() { t.abort(); } }
    }

    /// The bots of a pilot (or of all) let go, their ships sent to their home station.
    pub async fn dismiss(&self, who: &str) -> Result<String, CallError> {
        let c = self.account().await?;
        let list = Crew::pilots(&c, who)?;
        let mut out = Vec::new();
        for (id, name) in list {
            let was = self.hands.lock().unwrap().contains_key(&id);
            self.release(&id).await;
            self.hands.lock().unwrap().remove(&id);
            if !was { out.push(format!("«{name}» и так без бота")); continue; }
            out.push(match self.send_home(&id).await { Ok(t) => format!("«{name}»: бот остановлен, {t}"), Err(e) => format!("«{name}»: бот остановлен, домой не отправил — {}", e.message) });
        }
        Ok(format!("{}.", out.join("; ")))
    }
    // the ship in space ordered to its home station (it flies there and docks by itself)
    async fn send_home(&self, id: &str) -> Result<String, CallError> {
        let c = self.sign_in().await?;
        let r = async {
            c.enter(Some(id)).await?;
            if c.state().docked() { return Ok("корабль на станции".to_string()); }
            let home = c.state().home_station();
            let Some(st) = home else { return Err(own(err::NO_TARGET, "не нашёл домашнюю станцию")) };
            match c.call("Ship", "dock", val!({ "station": st.id })).await {
                // (a warp is not turned back: out of it first, then asked again)
                Err(e) if e.is(err::IN_WARP) => {
                    if self.holds_world() { self.gate.open(f64::INFINITY); }
                    c.wait(|s| s.docked() || (s.in_space() && !s.warping()), self.clock.wait_for(90.0).max(secs(3.0))).await;
                    if self.holds_world() { self.gate.shut(); }
                    if c.state().docked() { return Ok("корабль на станции".to_string()); }
                    c.call("Ship", "dock", val!({ "station": st.id })).await?;
                }
                r => { r?; }
            }
            Ok(format!("корабль летит на «{}»", st.name))
        }.await;
        c.close();
        r
    }
    /// Every bot stopped, the ships in space sent home: the crew is over.
    pub async fn leave(&self) {
        let ids: Vec<String> = self.hands.lock().unwrap().keys().cloned().collect();
        for id in &ids { if let Some(h) = self.hands.lock().unwrap().get(id) { h.stop.stop(); } }
        for id in &ids { self.release(id).await; }
        if let Some(c) = self.account.lock().await.as_ref() { self.heard(c); }
        for id in &ids { let _ = tokio::time::timeout(secs(8.0), self.send_home(id)).await; }
        self.hands.lock().unwrap().clear();
        if let Some(c) = self.account.lock().await.take() { c.close(); }
    }
    /// the orders in force: to be kept and given again
    pub fn orders(&self) -> Vec<Order> { self.hands.lock().unwrap().values().map(|h| Order { pilot: h.name.clone(), goal: h.goal, belt: h.belt.clone() }).collect() }

    /// Who of the account learns: these pilots (names or ids), the first of them on the places there are.
    pub async fn train(&self, who: &[String]) -> Result<String, CallError> {
        let c = self.account().await?;
        let mut ids: Vec<(String, String)> = Vec::new();
        for w in who { ids.extend(Crew::pilots(&c, w)?); }
        c.call("Account", "train", val!({ "pilots": Val::List(ids.iter().map(|x| Val::from(x.0.as_str())).collect()) })).await?;
        c.sync().await;
        let t = self.training_text(&c.state());
        Ok(t)
    }
    /// A skill level into a pilot's queue (the server adds the levels it needs first).
    pub async fn learn(&self, who: &str, skill: &str, level: i64) -> Result<String, CallError> {
        let c = self.account().await?;
        let id = {
            let s = c.state();
            let q = skill.trim().to_lowercase();
            s.content("skill").iter().find(|x| word(x, "id") == q || word(x, "name").to_lowercase() == q).map(|x| word(x, "id"))
        };
        let Some(id) = id else { return Err(own(err::BAD_SKILL, format!("Нет навыка «{skill}»"))) };
        let (pid, name) = Crew::pilots(&c, who)?.into_iter().next().ok_or_else(|| own(err::NO_PILOT, "В аккаунте нет пилотов"))?;
        let b = self.sign_in().await?;
        let r = async {
            b.enter(Some(&pid)).await?;
            b.call("Pilot", "queueAdd", val!({ "skill": id.as_str(), "level": level })).await?;
            b.sync().await;
            let s = b.state();
            let q: Vec<String> = s.pilot().and_then(|p| p.get("queue")).and_then(Val::as_list).unwrap_or(&[]).iter().map(|e| format!("{} {}", s.skill_name(&word(e, "skill")), e.get("level").and_then(Val::as_int).unwrap_or(0))).collect();
            Ok(format!("«{name}»: очередь обучения — {}.", q.join(", ")))
        }.await;
        b.close();
        let r: Result<String, CallError> = r;
        c.sync().await;
        let t = self.training_text(&c.state());
        r.map(|r| format!("{r}\n{t}"))
    }

    fn training_text(&self, s: &State) -> String {
        let Some(t) = s.training() else { return String::new() };
        let names = |l: Vec<&ray_client::Learner>| if l.is_empty() { "никто".to_string() } else { l.iter().map(|p| format!("«{}»", p.name)).collect::<Vec<_>>().join(", ") };
        format!("Обучение: мест {} из {}, учится {}; ждут места {}. На следующий жетон накоплено {} из {}.", t.places, t.max, names(t.learning()), names(t.waiting()), t.saved, t.price)
    }

    // the bots that ended by themselves; the free training's places given to the ordered pilots that wait
    async fn tend(&self, c: &Client) {
        let ended: Vec<(String, JoinHandle<(i32, Summary)>)> = {
            let mut h = self.hands.lock().unwrap();
            h.iter_mut().filter(|(_, h)| h.task.as_ref().is_some_and(|t| t.is_finished())).filter_map(|(id, h)| Some((id.clone(), h.task.take()?))).collect()
        };
        for (id, t) in ended {
            let why = match t.await { Ok((_, s)) => s.reason, Err(e) => format!("сбой бота: {e}") };
            if let Some(h) = self.hands.lock().unwrap().get_mut(&id) { h.ended = Some(why); }
        }
        // (the account's state let go before the hands are looked at: report holds them the other way round)
        let training = c.state().training();
        let list = { let hands = self.hands.lock().unwrap(); training.and_then(|t| t.shared(|l| hands.contains_key(&l.id))) };
        if let Some(l) = list {
            if c.call("Account", "train", val!({ "pilots": l })).await.is_ok() { c.sync().await; }
        }
    }
    /// Look after the crew every few seconds, till it is dropped (the training handed on; a bot that ended).
    pub async fn watch(self: Arc<Self>) {
        let me = Arc::downgrade(&self);
        drop(self);
        loop {
            tokio::time::sleep(secs(3.0)).await;
            let Some(crew) = me.upgrade() else { return };
            if crew.hands.lock().unwrap().is_empty() { continue; }
            if let Ok(c) = crew.account().await { crew.tend(&c).await; }
        }
    }

    /// The account in words: each pilot — its ship, where it is, what it does and learns, its goal —, who learns, the
    /// key's rights.
    pub async fn overview(&self) -> Result<String, CallError> {
        let c = self.account().await?;
        c.sync().await;
        self.tend(&c).await;
        let s = c.state();
        let hands = self.hands.lock().unwrap();
        let mut out = vec![format!("Пилотов в аккаунте: {}.", s.pilots().len())];
        for p in s.pilots() {
            let goal = match hands.get(&word(&p, "id")) {
                Some(h) => format!("приказ — {}{}", h.goal.name(), h.ended.as_ref().map(|w| format!(" (бот остановился: {w})")).unwrap_or_default()),
                None => "без приказа".into(),
            };
            out.push(format!("- «{}»: {}; {goal}.", word(&p, "name"), Crew::card(&s, &p)));
        }
        out.push(self.training_text(&s));
        out.push(rights_text(&s));
        Ok(out.join("\n"))
    }
    // a pilot's card in words: the ship, where, what it does, what it learns
    fn card(s: &State, p: &Val) -> String {
        if p.get("locked").is_some_and(Val::truthy) { return "ждёт подписки".into(); }
        let doing = match p.get("doing").map(|d| word(d, "act")).unwrap_or_default().as_str() { "mine" => ", копает", "warp" => ", в варпе", "fly" => ", летит", _ => "" };
        let t = p.get("train").cloned().unwrap_or(Val::Null);
        let learns = match (t.get("queue").and_then(Val::as_int).unwrap_or(0), t.get("skill").and_then(Val::as_str)) {
            (0, _) | (_, None) => "ничего не учит".to_string(),
            (_, Some(k)) => format!("{} {} {}", if t.get("on").is_some_and(Val::truthy) { "учит" } else { "ждёт места, чтобы учить" }, s.skill_name(k), t.get("level").and_then(Val::as_int).unwrap_or(0)),
        };
        format!("{}, {}{doing}; {learns}", word(p, "ship"), word(p, "where"))
    }

    /// What was since the last report, pilot by pilot: what its bot did, the money now and how it changed, what is left
    /// to its goal, the news; what it wants the commander to look at comes first. `wait` — how long it may wait for such
    /// news before it answers (none — at once); where the world waits for the commander — how far it lets it go.
    pub async fn report(&self, wait: Duration) -> Result<String, CallError> {
        let c = self.account().await?;
        let till = self.now() + wait.as_secs_f64() * self.clock.pace();
        let mut open = false;
        loop {
            self.tend(&c).await;
            let big = self.hands.lock().unwrap().values().any(|h| h.live.lock().unwrap().news.iter().any(|n| n.big && n.n > h.news));
            let left = till - self.now();
            if big || left <= 1e-6 || c.closed() || (open && self.gate.halted()) { break; }
            if self.holds_world() {
                if !open { self.gate.open(till); open = true; }
                tokio::select! {
                    _ = c.turn((till / TICK).ceil() as u64) => {}
                    _ = tokio::time::sleep(secs(0.25)) => {}
                }
            } else {
                tokio::time::sleep(secs(0.25).min(self.clock.wait_for(left))).await;
            }
        }
        if open { self.gate.shut(); }
        c.sync().await;
        if c.closed() {
            self.heard(&c);
            return Err(match self.over() { Some(w) => own("lab_over", w), None => own(code::DISCONNECTED, "Нет связи с игрой — спросите ещё раз") });
        }
        let s = c.state();
        let now = self.now();
        let since = now - std::mem::replace(&mut *self.told_at.lock().unwrap(), now);
        let mut hands = self.hands.lock().unwrap();
        if hands.is_empty() { return Ok(format!("Ни у кого нет приказа — дайте его инструментом order.\n{}", rights_text(&s))); }
        let mut out = vec![format!("С прошлого отчёта прошло {}.", span(since))];
        for (id, h) in hands.iter_mut() {
            let l = h.live.lock().unwrap();
            let card = s.pilots().iter().find(|p| word(p, "id") == *id).map(|p| Crew::card(&s, p)).unwrap_or_default();
            out.push(format!("«{}» — {}: {card}.", h.name, h.goal.name()));
            if let Some(w) = &h.ended { out.push(format!("  Бот остановился: {w}. Нужен новый приказ.")); }
            out.push(format!("  Сделано: {}.", done_text(&h.told, &l.summary)));
            if !l.money.is_empty() {
                let was = |k: &str| h.money.iter().find(|m| m.0 == k).map(|m| m.1).unwrap_or(0);
                out.push(format!("  Деньги: {}.", l.money.iter().map(|m| { let d = m.1 - was(&m.0); if d == 0 { m.2.clone() } else { format!("{} ({d:+})", m.2) } }).collect::<Vec<_>>().join(", ")));
            }
            if !l.plan.is_empty() { out.push(format!("  Цель: {}.", l.plan)); }
            let fresh: Vec<&crate::News> = l.news.iter().filter(|n| n.n > h.news).collect();
            // (the big ones all; of the rest the latest)
            let small = fresh.iter().filter(|n| !n.big).count().saturating_sub(8);
            let mut skip = small;
            for n in &fresh {
                if !n.big && skip > 0 { skip -= 1; continue; }
                out.push(format!("  {} {} назад: {}", if n.big { "!" } else { "·" }, span((now - n.at).max(0.0)), n.text));
            }
            if small > 0 { out.push(format!("  · и ещё {} раньше", plural(small as i64, "событие", "события", "событий"))); }
            (h.told, h.news, h.money) = (l.summary.clone(), l.told, l.money.clone());
        }
        out.push(self.training_text(&s));
        out.push(rights_text(&s));
        Ok(out.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_a_report() {
        let a = Summary { handed: 1, paid: 100, trips: 1, unloaded: 2600, ..Default::default() };
        let b = Summary { handed: 3, paid: 300, trips: 4, unloaded: 9000, raids: 1, fled: 1, ..Default::default() };
        assert_eq!(done_text(&a, &b), "сдано 2 задания, заплатили 200; привезено руды 6400 ед. за 3 рейса; налётов 1, ушёл 1");
        assert_eq!(done_text(&b, &b), "пока ничего не сдал");
        assert_eq!([span(40.0), span(720.0), span(3600.0), span(11100.0)], ["40 с", "12 мин", "1 ч", "3 ч 5 мин"]);
        assert_eq!((Goal::of("barge"), Goal::of("нет")), (Some(Goal::Barge), None));
    }
}
