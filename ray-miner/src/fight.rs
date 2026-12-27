// The bot at its fighting work, and its growth docked (grow.rs plans it). A combat mission of an agent: «Зачистка» — it
// warps to the mission's place by its mark (Pilot.places), shoots the pirates as their waves come (the one that holds
// it with a scrambler first, then the ones hitting it, then the nearest), the outpost's gates when its first room is
// clean, the depot when no pirate is left to shoot; «Охрана» — to the agent's belt, where the clan's miners come while it
// is there, and the raids on them shot down. Its strength low (retreat) — it docks at the clan's station (a dock
// repairs) and comes back; the server says when the mission is done — it hands it in there and takes the next one (the
// kinds asked in turn). Its weapons fire at what it locked, the repairs run while it is hurt.
use crate::grow::{self, Step};
use crate::{Miner, Stop, WayOut, Work, STOPPED};
use ray_client::protocol::err;
use ray_client::{system_of, val, CallError, Client, Look, Mission, State, Thing};
use ray_proto::Val;
use std::time::Duration;

// a fighter is at its mission's place: a building of it in sight, or within so far of its mark (a place's rooms lie
// within the setting's room of each other)
pub(crate) const AT_PLACE: f64 = 50_000.0;
// at the agent's belt for «Охрана» (the server counts the time while the pilot is within its reach of the belt)
const AT_BELT: f64 = 30_000.0;
// how long one look at the fight lasts before the bot looks again
const ROUND: f64 = 4.0;
// the most of the shortest weapon's range it orbits its target at (a gun hits less toward the edge of its range: it
// orbits as close as the pirates do — the setting pirates.orbit, the distance the combat count fights at)
const ORBIT_K: f64 = 0.6;

/// a combat mission in words: its kind, the belt, the size
pub(crate) fn mission_text(_s: &State, m: &Mission) -> String {
    let kind = match m.kind.as_str() { "den" => "логово пиратов", "outpost" => "застава пиратов", "depot" => "склад контрабанды", "guard" => "охрана шахтёров", k => k };
    let size = match m.kind.as_str() { "depot" => format!("прочность {:.0}", m.size), "guard" => format!("{:.0} мин", m.size), _ => format!("волн {:.0}", m.size) };
    format!("{kind} у пояса «{}» ({size})", if m.belt_name.is_empty() { &m.belt } else { &m.belt_name })
}

/// What the growth left the bot to do, docked: work on (mine, or fight once it flies a fighter's ship), fly to a station
/// first (its key, and why), or nothing it can do now (its words).
pub(crate) enum Grown {
    Work,
    Go(String, String),
    Stuck(String),
}

// a step refused is not asked again for so long (the server's no may change: the skills learnt, the money earned)
const REFUSED_FOR: f64 = 1800.0;

impl Miner {
    // the growth's next step for its work, docked at the station it is at
    fn grow_next(&self, s: &State) -> grow::Next {
        let here = s.station_key().unwrap_or("");
        // (a miner in a ship without drills, not a barge: back to one with them first)
        if self.work() == Work::Mine && s.drills().is_empty() && !grow::is_barge(s, &s.hull()) { return grow::miner_next(s); }
        match (self.target(s), self.work()) {
            (Some(t), work) => match grow::next(s, &t, here) {
                // (a barge, parked here or at the station it was bought at: once a clan's agents have missions for it, and the
                // miner's mission in hand is done — or its ore is out everywhere: hours till it grows back)
                n if work == Work::Mine && match &n { grow::Next::Do(Step::Board { .. }) => true, grow::Next::Go(st, _) => t.at.as_ref() == Some(st), _ => false } => match grow::unrated(s) {
                    Some((clan, _)) => grow::Next::Earn(clan),
                    None if s.mission().is_some_and(|m| !m.is_combat() && !self.is_out(&m.ore)) => grow::Next::Done,
                    None => n,
                },
                n => n,
            },
            (None, Work::Fight) => grow::Next::Stuck("в магазинах кланов нет корабля бойца".into()),
            (None, Work::Mine) => grow::miner_next(s),
        }
    }
    /// what it grows toward at its work: a fighter's ship, a miner's barge (None — nothing sold for it, or no growth)
    pub(crate) fn target(&self, s: &State) -> Option<grow::Target> {
        if !self.o.grow { return None; }
        let t = match self.work() { Work::Fight => grow::fighter(s, grow::aim(s)), Work::Mine => grow::barge(s, self.o.ahead) }?;
        let at = self.berths.get(&t.hull).filter(|st| s.hull() != t.hull && s.station_key() != Some(st.as_str())).cloned();
        Some(grow::Target { at, ..t })
    }
    // docked: the ships parked here (seen at their own station only) — remembered when it flies on
    fn see_parked(&mut self, s: &State) {
        let Some(here) = s.station_key().map(str::to_string) else { return };
        self.berths.retain(|_, st| *st != here);
        for p in s.parked() { self.berths.insert(p.hull, here.clone()); }
    }
    /// it fights now: it is a combat level's pilot, and holds a combat mission (finished whatever its work) or none while
    /// its work is fighting (a mining mission in hand is done first)
    pub(crate) fn fighting(&self, s: &State) -> bool {
        let held = s.mission().map(|m| m.is_combat());
        (held == Some(true) || (held.is_none() && self.work() == Work::Fight)) && grow::ready(s) >= 1
    }
    /// the clan whose money its growth wants (None — none wanted, or no growth)
    pub(crate) fn earns_for(&self, s: &State) -> Option<String> {
        match self.grow_next(s) { grow::Next::Earn(clan) if self.o.grow => Some(clan), _ => None }
    }
    /// the clan whose money its growth wants: where its agents have work for the bot, and why (None — none wanted)
    pub(crate) fn earn_at(&self, s: &State) -> Option<(String, String)> {
        let clan = self.earns_for(s)?;
        let k = s.clan(&clan)?;
        // (the barge is here: what it lacks is the rating)
        let rated = grow::unrated(s).filter(|_| s.parked().iter().map(|p| &p.hull).chain(self.berths.keys()).any(|h| grow::is_barge(s, h)));
        Some((self.earns_at(s, &k), match rated {
            Some((_, need)) => format!("Баржа ждёт рейтинга {} у клана «{}» — беру задания у его агентов", crate::rating_text(need), k.name),
            None => format!("Для прокачки нужны деньги клана «{}» — беру задания у его агентов", k.name),
        }))
    }

    // Docked: the growth's steps here, one after another — read, learn, buy, board, fit, unfit — till it wants a flight,
    // money, time, or nothing more.
    pub(crate) async fn grow(&mut self, c: &Client) -> Result<Grown, Stop> {
        for _ in 0..32 {
            let next = { let s = c.state(); if !s.docked() { return Ok(Grown::Work); } self.see_parked(&s); self.grow_next(&s) };
            let step = match next {
                grow::Next::Do(st) => st,
                grow::Next::Go(st, why) => return Ok(Grown::Go(st, why)),
                grow::Next::Stuck(why) => return Ok(Grown::Stuck(why)),
                grow::Next::Earn(_) | grow::Next::Wait(..) | grow::Next::Done => return Ok(Grown::Work),
            };
            let key = format!("{step:?}");
            if self.refused.get(&key).is_some_and(|t| self.since(*t) < REFUSED_FOR) { return Ok(Grown::Stuck(format!("прокачка ждёт: {key}"))); }
            let what = {
                let s = c.state();
                match &step {
                    Step::Points { own } => format!("свободные очки — под то, что учить: {}", grow::points_text(&s, own)),
                    Step::Read { skill } => format!("читаю книгу навыка «{}»", s.skill_name(skill)),
                    Step::Learn { skill, level } => format!("в очередь: «{}» {level}", s.skill_name(skill)),
                    Step::Buy { ty, clan, price } => format!("покупаю «{}» за {}", s.type_name(ty), s.clan(clan).map(|k| k.money_text(*price)).unwrap_or_default()),
                    Step::Board { ship } => format!("пересаживаюсь в «{}»", s.parked().into_iter().find(|p| p.id == *ship).map(|p| s.type_name(&p.hull)).unwrap_or_default()),
                    Step::Fit { ty } => format!("ставлю «{}»", s.type_name(ty)),
                    Step::Unfit { ty, .. } => format!("снимаю «{}»", s.type_name(ty)),
                }
            };
            let r = match &step {
                Step::Points { own } => c.call("Pilot", "setAttrs", val!({ "own": Val::Map(own.iter().map(|(k, n)| (k.clone(), Val::from(*n))).collect()) })).await,
                Step::Read { skill } => c.call("Pilot", "readBook", val!({ "skill": skill.as_str() })).await,
                Step::Learn { skill, level } => c.call("Pilot", "queueAdd", val!({ "skill": skill.as_str(), "level": *level })).await,
                Step::Buy { ty, clan, .. } => c.call("Pilot", "shopBuy", val!({ "clan": clan.as_str(), "type": ty.as_str(), "qty": 1 })).await,
                Step::Board { ship } => c.call("Station", "board", val!({ "ship": ship.as_str() })).await,
                Step::Fit { ty } => c.call("Ship", "fit", val!({ "type": ty.as_str() })).await,
                Step::Unfit { index, .. } => c.call("Ship", "unfit", val!({ "index": *index as i64 })).await,
            };
            match r {
                Ok(_) => {
                    match &step {
                        Step::Read { .. } => self.summary.read += 1,
                        Step::Learn { .. } => self.summary.learnt += 1,
                        Step::Buy { .. } => self.summary.bought += 1,
                        Step::Board { .. } => self.summary.boarded += 1,
                        _ => {}
                    }
                    self.say(format!("Прокачка: {what}"));
                    if matches!(step, Step::Board { .. }) { self.news(format!("Пересел: {what}"), false); }
                    if matches!(step, Step::Points { .. }) { self.news(format!("Характеристики: {what}"), false); }
                    // (the server's patches come after its answer: what changed is in the state before the next look)
                    c.sync().await;
                    if let Step::Board { .. } = step { self.wait_as(c, |s| s.ship().is_some(), self.game(10.0)).await?; }
                }
                Err(e) if e.is(ray_client::code::DISCONNECTED) => return Err(e.into()),
                Err(e) => {
                    self.refused.insert(key, self.clock.now());
                    self.say(format!("Прокачка: {what} — не вышло: {}", e.message));
                    self.news(format!("Не вышло: {what} — {}", e.message), true);
                    return Ok(Grown::Stuck(e.message));
                }
            }
        }
        Ok(Grown::Work)
    }

    // Docked at a clan's station, its growth's steps made: while more of the account's pilots wait to learn than there are
    // places (Training::short), this clan's money it does not want itself goes into the saving for a token.
    pub(crate) async fn save_for_token(&mut self, c: &Client) -> Result<(), Stop> {
        if !self.o.tokens { return Ok(()); }
        let (clan, sum, money) = {
            let s = c.state();
            let Some(t) = s.training().filter(|t| t.short()) else { return Ok(()) };
            let Some(k) = s.station_key().and_then(|k| s.clan_at(k)) else { return Ok(()) };
            let target = self.target(&s);
            let sum = grow::spare(&s, target.as_ref(), &k.id).min(t.left());
            if sum < 1 { return Ok(()); }
            (k.id.clone(), sum, k.money_text(sum))
        };
        if self.refused.get("жетон").is_some_and(|t| self.since(*t) < REFUSED_FOR) { return Ok(()); }
        match c.call("Pilot", "trainPay", val!({ "clan": clan.as_str(), "amount": sum })).await {
            Ok(r) => {
                self.summary.saved += r.get("paid").and_then(Val::as_int).unwrap_or(sum);
                self.say(if r.get("opened").is_some_and(Val::truthy) { format!("Жетон обучения куплен (внёс {money}): учится на пилота больше") } else { format!("Внёс {money} на жетон обучения аккаунта") });
                c.sync().await;
                Ok(())
            }
            Err(e) if e.is(ray_client::code::DISCONNECTED) => Err(e.into()),
            Err(e) => {
                self.refused.insert("жетон".into(), self.clock.now());
                self.say(format!("Жетон обучения: не вышло — {}", e.message));
                self.news(format!("Жетон обучения: не вышло — {}", e.message), true);
                Ok(())
            }
        }
    }

    // Nothing to work with (the growth stuck, no drills on, not a fighter's ship): the ship with drills parked here
    // boarded; else a wait docked (the growth's no may change), its words said once.
    pub(crate) async fn no_tools(&mut self, c: &Client, why: &str) -> Result<(), Stop> {
        let next = grow::miner_next(&c.state());
        if let grow::Next::Do(Step::Board { ship }) = next {
            self.say(format!("Нечем работать ({why}) — возвращаюсь в корабль с бурами"));
            c.call("Station", "board", val!({ "ship": ship.as_str() })).await?;
            self.summary.boarded += 1;
            c.sync().await;
            return self.wait_as(c, |s| s.ship().is_some(), self.game(10.0)).await;
        }
        let rest = self.game(self.o.rest.as_secs_f64()).min(self.left());
        if self.refused.insert(format!("нечем: {why}"), self.clock.now()).is_none() { self.say(format!("Нечем работать: {why} — жду на станции {} с", crate::secs_text(rest))); }
        if !self.pause(c, rest).await { return Err(Stop::Done(STOPPED)); }
        Ok(())
    }

    // a wait while fighting: the condition, the strength run low (Stop::Hurt), out of time — false
    async fn wait_fight(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration) -> Result<bool, Stop> { self.wait_whole(c, cond, t, Look::News).await }
    async fn wait_whole(&self, c: &Client, cond: impl Fn(&State) -> bool, t: Duration, look: Look) -> Result<bool, Stop> {
        let low = self.o.retreat;
        let hurt = move |s: &State| s.strength().is_some_and(|x| x < low);
        let ok = Miner::in_time(self.wait_out(c, move |s| cond(s) || hurt(s), t, look).await)?;
        let st = c.state().strength();
        if let Some(x) = st.filter(|x| *x < low) { return Err(Stop::Hurt(format!("прочность {:.0} %", x * 100.0))); }
        Ok(ok)
    }

    // the station a mission is handed in at (its agent's), else home
    fn station_of(s: &State, m: Option<&Mission>, home: &str) -> String {
        m.and_then(|m| s.seat_of(&m.clan, m.level)).unwrap_or_else(|| home.to_string())
    }

    pub(crate) async fn fight_loop(&mut self, c: &Client, home: &str) -> Result<(), Stop> {
        loop {
            if self.stopped() { return Err(Stop::Done(STOPPED)); }
            if self.left().is_zero() { return Err(Stop::Done("время вышло")); }
            self.hear(c);
            // (a fighter answers raids with its guns: their notices are not a reason to flee)
            self.raid_seen = c.state().notice_seq;
            if !self.fighting(&c.state()) { return Ok(()); }
            if c.state().docked() {
                self.unload(c).await?;
                self.hand_in(c).await?;
                if self.o.grow { if let Grown::Go(st, why) = self.grow(c).await? { self.go_home(c, &st, why).await?; continue; } }
                self.save_for_token(c).await?;
                self.look(c);
                if !self.fighting(&c.state()) { return Ok(()); }
                if c.state().mission().is_none() {
                    // the clan whose money its growth wants: its agents' missions
                    let earn = { let s = c.state(); if self.o.grow { self.earn_at(&s) } else { None } };
                    if let Some((st, why)) = earn.filter(|(st, _)| c.state().station_key() != Some(st.as_str())) { self.go_home(c, &st, why).await?; continue; }
                    let work_here = { let s = c.state(); s.station_key().is_some_and(|st| s.agents_at(st).iter().any(|k| !self.work_of(&s, k).is_empty())) };
                    if !work_here && c.state().station_key() != Some(home) { self.go_home(c, home, "Здесь нет агентов".into()).await?; continue; }
                    self.take_mission(c).await?;
                    if c.state().mission().is_none() {
                        self.say("Агенты не дали боевого задания — жду минуту");
                        if !self.pause(c, self.game(60.0).min(self.left())).await { return Err(Stop::Done(STOPPED)); }
                        continue;
                    }
                }
                // done, its agent elsewhere (it docked away from pirates): there to hand it in; refused here — a minute, again
                let done_at = { let s = c.state(); s.mission().filter(|m| m.done()).map(|m| Miner::station_of(&s, Some(&m), home)) };
                if let Some(st) = done_at {
                    if c.state().station_key() == Some(st.as_str()) {
                        if !self.pause(c, self.game(60.0).min(self.left())).await { return Err(Stop::Done(STOPPED)); }
                    } else {
                        self.go_home(c, &st, "Задание выполнено — сдать агенту".into()).await?;
                    }
                    continue;
                }
                let st = c.state().station().map(|s| (s.id, s.str("name").to_string()));
                let Some((st, name)) = st else { continue };
                self.say(format!("Отстыковываюсь от «{name}»"));
                c.call(st, "undock", Val::map()).await?;
                self.wait_as(c, State::in_space, self.game(30.0)).await?;
                self.summary.undocked += 1;
                continue;
            }
            self.wait_as(c, State::in_space, self.game(15.0)).await?;
            if c.state().warping() {
                self.wait_fight(c, |s| s.me().is_some() && !s.warping(), self.game(300.0)).await?;
                continue;
            }
            let m = c.state().mission();
            let to = Miner::station_of(&c.state(), m.as_ref(), home);
            let Some(m) = m else { self.go_home(c, &to, "Задания нет".into()).await?; continue };
            if m.done() {
                // held by a scrambler (no warp while it lives): that one first; the rest of the pirates are left
                if c.state().held_by().is_some() { self.engage(c, &m).await?; continue; }
                let why = format!("Задание выполнено: {}", mission_text(&c.state(), &m));
                self.go_home(c, &to, why).await?;
                continue;
            }
            if !self.at_work(c, &m).await? { continue; }
            self.engage(c, &m).await?;
        }
    }

    // at the mission's place (its mark) or the guard's belt; else a warp there — false
    async fn at_work(&mut self, c: &Client, m: &Mission) -> Result<bool, Stop> {
        // (in another system: there first)
        let far = !m.belt.is_empty() && !c.state().is_here(&m.belt);
        if far { self.travel(c, system_of(&m.belt)).await?; return Ok(false); }
        if m.has_place() && c.state().my_place().is_none() {
            self.say("Метки места задания ещё нет — жду");
            self.wait_fight(c, |s| s.my_place().is_some(), self.game(10.0)).await?;
            return Ok(false);
        }
        let (target, name, here) = {
            let s = c.state();
            if m.has_place() {
                let Some(p) = s.my_place() else { return Ok(false) };
                let here = !s.buildings().is_empty() || s.distance_to_point(p.pos) < AT_PLACE;
                (p.id, mission_text(&s, m), here)
            } else {
                let Some(b) = s.celestial(&m.belt) else { return Err(CallError::own(err::NO_TARGET, "", format!("Нет пояса {}", m.belt)).into()) };
                (b.id, format!("пояс «{}»", b.name), s.distance_to_point(b.pos) < AT_BELT + b.radius)
            }
        };
        if here { return Ok(true); }
        self.say(format!("Варп к месту задания: {name}"));
        c.call("Ship", "warpTo", val!({ "target": target })).await?;
        self.wait_fight(c, State::warping, self.game(60.0)).await?;
        self.summary.warps += 1;
        self.wait_fight(c, |s| s.me().is_some() && !s.warping(), self.game(300.0)).await?;
        Ok(false)
    }

    // One look at the fight: the target chosen (the one that holds the ship, else the one its guns shoot, else the nearest
    // pirate shooting it, else the nearest), locked, orbited, shot; the repairs on while hurt; the outpost's gates
    // when nothing is left to shoot in the first room; no one to shoot — a wait for the next wave.
    async fn engage(&mut self, c: &Client, m: &Mission) -> Result<(), Stop> {
        let (target, gate, orbit, gate_range) = {
            let s = c.state();
            if let Some(x) = s.strength().filter(|x| *x < self.o.retreat) { return Err(Stop::Hurt(format!("прочность {:.0} %", x * 100.0))); }
            let pirates = s.pirates();
            let near = |a: &Thing, b: &Thing| s.distance_to(a).total_cmp(&s.distance_to(b));
            let held = s.held_by();
            let hitting = s.attackers();
            // the one its guns shoot now is finished first (switching spreads the damage: nobody dies, all keep shooting)
            let shot: Vec<i64> = s.weapons().iter().filter(|w| w.flag("active") && !w.flag("stopping")).filter_map(|w| w.int("target")).collect();
            let now = pirates.iter().find(|p| shot.contains(&(p.id as i64))).cloned();
            let mut t = held.or(now).or_else(|| hitting.into_iter().filter(|a| s.is_pirate(&a.hull)).min_by(near)).or_else(|| pirates.iter().min_by(|a, b| near(a, b)).cloned());
            // the depot: shot once no pirate is left (a building with a strength)
            if t.is_none() && m.kind == "depot" { t = s.buildings().into_iter().find(|b| s.strength_of(&b.hull) > 0.0); }
            // the outpost's gates, from its first room — the one by the place's mark (the second is the setting's room m off,
            // and its gates lead back: the bot never takes them)
            let gate_hull = s.combat().and_then(|x| x.get("gate")).and_then(Val::as_str).unwrap_or("").to_string();
            let room1 = s.my_place().is_none_or(|p| s.distance_to_point(p.pos) < AT_PLACE);
            let gate = (t.is_none() && room1 && m.kind == "outpost" && m.site.as_ref().is_some_and(|x| x.open)).then(|| s.buildings().into_iter().find(|b| b.hull == gate_hull)).flatten();
            let range = s.weapons().iter().filter_map(|w| s.type_of(w.str("type")).and_then(|t| t.get("range")).and_then(Val::as_f64)).reduce(f64::min).unwrap_or(10_000.0);
            let close = s.setting("pirates").and_then(|p| p.get("orbit")).and_then(Val::as_f64).unwrap_or(1500.0);
            let orbit = (range * ORBIT_K).min(close).round();
            let gate_range = s.combat().and_then(|x| x.get("gateRange")).and_then(Val::as_f64).unwrap_or(2500.0);
            (t, gate, orbit, gate_range)
        };
        self.repairs(c).await?;
        if let Some(g) = gate {
            return self.through_gate(c, &g, gate_range).await;
        }
        let Some(t) = target else {
            // nobody to shoot: the next wave, the miners' raid, the server's word that it is done
            self.wait_fight(c, |s| !s.pirates().is_empty() || s.mission().is_none_or(|m| m.done()), self.game(15.0)).await?;
            return Ok(());
        };
        let id = t.id;
        if !c.state().is_locked(id) {
            // beyond the lock's range (a wave comes in from afar): closer first, on the orbit it is shot from
            let far = {
                let s = c.state();
                let lock = s.type_of(&s.hull()).and_then(|h| h.get("lockRange")).and_then(Val::as_f64).unwrap_or(30_000.0);
                (s.distance_to(&t) > lock * 0.95).then_some(lock * 0.9)
            };
            if let Some(near) = far {
                c.call("Ship", "orbit", val!({ "target": id, "range": orbit })).await?;
                let key = t.key.clone();
                self.wait_whole(c, move |s| s.thing(&key).is_none_or(|x| s.distance_to(&x) <= near), self.game(60.0), Look::Near(t.key.clone(), near)).await?;
                return Ok(());
            }
            if let Err(e) = c.call("Ship", "lock", val!({ "target": id })).await {
                if !e.is(err::TOO_MANY_TARGETS) { return Err(e.into()); }
                let others: Vec<u32> = c.state().targets().iter().map(|t| t.0).filter(|&x| x != id).collect();
                for x in others { let _ = c.call("Ship", "unlock", val!({ "target": x })).await; }
                c.call("Ship", "lock", val!({ "target": id })).await?;
            }
            let key = t.key.clone();
            self.wait_fight(c, move |s| s.is_locked(id) || s.thing(&key).is_none(), self.game(15.0)).await?;
            if !c.state().is_locked(id) { return Ok(()); }
            self.summary.locked += 1;
        }
        let nav_on = { let s = c.state(); s.me().and_then(|me| s.mirror.ship(me)).is_some_and(|x| x.craft.nav.target == Some(id)) };
        if !nav_on { c.call("Ship", "orbit", val!({ "target": id, "range": orbit })).await?; }
        // a gun on another target is switched off first (an active module keeps its target; it stops as its cycle ends),
        // then on at this one; one stopping on this target goes on
        let (start, stop): (Vec<u32>, Vec<u32>) = {
            let s = c.state();
            let on_it = |w: &&ray_client::Obj| w.int("target") == Some(id as i64);
            let ws = s.weapons();
            (ws.iter().filter(|w| !w.flag("active") || (w.flag("stopping") && on_it(w))).map(|w| w.id).collect(),
             ws.iter().filter(|w| w.flag("active") && !w.flag("stopping") && !on_it(w)).map(|w| w.id).collect())
        };
        for w in &stop { c.call(*w, "deactivate", Val::map()).await?; }
        for w in &start {
            if let Err(e) = c.call(*w, "activate", val!({ "target": id })).await {
                if e.is(ray_client::code::DISCONNECTED) { return Err(e.into()); }
            }
        }
        // till it is gone — or a better one is there: a pirate while it shoots a building, one that holds it
        let (key, building) = (t.key.clone(), c.state().is_building(&t.hull));
        self.wait_fight(c, move |s| s.thing(&key).is_none() || (building && !s.pirates().is_empty()) || s.held_by().is_some_and(|h| h.id != id), self.game(ROUND)).await?;
        if c.state().thing(&t.key).is_none() {
            self.summary.kills += 1;
            self.say(format!("Сбит: «{}»", t.name));
        }
        Ok(())
    }

    // the repairs on while the ship is hurt (off when it is whole: they cost nothing, but a whole ship needs none)
    async fn repairs(&mut self, c: &Client) -> Result<(), Stop> {
        let (hurt, off): (bool, Vec<u32>) = {
            let s = c.state();
            (s.strength().is_some_and(|x| x < 0.95), s.repairs().iter().filter(|r| !r.flag("active") || r.flag("stopping")).map(|r| r.id).collect())
        };
        if !hurt { return Ok(()); }
        for r in off { let _ = c.call(r, "activate", Val::map()).await; }
        Ok(())
    }

    // the outpost's gates: near them, then through (the server says why not, in its words)
    async fn through_gate(&mut self, c: &Client, g: &Thing, range: f64) -> Result<(), Stop> {
        let d = c.state().distance_to(g);
        if d > range * 0.8 {
            self.say(format!("Первая комната чиста — лечу к воротам «{}», {:.1} км", g.name, d / 1000.0));
            c.call("Ship", "approach", val!({ "target": g.id })).await?;
            let key = g.key.clone();
            self.wait_whole(c, move |s| s.thing(&key).is_none_or(|t| s.distance_to(&t) <= range * 0.8), self.game(120.0), Look::Near(g.key.clone(), range * 0.8)).await?;
        }
        match c.call("Ship", "gate", val!({ "gate": g.id })).await {
            Ok(_) => {
                self.summary.gates += 1;
                self.say("Прошёл ворота — вторая комната");
                // there: the first room's gates out of sight, the second's in it
                let key = g.key.clone();
                let far = |s: &State| s.my_place().is_some_and(|p| s.distance_to_point(p.pos) >= AT_PLACE);
                self.wait_whole(c, move |s| s.thing(&key).is_none() && far(s), self.game(30.0), Look::Tick).await?;
            }
            Err(e) if e.is(ray_client::code::DISCONNECTED) => return Err(e.into()),
            Err(e) => {
                self.say(format!("Ворота: {}", e.message));
                self.wait_fight(c, |s| !s.pirates().is_empty(), self.game(5.0)).await?;
            }
        }
        Ok(())
    }

    // The strength ran low: off to the mission's clan's station (else home) — a dock repairs it —, the modules off; held
    // by a scrambler — it shoots on at it till it is free. The ship lost — its pilot wakes docked at home.
    pub(crate) async fn retreat(&mut self, c: &Client, home: &str, why: &str) -> Result<(), Stop> {
        self.summary.retreats += 1;
        let to = { let s = c.state(); Miner::station_of(&s, s.mission().as_ref(), home) };
        let out = WayOut::of(&c.state(), &to)?;
        self.say(format!("{why} — ухожу чиниться {}", out.text));
        let from = c.state().notice_seq;
        while !c.state().docked() {
            if self.stopped() { return Err(Stop::Done(STOPPED)); }
            let by = c.state().held_by();
            if let Some(h) = by {
                // (no warp while it holds: the guns at it)
                let (locked, idle): (bool, Vec<u32>) = { let s = c.state(); (s.is_locked(h.id), s.weapons().iter().filter(|w| !w.flag("active")).map(|w| w.id).collect()) };
                if locked { for w in idle { let _ = c.call(w, "activate", val!({ "target": h.id })).await; } }
                else { let _ = c.call("Ship", "lock", val!({ "target": h.id })).await; }
                self.wait_up_to(c, |s| s.docked() || s.held_by().is_none(), self.game(5.0)).await?;
                continue;
            }
            if !c.state().in_space() { self.wait_up_to(c, |s| s.docked() || s.in_space(), self.game(10.0)).await?; continue; }
            let sys = c.state().system_id().to_string();
            if !c.state().warping() {
                let out = WayOut::of(&c.state(), &to)?;
                if let Err(e) = out.go(c).await {
                    if e.is(ray_client::code::DISCONNECTED) { return Err(e.into()); }
                    self.say(format!("Не ухожу: {}", e.message));
                }
            }
            if !self.wait_up_to(c, |s| s.docked() || s.warping() || s.held_by().is_some() || s.system_id() != sys, self.game(60.0)).await? { continue; }
            if c.state().warping() { self.wait_as(c, |s| s.docked() || s.system_id() != sys || (s.in_space() && !s.warping()), self.game(600.0)).await?; }
        }
        let lost = c.state().notices.iter().any(|n| n.seq > from && n.key.starts_with("notice.lost"));
        self.hear(c);
        if lost { self.say("Корабль потерян в бою — пилот дома"); } else {
            self.summary.docked += 1;
            self.say("Причалил — корабль починен");
        }
        Ok(())
    }
}
