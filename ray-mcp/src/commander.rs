// The commander's tools: the account's pilots by large and rare orders. The bots (ray-miner's crew) fly them every second;
// the AI says what each is to do and reads what came of it, once in ten minutes to an hour. The limits are the player's,
// on the key, and the game's server keeps them: no tool here changes them.
use ray_client::{secs, CallError};
use ray_miner::crew::{Crew, Goal, Order};
use serde_json::{json, Value};
use std::time::Duration;

pub const INSTRUCTIONS: &str = "Два способа играть в «Луч». Главный — командир: crew показывает пилотов аккаунта и права ключа, order даёт пилоту цель \
(barge — вырастить нового пилота до добывающей баржи, mine — копать, fight — боевые задания, token — копить на жетон обучения), дальше пилота каждую секунду ведёт бот, \
а вы раз в 10–60 минут смотрите report и меняете приказы. Цель «новый пилот до баржи» — это один вызов order с goal=barge: книги, навыки, задания и покупки бот делает сам. \
Права и пределы ключа ставит игрок, их держит сервер: отказ key_limit не обходите, а скажите о нём игроку. Учится один пилот аккаунта (больше — по жетонам): кто, решает train. \
Второй способ — вести один корабль руками; пилота, у которого есть приказ, руками не ведите. ";

/// the longest a report waits for news, s; in a sandbox whose world waits for the commander — the longest it lets it go
const WAIT_MAX: f64 = 120.0;
const WAIT_LAB: f64 = 7200.0;

fn obj(props: Value, required: &[&str]) -> Value {
    let mut o = json!({ "type": "object", "properties": props, "additionalProperties": false });
    if !required.is_empty() { o["required"] = json!(required); }
    o
}

/// The tools: name, description, input schema.
pub fn tools() -> Vec<(&'static str, &'static str, Value)> {
    let pilot = json!({ "type": "string", "description": "имя пилота (или его id); «все» — всем пилотам аккаунта" });
    vec![
        ("crew", "Пилоты аккаунта: корабль, где он, что делает и учит, какой у него приказ; кто учится и сколько накоплено на жетон; что игрок разрешил этому ключу и сколько сегодня потрачено. Начинай с него.", obj(json!({}), &[])),
        ("order", "Дать пилоту цель; прежнюю она заменяет. Бот сам летает, берёт и сдаёт задания, уходит от пиратов. barge — вырастить до добывающей баржи: копает по заданиям, покупает и читает книги, учит навыки, покупает баржу и буры, потом копает на ней (около суток игры с нуля). mine — копать по заданиям, ничего не покупая. fight — вырастить бойца и брать боевые задания. token — копать, а деньги вносить на жетон обучения (нужен, когда учиться ждут несколько пилотов).",
            obj(json!({ "pilot": pilot, "goal": { "type": "string", "enum": ["barge", "mine", "fight", "token"], "description": "цель" },
                "belt": { "type": "string", "description": "копать только в этом поясе, например yarilo.b1 (по умолчанию — где велят агенты и ближе)" } }), &["pilot", "goal"])),
        ("dismiss", "Снять приказ: бот останавливается, корабль летит на домашнюю станцию.", obj(json!({ "pilot": pilot }), &["pilot"])),
        ("train", "Кто из пилотов учится: весь список по порядку, лишние сверх мест не принимаются. Очереди остальных ждут и ничего не теряют.",
            obj(json!({ "pilots": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 4, "description": "имена пилотов" } }), &["pilots"])),
        ("learn", "Поставить пилоту навык в очередь обучения; чего не хватает до него, сервер добавит сам. Для целей barge и fight не нужен: бот ставит навыки сам.",
            obj(json!({ "pilot": { "type": "string", "description": "имя пилота" }, "skill": { "type": "string", "description": "навык: «Добыча» или его id" }, "level": { "type": "integer", "minimum": 1, "maximum": 5, "description": "до какого уровня" } }), &["pilot", "skill", "level"])),
        ("report", "Что было с прошлого отчёта, по каждому пилоту с приказом: задания и деньги, привезённая руда, налёты и потери, покупки, что осталось до цели, отказы. Строки с «!» требуют внимания. С wait ждёт до стольких секунд и отвечает раньше, если случилось важное.",
            obj(json!({ "wait": { "type": "number", "minimum": 0, "maximum": WAIT_LAB, "description": "сколько ждать важного, с (по умолчанию 0 — ответить сразу; не больше 120). В песочнице, где мир ждёт бота (turns=1), это секунды мира: он идёт только во время этого ожидания, до 7200 за раз" } }), &[])),
    ]
}

/// A tool's work.
pub async fn run(crew: &Crew, name: &str, args: &Value) -> Result<String, CallError> {
    let word = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let bad = |m: &str| Err(CallError::own("bad_request", "", m));
    match name {
        "crew" => crew.overview().await,
        "order" => match Goal::of(&word("goal")) {
            Some(g) => crew.order(&word("pilot"), g, args.get("belt").and_then(Value::as_str)).await,
            None => bad("Цель — barge, mine, fight или token"),
        },
        "dismiss" => crew.dismiss(&word("pilot")).await,
        "train" => {
            let who: Vec<String> = args.get("pilots").and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            if who.is_empty() { bad("Кого учить: pilots — имена пилотов") } else { crew.train(&who).await }
        }
        "learn" => match args.get("level").and_then(Value::as_i64) {
            Some(l) => crew.learn(&word("pilot"), &word("skill"), l).await,
            None => bad("До какого уровня: level — число от 1 до 5"),
        },
        "report" => crew.report(args.get("wait").and_then(Value::as_f64).map(|w| secs(w.clamp(0.0, if crew.holds_world() { WAIT_LAB } else { WAIT_MAX }))).unwrap_or(Duration::ZERO)).await,
        _ => bad(&format!("Нет такого инструмента: {name}")),
    }
}

/// The orders in a file's text and back (RAY_ORDERS): [{ pilot, goal, belt }]
pub fn orders_text(o: &[Order]) -> String {
    let list: Vec<Value> = o.iter().map(|o| json!({ "pilot": o.pilot, "goal": o.goal.id(), "belt": o.belt })).collect();
    serde_json::to_string_pretty(&list).unwrap_or_default() + "\n"
}
pub fn orders_of(text: &str) -> Vec<Order> {
    let list: Vec<Value> = serde_json::from_str(text).unwrap_or_default();
    list.iter().filter_map(|v| Some(Order { pilot: v.get("pilot")?.as_str()?.to_string(), goal: Goal::of(v.get("goal")?.as_str()?)?, belt: v.get("belt").and_then(Value::as_str).map(str::to_string) })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orders_kept_in_a_file_come_back_as_they_were_and_a_broken_file_is_no_orders() {
        let o = vec![Order { pilot: "Сокол-101".into(), goal: Goal::Barge, belt: None }, Order { pilot: "Кречет-7".into(), goal: Goal::Mine, belt: Some("yarilo.b1".into()) }];
        assert_eq!(orders_of(&orders_text(&o)), o);
        assert_eq!(orders_of("не json"), vec![]);
    }
}
