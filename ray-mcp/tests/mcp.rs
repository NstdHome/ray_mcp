// The MCP server (the ray-mcp program) over stdio, JSON-RPC a line, against the stand-in game (ray-client mock.rs — no
// game code): initialize, the tools' list, status, look_around, an order, a refused target, an unknown tool; the commander's
// tools: the account, a pilot's goal and its bot at work, the report, the pilot let go, the orders kept in a file — and every
// line of its stdout is the protocol; without a key a plain error in the tool's answer, and the server lives on.
use ray_client::mock::{self, Mock};
use ray_client::protocol::View;
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Mcp {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next: i64,
}

impl Mcp {
    fn start(env: &[(&str, &str)]) -> Mcp {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ray-mcp"));
        cmd.env_remove("RAY_KEY").env_remove("RAY_PILOT").env_remove("RAY_URL").env_remove("RAY_LANG");
        for (k, v) in env { cmd.env(k, v); }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn().expect("ray-mcp starts");
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Mcp { _child: child, stdin, lines: BufReader::new(stdout).lines(), next: 1 }
    }
    async fn write(&mut self, m: Value) { self.stdin.write_all(format!("{m}\n").as_bytes()).await.unwrap(); }
    /// a request and its answer; every line on the way must be JSON-RPC
    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.write(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(30), self.lines.next_line()).await.expect("an answer in time").unwrap().expect("stdout open");
            if line.trim().is_empty() { continue; }
            let m: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("stdout is the protocol only: {line}"));
            assert_eq!(m["jsonrpc"], "2.0", "{line}");
            if m["id"] == json!(id) { return m; }
        }
    }
    async fn call(&mut self, tool: &str, args: Value) -> (bool, String) {
        let r = self.request("tools/call", json!({ "name": tool, "arguments": args })).await;
        let res = &r["result"];
        (res["isError"] == json!(true), res["content"][0]["text"].as_str().unwrap_or("").to_string())
    }
    async fn init(&mut self) -> Value {
        let r = self.request("initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } })).await;
        self.write(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
        r
    }
}

#[tokio::test]
async fn initialize_the_tools_status_look_around_an_order_and_refusals_by_the_rules() {
    let m = Mock::start().await;
    let mut mcp = Mcp::start(&[("RAY_URL", &m.url), ("RAY_KEY", mock::KEY), ("RAY_PILOT", "стриж")]);
    let init = mcp.init().await;
    assert_eq!(init["result"]["serverInfo"]["name"], "ray_mcp", "{init}");
    assert!(init["result"]["capabilities"]["tools"].is_object(), "{init}");
    assert!(init["result"]["instructions"].as_str().unwrap_or("").contains("status"));

    let list = mcp.request("tools/list", json!({})).await;
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in ["status", "look_around", "undock", "dock", "jump", "warp_to", "approach", "orbit", "stop", "lock", "activate_drills", "deactivate_modules", "cargo", "unload", "wait"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    let warp = list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "warp_to").unwrap();
    assert_eq!(warp["inputSchema"]["required"], json!(["target"]));

    // the first tool connects: signed in by the key, into the pilot asked by name
    let (err, s) = mcp.call("status", json!({})).await;
    assert!(!err, "{s}");
    assert!(s.contains("Пилот: Стриж") && s.contains("Трюм: 25 м³ из 100 м³ (25 %)") && s.contains("#0 Бур — выключен"), "{s}");
    assert!(m.called("Lobby.loginKey") && m.called("Account.enter"));

    // the ship and a rock come into view: look_around sees the rock, the distances from the ship's surface
    m.tick(View { reset: true, add: vec![mock::ship_entity(), mock::rock_entity()], ..Default::default() });
    let mut seen = String::new();
    for _ in 0..50 {
        seen = mcp.call("look_around", json!({ "kind": "asteroid" })).await.1;
        if seen.contains("астероид") { break; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(seen.contains(&format!("{} · астероид «Камень», 5\u{a0}000 ед. · 19,8 км", mock::ROCK)), "{seen}");
    let all = mcp.call("look_around", json!({})).await.1;
    assert!(all.contains("sys.b1 · пояс «Пояс»") && all.contains("sys.st1 · станция «Станция»"), "{all}");

    // an order goes to the game; a target nobody knows is a plain error, the server lives on
    let (err, s) = mcp.call("approach", json!({ "target": mock::ROCK })).await;
    assert!(!err && s.contains("Летим к «Камень»"), "{s}");
    assert!(m.calls().iter().any(|(c, a)| c == "Ship.approach" && a.get("target").and_then(ray_proto::Val::as_int) == Some(mock::ROCK as i64)));
    let (err, s) = mcp.call("lock", json!({ "target": "nope" })).await;
    assert!(err && s.contains("Нет цели «nope»"), "{s}");
    let (err, s) = mcp.call("unload", json!({})).await;
    assert!(err && s.contains("in_space"), "{s}");
    let r = mcp.request("tools/call", json!({ "name": "fly_away", "arguments": {} })).await;
    assert!(r["error"].is_object(), "{r}");
    let (err, s) = mcp.call("wait", json!({ "seconds": 1 })).await;
    assert!(!err && s.starts_with("Прошло 1 с"), "{s}");
}

#[tokio::test]
async fn without_a_key_a_plain_error_in_the_answer_and_the_server_lives() {
    let m = Mock::start().await;
    let mut mcp = Mcp::start(&[("RAY_URL", &m.url)]);
    mcp.init().await;
    let (err, s) = mcp.call("status", json!({})).await;
    assert!(err && s.contains("RAY_KEY"), "{s}");
    assert!(mcp.request("tools/list", json!({})).await["result"]["tools"].is_array());
    // a wrong key: the game's own refusal, with its code
    let mut mcp = Mcp::start(&[("RAY_URL", &m.url), ("RAY_KEY", "ray_wrong")]);
    mcp.init().await;
    let (err, s) = mcp.call("status", json!({})).await;
    assert!(err && s.contains("bad_key"), "{s}");
}

#[tokio::test]
async fn the_commander_sees_the_account_gives_a_pilot_a_goal_reads_the_report_and_lets_it_go() {
    let m = Mock::start().await;
    let file = std::env::temp_dir().join(format!("ray-orders-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let env = [("RAY_URL", m.url.as_str()), ("RAY_KEY", mock::KEY), ("RAY_ORDERS", file.to_str().unwrap())];
    let mut mcp = Mcp::start(&env);
    let init = mcp.init().await;
    assert!(init["result"]["instructions"].as_str().unwrap_or("").contains("goal=barge"));
    let (err, s) = mcp.call("crew", json!({})).await;
    assert!(!err && s.contains("«Стриж»") && s.contains("без приказа") && s.contains("Права ключа: всё"), "{s}");
    assert!(!m.called("Account.enter"), "the account is looked at without entering a pilot");
    let (_, s) = mcp.call("report", json!({})).await;
    assert!(s.contains("Ни у кого нет приказа"), "{s}");
    // wrong ones: no such pilot, goal, belt — plain errors
    for a in [json!({ "pilot": "Никто", "goal": "mine" }), json!({ "pilot": "Стриж", "goal": "fly" }), json!({ "pilot": "Стриж", "goal": "mine", "belt": "нет" })] {
        let (err, s) = mcp.call("order", a).await;
        assert!(err, "{s}");
    }
    let (err, s) = mcp.call("order", json!({ "pilot": "стриж", "goal": "barge" })).await;
    assert!(!err && s.contains("«Стриж»: вырастить до баржи"), "{s}");
    // its bot is in the pilot, by itself; the order is in the file
    for _ in 0..100 { if m.called("Account.enter") { break; } tokio::time::sleep(Duration::from_millis(50)).await; }
    assert!(m.called("Account.enter"), "the bot flies the pilot");
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(kept, json!([{ "pilot": "Стриж", "goal": "barge", "belt": null }]));
    let (err, s) = mcp.call("report", json!({ "wait": 1 })).await;
    assert!(!err && s.contains("«Стриж» — вырастить до баржи") && s.contains("Сделано:"), "{s}");
    // the server closed and started anew: the order goes on from the file
    drop(mcp);
    let mut mcp = Mcp::start(&env);
    mcp.init().await;
    let mut s = String::new();
    for _ in 0..100 {
        s = mcp.call("crew", json!({})).await.1;
        if s.contains("приказ — вырастить до баржи") { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(s.contains("приказ — вырастить до баржи"), "{s}");
    let (err, s) = mcp.call("dismiss", json!({ "pilot": "все" })).await;
    assert!(!err && s.contains("бот остановлен"), "{s}");
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "[]");
    let _ = std::fs::remove_file(&file);
}
