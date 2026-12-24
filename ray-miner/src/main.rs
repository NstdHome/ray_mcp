// The bot as a program: ray-miner [--once] [--full 0.5] [--keep 0.7] [--max-seconds 600] [--belt yarilo.b1] [--no-missions]
//   [--ore cinnabar] [--hide 60] [--rest 600] [--fight] [--kinds clear,guard] [--retreat 0.4] [--no-grow] [--ahead] [--no-tokens]
//   (--fight: its work is the agents' combat missions — it mines and grows the pilot till it flies a fighter's ship;
//   --kinds: the combat missions it asks for in turn; --retreat: the share of its strength at which it goes to be
//   repaired; --no-grow: no books, skills, ships or modules bought; --ahead: a barge not on sale yet is learnt for too;
//   --no-tokens: no money into the account's saving for a training's token)
//   (--keep: the share of the drill's range it keeps from the rock; --no-missions: no agents' missions, any ore, home only;
//   --ore: only this ore while there is no mission; --hide: away from a raid, the seconds it stays docked before it flies again; --rest: no rocks in the belts it may
//   mine, the seconds it waits docked before it looks again)
//   --all: every pilot of the account at once, a bot each (they share the rocks out: none digs another's)
//   RAY_URL or --url (ws://127.0.0.1:8771/ws; a site — wss://…/ws; the sandbox — wss://…/ws/lab/<task>?name=…&turns=1, no key asked:
//   SANDBOX.md), RAY_KEY (Профиль → Ключи API), RAY_PILOT (a name or an id),
//   RAY_LANG (the game's words: ru, en). The exit code: 0 — done as asked, 1 — refused for good, 2 — no key.
use ray_client::{key_for, run_url, Client, Options};
use ray_miner::{Miner, MinerOptions, Work, HIDE, KEEP, REST, RETREAT};
use ray_proto::Val;

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let url = opt("--url").or_else(|| env("RAY_URL")).unwrap_or_else(|| MinerOptions::default().url);
    let o = MinerOptions {
        key: key_for(&url, env("RAY_KEY")).unwrap_or_default(),
        url,
        pilot: env("RAY_PILOT"),
        belt: opt("--belt").or_else(|| env("RAY_BELT")),
        ore: opt("--ore").map(|o| if o.contains('.') { o } else { format!("ore.{o}") }),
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
        clock: None,
    };
    let code = if args.iter().any(|a| a == "--all") { all(o).await } else {
        let (code, summary) = Miner::new(o).run().await;
        println!("СВОДКА {summary:?}");
        code
    };
    std::process::exit(code);
}

// a bot for every pilot of the account that may be flown now, the rocks shared out among them; the worst of their codes
async fn all(o: MinerOptions) -> i32 {
    // (a sandbox's run: all of them in one world)
    let o = MinerOptions { url: run_url(&o.url), ..o };
    let list = async {
        let c = Client::connect_with(&o.url, Options { lang: o.lang.clone(), ..Options::default() }).await?;
        c.login_key(&o.key, None).await?;
        let word = |p: &Val, k: &str| p.get(k).and_then(Val::as_str).unwrap_or("").to_string();
        let list: Vec<(String, String)> = c.state().pilots().iter().filter(|p| !p.get("locked").is_some_and(Val::truthy)).map(|p| (word(p, "id"), word(p, "name"))).collect();
        // (kept open till the bots are in: a sandbox's world ends when nobody is left in it)
        Ok::<_, ray_client::CallError>((c, list))
    };
    let (c, list) = match list.await {
        Ok(l) => l,
        Err(e) => { println!("Ошибка: {e}"); return 1; }
    };
    println!("Пилотов: {}", list.len());
    let bots: Vec<_> = list.into_iter().map(|(id, name)| {
        let mut m = Miner::new(MinerOptions { pilot: Some(id), ..o.clone() });
        m.log = Box::new(move |s| println!("[{name}] {s}"));
        tokio::spawn(async move { m.run().await })
    }).collect();
    let mut code = 0;
    for b in bots {
        match b.await {
            Ok((x, summary)) => { println!("СВОДКА {summary:?}"); code = code.max(x); }
            Err(e) => { println!("сбой бота: {e}"); code = 1; }
        }
    }
    c.close();
    code
}
