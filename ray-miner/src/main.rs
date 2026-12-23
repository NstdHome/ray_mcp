// The bot as a program: ray-miner [--once] [--full 0.5] [--keep 0.7] [--max-seconds 600] [--belt yarilo.b1] [--no-missions]
//   [--hide 60] [--rest 600] [--fight] [--kinds clear,guard] [--retreat 0.4] [--no-grow] [--ahead] [--no-tokens]
//   (--fight: its work is the agents' combat missions — it mines and grows the pilot till it flies a fighter's ship;
//   --kinds: the combat missions it asks for in turn; --retreat: the share of its strength at which it goes to be
//   repaired; --no-grow: no books, skills, ships or modules bought; --ahead: a barge not on sale yet is learnt for too;
//   --no-tokens: no money into the account's saving for a training's token)
//   (--keep: the share of the drill's range it keeps from the rock; --no-missions: no agents' missions, any ore, home only;
//   --hide: away from a raid, the seconds it stays docked before it flies again; --rest: no rocks in the belts it may
//   mine, the seconds it waits docked before it looks again)
//   RAY_URL (ws://127.0.0.1:8771/ws; a site — wss://…/ws), RAY_KEY (Профиль → Ключи API), RAY_PILOT (a name or an id),
//   RAY_LANG (the game's words: ru, en). The exit code: 0 — done as asked, 1 — refused for good, 2 — no key.
use ray_miner::{Miner, MinerOptions, Work, HIDE, KEEP, REST, RETREAT};

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let o = MinerOptions {
        url: env("RAY_URL").unwrap_or_else(|| MinerOptions::default().url),
        key: env("RAY_KEY").unwrap_or_default(),
        pilot: env("RAY_PILOT"),
        belt: opt("--belt").or_else(|| env("RAY_BELT")),
        full: opt("--full").and_then(|f| f.parse().ok()).unwrap_or(0.95),
        once: args.iter().any(|a| a == "--once"),
        max: opt("--max-seconds").and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0).map(std::time::Duration::from_secs_f64),
        lang: env("RAY_LANG"),
        keep: opt("--keep").and_then(|f| f.parse().ok()).unwrap_or(KEEP),
        claims: Default::default(),
        missions: !args.iter().any(|a| a == "--no-missions"),
        hide: opt("--hide").and_then(|s| s.parse::<f64>().ok()).filter(|s| *s >= 0.0).map(std::time::Duration::from_secs_f64).unwrap_or(HIDE),
        rest: opt("--rest").and_then(|s| s.parse::<f64>().ok()).filter(|s| *s >= 0.0).map(std::time::Duration::from_secs_f64).unwrap_or(REST),
        work: if args.iter().any(|a| a == "--fight") { Work::Fight } else { Work::Mine },
        grow: !args.iter().any(|a| a == "--no-grow"),
        ahead: args.iter().any(|a| a == "--ahead"),
        tokens: !args.iter().any(|a| a == "--no-tokens"),
        kinds: opt("--kinds").map(|k| k.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_else(|| MinerOptions::default().kinds),
        retreat: opt("--retreat").and_then(|f| f.parse().ok()).unwrap_or(RETREAT),
        pace: 1.0,
    };
    let (code, summary) = Miner::new(o).run().await;
    println!("СВОДКА {summary:?}");
    std::process::exit(code);
}
