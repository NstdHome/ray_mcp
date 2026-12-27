// A pilot's ship as a set of tools for an AI: their descriptions (JSON Schema) and their work over a connection to the game
// (ray-client). The MCP server (main.rs) offers them; the answers are short text in Russian for the model to read. The
// same tools, names, arguments and answers as ray_mcp's TypeScript ones were (ts/src/tools.ts).
use crate::format::{dist_text, int, pct_text, vol_text};
use ray_client::{secs, CallError, Client, State, Thing};
use ray_proto::motion::Mode;
use ray_proto::Val;
use serde_json::{json, Value};
use std::time::Duration;

pub const INSTRUCTIONS: &str = "Инструменты управляют кораблём пилота в космической игре «Луч». Начинай со status; id целей бери из look_around. \
Добыча: undock → warp_to к поясу (kind=belt) → approach к астероиду ближе 12 км → lock → activate_drills → wait, пока трюм не наполнится → dock → unload. \
Приказы исполняются на следующем тике (раз в секунду): после варпа, подлёта и причаливания — wait.";

// the game's notices after which the drills stand: a module stopped by the game (cargo full, the rock mined out, the target lost)
const STOPPED: [&str; 2] = ["notice.module_stopped", "notice.target_lost"];
// the flight's modes as the tools say them
const MODES: [&str; 7] = ["Стоп", "Разгон", "Сближение", "Орбита", "Дистанция", "Варп", "Курс"];

fn kind_word(k: &str) -> &str {
    match k {
        "asteroid" => "астероид",
        "ship" => "корабль",
        "station" => "станция",
        "belt" => "пояс",
        "gate" => "ворота",
        "planet" => "планета",
        "star" => "звезда",
        "wreck" => "обломки",
        _ => k,
    }
}
// a system's security in words: «0,6»
fn sec_text(s: &State, system: &str) -> String { s.security_of(system).map(|x| format!("{x:.1}").replace('.', ",")).unwrap_or_else(|| "неизвестна".into()) }
// a ship's strength in words, when it is not whole: «, щит 40 %, броня 100 %, корпус 100 %»
fn hp_text(hp: ray_proto::protocol::Hp) -> String {
    if hp.iter().all(|x| *x >= 1.0) { return String::new(); }
    let p = |x: f32| (x * 100.0).round() as i64;
    format!(", щит {} %, броня {} %, корпус {} %", p(hp[0]), p(hp[1]), p(hp[2]))
}

fn obj(props: Value, required: &[&str]) -> Value {
    let mut o = json!({ "type": "object", "properties": props, "additionalProperties": false });
    if !required.is_empty() { o["required"] = json!(required); }
    o
}

/// The tools: name, description, input schema.
pub fn tools() -> Vec<(&'static str, &'static str, Value)> {
    let target = json!({ "type": ["string", "integer"], "description": "id цели: из look_around или status (астероид или корабль — число, станция «yarilo.st1», пояс «yarilo.b1»…)" });
    vec![
        ("status", "Состояние пилота и корабля: где он (на станции или в космосе, что рядом), полёт и скорость, захваченные цели, модули, трюм, домашняя станция и новые сообщения игры. Начинай с него.", obj(json!({}), &[])),
        ("look_around", "Ближайшие объекты этой системы с расстояниями до поверхности: астероиды (руда и запас), корабли, станции, пояса астероидов, ворота в другие системы, планеты. Их id годятся для остальных инструментов.",
            obj(json!({ "kind": { "type": "string", "enum": ["all", "asteroid", "ship", "station", "belt", "gate", "planet", "star"], "description": "что показать (по умолчанию all)" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "сколько объектов (по умолчанию 10)" } }), &[])),
        ("undock", "Отстыковаться от станции и выйти в космос.", obj(json!({}), &[])),
        ("dock", "Причалить к станции: в дальности — сразу, рядом — подлёт, далеко — варп и причаливание по прилёте (потом wait). Без station — к домашней станции.",
            obj(json!({ "station": { "type": ["string", "integer"], "description": "id станции, например yarilo.st1 (по умолчанию — домашняя)" } }), &[])),
        ("jump", "Прыжок через ворота в другую систему: корабль сам долетит до ворот и прыгнет (потом wait). to — ворота («lada.g2») или система («veles»): до далёкой системы — первые ворота пути, дальше снова jump. Чем ниже безопасность системы, тем чаще там пираты; ниже 0,5 стража не помогает.",
            obj(json!({ "to": { "type": "string", "description": "id ворот из look_around (kind=gate) или id системы: они в status" } }), &["to"])),
        ("warp_to", "Варп к объекту: пояс астероидов, станция, планета, далёкий астероид. Ближе 150 км варп не работает — тогда approach. Варп начинается, когда корабль разгонится и повернёт (несколько секунд); дальше — wait.",
            obj(json!({ "target": target, "distance": { "type": "number", "minimum": 0, "maximum": 100000, "description": "выйти из варпа на столько метров раньше (по умолчанию 0)" } }), &["target"])),
        ("approach", "Лететь к объекту и остановиться у него (в 50 м от поверхности). Чтобы бур достал астероид, нужно быть ближе 12 км.", obj(json!({ "target": target }), &["target"])),
        ("orbit", "Кружить вокруг объекта на заданном расстоянии.",
            obj(json!({ "target": target, "range": { "type": "number", "minimum": 0, "maximum": 200000, "description": "расстояние, м (по умолчанию 5000)" } }), &["target"])),
        ("stop", "Остановить корабль.", obj(json!({}), &[])),
        ("lock", "Захватить цель (астероид или корабль): без захвата буры не включаются. Ждёт конца захвата (около 2 с). Дальность захвата — в status.", obj(json!({ "target": target }), &["target"])),
        ("activate_drills", "Включить все буры по захваченному астероиду (бур достаёт на 12 км). Без target — по первой захваченной цели. Буры работают циклами и сами встают, когда трюм полон или камень кончился.",
            obj(json!({ "target": { "type": ["string", "integer"], "description": "id захваченного астероида (по умолчанию — первый захваченный)" } }), &[])),
        ("deactivate_modules", "Выключить все работающие модули (бур доработает текущий цикл).", obj(json!({}), &[])),
        ("cargo", "Что в трюме, а на станции — и в ангаре: предметы, количество, объём.", obj(json!({}), &[])),
        ("unload", "Только на станции: переложить всю руду из трюма в ангар станции.", obj(json!({}), &[])),
        ("wait", "Подождать до N секунд, пока корабль летит, варпит или копает. Вернётся раньше, если трюм заполнился, корабль причалил или вышел из варпа. Отвечает сообщениями игры и кратким состоянием.",
            obj(json!({ "seconds": { "type": "number", "minimum": 1, "maximum": 120, "description": "сколько ждать, с" } }), &["seconds"])),
    ]
}

fn own(code: &str, message: impl Into<String>) -> CallError { CallError::own(code, "", message) }
// an argument as a thing's key: a text as it is, a number as its digits
fn key_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The tools' work over a connection: remembers which of the game's notices it has shown.
pub struct ShipTools {
    pub client: Client,
    seen: u64,
}

impl ShipTools {
    pub fn new(client: Client) -> ShipTools { ShipTools { client, seen: 0 } }

    pub async fn run(&mut self, name: &str, args: &Value) -> Result<String, CallError> {
        let c = self.client.clone();
        if c.state().pilot().is_none() || c.state().ship().is_none() { return Err(own("no_pilot", "Бот не вошёл пилотом")); }
        match name {
            "status" => Ok(self.status()),
            "look_around" => Ok(self.look_around(args.get("kind").and_then(Value::as_str).unwrap_or("all"), args.get("limit").and_then(Value::as_f64).unwrap_or(10.0))),
            "undock" => {
                let (st, name) = {
                    let s = c.state();
                    if !s.docked() { return Ok(format!("Корабль уже в космосе.\n{}", self.brief())); }
                    let st = s.station().unwrap();
                    (st.id, st.str("name").to_string())
                };
                c.call(st, "undock", Val::map()).await?;
                c.until(State::in_space, secs(15.0)).await?;
                Ok(format!("Отстыковались от «{name}», корабль в космосе.\n{}", self.brief()))
            }
            "dock" => {
                let st = {
                    let s = c.state();
                    let which = key_of(args.get("station")).or_else(|| s.home_key().filter(|h| s.is_here(h)).or_else(|| s.home_station().map(|h| h.key))).unwrap_or_default();
                    if !s.is_here(&which) && s.place_name(&which) != which {
                        return Err(own("no_target", format!("Станция «{}» в другой системе — «{}»: сначала jump", s.place_name(&which), s.place_name(ray_client::system_of(&which)))));
                    }
                    let st = s.celestial(&which).filter(|x| x.kind == "station").ok_or_else(|| own("no_target", format!("Нет станции «{which}»: станции — в look_around kind=station")))?;
                    if s.docked() { return Ok(format!("Уже на станции «{}».", s.station().unwrap().str("name"))); }
                    st
                };
                let d = self.distance(&st.key);
                c.call("Ship", "dock", ray_client::val!({ "station": st.id })).await?;
                if c.wait(State::docked, secs(3.0)).await { return Ok(format!("Причалили: «{}».", st.name)); }
                let how = if d > self.warp_min() { "разгон, варп и причаливание по прилёте" } else { "подлёт и причаливание" };
                Ok(format!("Курс на «{}» ({}): {how}. Ждите (wait).", st.name, dist_text(d)))
            }
            "jump" => {
                let to = key_of(args.get("to")).unwrap_or_default();
                let (g, next, left) = {
                    let s = c.state();
                    let gate = |key: &str| s.celestial(key).filter(|x| x.kind == "gate");
                    let lead = |key: &str| s.content("gate").iter().find(|x| x.get("id").and_then(Val::as_str) == Some(key)).and_then(|x| x.get("to")).and_then(Val::as_str).map(|t| ray_client::system_of(t).to_string()).unwrap_or_default();
                    match gate(&to) {
                        Some(g) => { let n = lead(&g.key); (g, n, 1) }
                        None => {
                            if s.security_of(&to).is_none() { return Err(own("no_target", format!("Нет ни ворот, ни системы «{to}»: ворота — в look_around kind=gate, системы — в status"))); }
                            let way = s.route(&to).ok_or_else(|| own("no_target", format!("В систему «{}» дороги нет: или нет ворот, или ключу туда нельзя", s.place_name(&to))))?;
                            let Some(g) = way.first().and_then(|k| gate(k)) else { return Ok(format!("Корабль уже в системе «{}».", s.place_name(&to))); };
                            let n = lead(&g.key);
                            (g, n, way.len())
                        }
                    }
                };
                let d = self.distance(&g.key);
                c.call("Ship", "jump", ray_client::val!({ "gate": g.id })).await?;
                let there = next.clone();
                let (name, sec) = { let s = c.state(); (s.place_name(&next), sec_text(&s, &next)) };
                if c.wait(move |s| s.system_id() == there && s.in_space(), secs(3.0)).await { return Ok(format!("Прыгнули: система «{name}», безопасность {sec}.\n{}", self.brief())); }
                Ok(format!("Летим к воротам «{}» ({}), за ними система «{name}», безопасность {sec}; прыжков осталось: {left}. Ждите (wait).", g.name, dist_text(d)))
            }
            "warp_to" => {
                let t = self.thing(args.get("target"))?;
                let d = self.distance(&t.key);
                c.call("Ship", "warpTo", ray_client::val!({ "target": t.id, "distance": args.get("distance").and_then(Value::as_f64).unwrap_or(0.0) })).await?;
                Ok(format!("Разгон для варпа к «{}» ({}). Варп начнётся, когда корабль наберёт скорость и повернёт; дальше — wait.", t.name, dist_text(d)))
            }
            "approach" => {
                let t = self.thing(args.get("target"))?;
                c.call("Ship", "approach", ray_client::val!({ "target": t.id })).await?;
                Ok(format!("Летим к «{}» ({}), до него {}.", t.name, t.key, dist_text(self.distance(&t.key))))
            }
            "orbit" => {
                let t = self.thing(args.get("target"))?;
                let r = args.get("range").and_then(Value::as_f64).filter(|r| *r > 0.0).unwrap_or(5000.0);
                c.call("Ship", "orbit", ray_client::val!({ "target": t.id, "range": r })).await?;
                Ok(format!("Орбита вокруг «{}» на {}; сейчас до него {}.", t.name, dist_text(r), dist_text(self.distance(&t.key))))
            }
            "stop" => {
                c.call("Ship", "stop", Val::map()).await?;
                Ok("Стоп: корабль тормозит.".into())
            }
            "lock" => {
                let t = self.thing(args.get("target"))?;
                c.call("Ship", "lock", ray_client::val!({ "target": t.id })).await?;
                let lt = c.state().ship().and_then(|s| s.get("stats")).and_then(|s| s.get("lockTime")).and_then(Val::as_f64).unwrap_or(2.0);
                let id = t.id;
                if c.wait(move |s| s.is_locked(id), secs(lt + 5.0)).await { Ok(format!("Захвачено: «{}» ({}).", t.name, t.key)) } else { Ok(format!("Захват «{}» ещё идёт или сорвался — посмотрите status.", t.name)) }
            }
            "activate_drills" => self.activate_drills(key_of(args.get("target"))).await,
            "deactivate_modules" => {
                let on: Vec<u32> = c.state().modules().iter().filter(|m| m.flag("active") && !m.flag("stopping")).map(|m| m.id).collect();
                for &m in &on { c.call(m, "deactivate", Val::map()).await?; }
                Ok(if on.is_empty() { "Работающих модулей нет.".into() } else { format!("Выключаю модулей: {} (бур доработает текущий цикл).", on.len()) })
            }
            "cargo" => Ok(self.cargo_text(true)),
            "unload" => {
                let (cargo, hangar, ore, station) = {
                    let s = c.state();
                    let (Some(cargo), Some(hangar)) = (s.cargo().filter(|_| s.docked()), s.hangar()) else { return Err(own("in_space", "Выгружать можно только на станции — сначала dock")) };
                    let ore: Vec<String> = State::items(Some(cargo)).into_iter().filter(|(_, ty, _)| s.type_of(ty).and_then(|t| t.get("cat")).and_then(Val::as_str) == Some("ore")).map(|(id, ..)| id).collect();
                    (cargo.id, hangar.id, ore, s.station().map(|x| x.str("name").to_string()).unwrap_or_default())
                };
                if ore.is_empty() { return Ok("Руды в трюме нет.".into()); }
                let r = c.call(cargo, "move", ray_client::val!({ "items": ore, "to": hangar })).await?;
                let moved = r.get("moved").and_then(Val::as_f64).unwrap_or(0.0);
                Ok(format!("В ангар «{station}» переложено {} ед. руды.\n{}", int(moved), self.cargo_text(true)))
            }
            "wait" => Ok(self.wait(args.get("seconds").and_then(Value::as_f64).unwrap_or(10.0)).await),
            _ => Err(own("no_method", format!("Нет такого инструмента: {name}"))),
        }
    }

    fn warp_min(&self) -> f64 { self.client.state().setting("rules").and_then(|r| r.get("warpMin")).and_then(Val::as_f64).unwrap_or(150_000.0) }
    fn distance(&self, key: &str) -> f64 {
        let s = self.client.state();
        s.thing(key).map(|t| s.distance_to(&t)).unwrap_or(f64::INFINITY)
    }

    /// a target by its key: a thing in view or a celestial; none — a plain error
    fn thing(&self, v: Option<&Value>) -> Result<Thing, CallError> {
        let key = key_of(v).unwrap_or_default();
        self.client.state().thing(&key).ok_or_else(|| own("no_target", format!("Нет цели «{key}» — возьмите id из look_around")))
    }

    fn describe(s: &State, t: &Thing) -> String {
        match t.kind.as_str() {
            "asteroid" => format!("астероид «{}», {} ед.", t.name, int(t.qty as f64)),
            // (a pilot's by its name; the world's own have none: a pirate, a mission's building, a clan's miner)
            "ship" => {
                let (hull, hp) = (s.type_name(&t.hull), t.hp.map(hp_text).unwrap_or_default());
                if s.is_pirate(&t.hull) { format!("пиратский корабль «{hull}»{hp}") }
                else if s.is_building(&t.hull) { format!("постройка «{hull}»{hp}") }
                else if t.name == hull { format!("корабль клана «{hull}»{hp}") }
                else { format!("корабль «{hull}» пилота {}{hp}", t.name) }
            }
            "wreck" => format!("обломки «{}» пилота {}", s.type_name(&t.hull), t.name),
            k => format!("{} «{}»", kind_word(k), t.name),
        }
    }

    pub fn look_around(&self, kind: &str, limit: f64) -> String {
        let s = self.client.state();
        if s.origin().is_none() { return "Корабль не в космосе и не на станции.".into(); }
        let n = limit.clamp(1.0, 50.0) as usize;
        let me = s.me().map(|m| m.to_string());
        let here = s.station().and_then(|st| st.int("id")).map(|i| i.to_string());
        let here_key = here.as_ref().and_then(|h| s.celestial(h)).map(|c| c.key);
        let mut list: Vec<(Thing, f64)> = s.things().into_iter()
            .filter(|t| Some(&t.key) != me.as_ref() && Some(&t.key) != here_key.as_ref() && (kind == "all" || kind.is_empty() || t.kind == kind))
            .map(|t| { let d = s.distance_to(&t); (t, d) })
            .collect();
        list.sort_by(|a, b| a.1.total_cmp(&b.1));
        list.truncate(n);
        let head = if s.docked() { format!("На станции «{}»; расстояния — от неё.", s.station().unwrap().str("name")) } else { format!("Вокруг корабля (ближайшие {}):", list.len()) };
        if list.is_empty() {
            return format!("{head}\nНичего не видно{}.", if kind != "all" && !kind.is_empty() { format!(" ({})", kind_word(kind)) } else { String::new() });
        }
        let lines: Vec<String> = list.iter().map(|(t, d)| format!("{} · {} · {}", t.key, ShipTools::describe(&s, t), dist_text(*d))).collect();
        format!("{head}\n{}", lines.join("\n"))
    }

    async fn activate_drills(&mut self, target: Option<String>) -> Result<String, CallError> {
        let c = self.client.clone();
        let (drills, tid) = {
            let s = c.state();
            let drills: Vec<(u32, bool, Option<i64>)> = s.drills().iter().map(|m| (m.id, m.flag("active") && !m.flag("stopping"), m.int("target"))).collect();
            if drills.is_empty() { return Err(own("no_item", "На корабле нет буров")); }
            let tid = target.or_else(|| s.targets().iter().find(|(id, l)| *l && s.mirror.rocks.contains_key(id)).map(|(id, _)| id.to_string()));
            (drills, tid.ok_or_else(|| own("not_locked", "Нет захваченного астероида: сначала lock"))?)
        };
        let t = self.thing(Some(&Value::String(tid.clone())))?;
        let mut errors: Vec<String> = vec![];
        let mut asked = 0;
        for &(m, on, at) in &drills {
            if on && at == Some(t.id as i64) { continue; }
            match c.call(m, "activate", ray_client::val!({ "target": t.id })).await {
                Ok(_) => asked += 1,
                Err(e) => { if !errors.contains(&e.message) { errors.push(e.message); } }
            }
        }
        let id = t.id as i64;
        let on = move |s: &State| s.drills().iter().filter(|m| m.flag("active") && !m.flag("stopping") && m.int("target") == Some(id)).count();
        let want = drills.len() - errors.len();
        if asked > 0 { c.wait(move |s| on(s) >= want, secs(3.0)).await; }
        let (n, range) = {
            let s = c.state();
            let range = s.drills().iter().filter_map(|m| s.type_of(m.str("type")).and_then(|t| t.get("range")).and_then(Val::as_f64)).fold(f64::INFINITY, f64::min);
            (on(&s), range)
        };
        let mut out = format!("Буры работают: {n} из {} по «{}» ({}), до него {}, дальность бура {}.", drills.len(), t.name, t.key, dist_text(self.distance(&t.key)), dist_text(range));
        if !errors.is_empty() { out += &format!("\nНе включились: {}", errors.join("; ")); }
        Ok(out)
    }

    pub fn cargo_text(&self, with_hangar: bool) -> String {
        let s = self.client.state();
        let items = |inv| {
            let l: Vec<String> = State::items(inv).iter().map(|(_, ty, q)| {
                let v = s.type_of(ty).and_then(|t| t.get("volume")).and_then(Val::as_f64).unwrap_or(0.0) * *q as f64;
                format!("{} × {} ({})", s.type_name(ty), int(*q as f64), vol_text(v))
            }).collect();
            if l.is_empty() { "пусто".to_string() } else { l.join(", ") }
        };
        let mut out = format!("Трюм: {} из {} ({}): {}", vol_text(s.volume_of(s.cargo())), vol_text(s.cargo_capacity()), pct_text(s.cargo_fill()), items(s.cargo()));
        if with_hangar && s.docked() {
            if let Some(h) = s.hangar() { out += &format!("\nАнгар «{}»: {}", s.station().unwrap().str("name"), items(Some(h))); }
        }
        out
    }

    fn new_notices(&mut self) -> Vec<String> {
        let s = self.client.state();
        let mut out: Vec<String> = s.notices.iter().filter(|n| n.seq > self.seen).map(|n| n.text.clone()).collect();
        if out.len() > 8 { out.drain(..out.len() - 8); }
        self.seen = s.notice_seq;
        out
    }

    /// where the ship is, a line
    fn place(s: &State) -> String {
        if s.docked() {
            let st = s.station().unwrap();
            return format!("на станции «{}» ({})", st.str("name"), st.int("id").and_then(|i| s.celestial(&i.to_string())).map(|c| c.key).unwrap_or_default());
        }
        let Some(me) = s.me().and_then(|m| s.mirror.ship(m)) else { return "в космосе (корабль ещё не в обзоре)".into() };
        if me.craft.nav.mode == Mode::Warp {
            let t = me.craft.nav.target.and_then(|id| s.things().into_iter().find(|t| t.id == id));
            return format!("в варпе{}", t.map(|t| format!(" → «{}»", t.name)).unwrap_or_default());
        }
        let (pos, r) = (me.craft.pos, me.craft.radius);
        let near = s.celestials().into_iter().filter(|c| c.kind != "star").map(|c| { let d = ray_client::surface(pos, r, c.pos, c.radius); (c, d) }).min_by(|a, b| a.1.total_cmp(&b.1));
        let near = near.map(|(c, d)| format!(", ближе всего «{}» ({}) — {}", c.name, c.key, dist_text(d))).unwrap_or_default();
        format!("в космосе{near}; астероидов в обзоре: {}", s.asteroids().len())
    }

    pub fn brief(&self) -> String {
        let s = self.client.state();
        let mut parts = vec![format!("Где: {}", ShipTools::place(&s))];
        if let Some(me) = s.me().and_then(|m| s.mirror.ship(m)).filter(|m| m.craft.nav.mode != Mode::Warp) {
            let v = me.craft.vel;
            let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let t = me.craft.nav.target.map(|t| format!(" → {t}")).unwrap_or_default();
            parts.push(format!("Полёт: {}{t}, {} из {} м/с", MODES[me.craft.nav.mode as usize], int(speed), int(me.craft.vmax)));
        }
        parts.push(format!("Трюм: {}", pct_text(s.cargo_fill())));
        parts.join("\n")
    }

    pub fn status(&mut self) -> String {
        let mut lines = vec![];
        let brief = self.brief();
        {
            let s = self.client.state();
            let p = s.pilot().unwrap();
            let race = p.str("race");
            let race = if race.is_empty() { "не выбрана".to_string() } else { s.content("race").iter().find(|r| r.get("id").and_then(Val::as_str) == Some(race)).and_then(|r| r.get("name")).and_then(Val::as_str).unwrap_or(race).to_string() };
            let home = s.home_key().or_else(|| s.home_station().map(|h| h.key)).map(|h| format!("«{}» ({h})", s.celestial(&h).map(|x| x.name).unwrap_or_else(|| s.place_name(&h)))).unwrap_or_else(|| "неизвестен".into());
            lines.push(format!("Пилот: {}, раса: {race}; дом — {home}", p.str("name")));
            let sys = s.system_id().to_string();
            let others: Vec<String> = s.content("system").iter().filter_map(|x| x.get("id").and_then(Val::as_str)).filter(|k| *k != sys)
                .map(|k| format!("«{}» ({k}, {}{})", s.place_name(k), sec_text(&s, k), s.route(k).map(|w| format!(", прыжков {}", w.len())).unwrap_or_else(|| ", ключу нельзя".into()))).collect();
            lines.push(format!("Система: «{}» ({sys}), безопасность {}{}", s.place_name(&sys), sec_text(&s, &sys), if others.is_empty() { String::new() } else { format!("; другие: {}", others.join(", ")) }));
            lines.extend(brief.lines().filter(|l| !l.starts_with("Трюм")).map(str::to_string));
            let ship = s.ship().unwrap();
            let stat = |k: &str| ship.get("stats").and_then(|x| x.get(k)).and_then(Val::as_f64).unwrap_or(0.0);
            lines.push(format!("Корабль: «{}» ({}); захват до {}, целей до {}", ship.str("name"), ship.str("hull"), dist_text(stat("lockRange")), int(stat("maxTargets"))));
            let targets: Vec<String> = s.targets().iter().map(|(id, l)| {
                let d = s.thing(&id.to_string()).map(|t| format!(", {}", dist_text(s.distance_to(&t)))).unwrap_or_default();
                format!("{id} — {}{d}", if *l { "захвачена" } else { "захватывается" })
            }).collect();
            lines.push(format!("Цели: {}", if targets.is_empty() { "нет".into() } else { targets.join("; ") }));
            let mods: Vec<String> = s.modules().iter().enumerate().map(|(i, m)| {
                let what = if m.flag("active") { if m.flag("stopping") { "выключается".to_string() } else { format!("работает{}", m.int("target").map(|t| format!(" по {t}")).unwrap_or_default()) } } else { "выключен".into() };
                format!("#{i} {} — {what}", s.type_name(m.str("type")))
            }).collect();
            lines.push(format!("Модули: {}", if mods.is_empty() { "нет".into() } else { mods.join("; ") }));
        }
        lines.push(self.cargo_text(false));
        let news = self.new_notices();
        if !news.is_empty() { lines.push(format!("Сообщения игры: {}", news.join(" | "))); }
        lines.join("\n")
    }

    pub async fn wait(&mut self, seconds: f64) -> String {
        let c = self.client.clone();
        // (by the bot's clock: a sandbox that waits for it goes on only while it waits — seconds of its world)
        let (clock, seconds) = (c.clock().clone(), seconds.clamp(1.0, if c.clock().takes_turns() { 3600.0 } else { 120.0 }));
        let t0 = clock.now();
        let end = t0 + seconds * clock.pace();
        let (docked0, seq0, full0, mut warped) = {
            let s = c.state();
            (s.docked(), s.notice_seq, s.cargo_fill() >= 0.999, s.warping())
        };
        let mut reason = "";
        while clock.now() < end && !c.closed() {
            {
                let s = c.state();
                if s.docked() != docked0 { reason = if s.docked() { "корабль причалил" } else { "корабль в космосе" }; }
                else if s.warping() { warped = true; }
                else if warped && s.me().is_some() { reason = "варп окончен"; }
                if reason.is_empty() && s.notices.iter().any(|n| n.seq > seq0 && STOPPED.contains(&n.key.as_str())) { reason = "буры остановились"; }
                if reason.is_empty() && !full0 && s.cargo_fill() >= 0.999 { reason = "трюм полон"; }
            }
            if !reason.is_empty() { break; }
            c.sleep(Duration::from_millis(200).min(clock.wait_for(end - clock.now()))).await;
        }
        let took = (clock.now() - t0).round();
        format!("Прошло {} с{}.\n{}", int(took), if reason.is_empty() { String::new() } else { format!(" — {reason}") }, self.status())
    }
}
