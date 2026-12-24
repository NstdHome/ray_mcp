// The MCP server: «Луч» as a set of tools for an AI (Claude Code, Claude Desktop, any MCP client), on the official Rust SDK
// (rmcp): the account's pilots by large orders, a bot flying each of them (commander.rs), and one pilot's ship by hand
// (tools.rs). The transport is stdio: JSON-RPC, a message a line; stdout is the protocol's only, the log goes to stderr.
//
//   RAY_URL=wss://<сайт игры>/ws RAY_KEY=ray_… RAY_PILOT=Имя ray-mcp
//   (RAY_LANG=en — the game's own words in English; the tools' are Russian)
//
//   RAY_ORDERS=<файл> — the pilots' orders kept in a file: given again when the server starts anew
//   RAY_PACE=50 — a game whose world runs so many times faster (a simulation)
//
// It connects to the game at the first tool's call, and anew when the connection is gone. The bots live as long as the
// server does: when its client closes it, they stop and their ships fly home.
use ray_client::{key_for, run_url, Client, Options};
use ray_mcp::commander::{self, orders_of, orders_text};
use ray_mcp::tools::{self, ShipTools};
use ray_miner::crew::{Crew, CrewOptions};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt};
use std::sync::Arc;
use tokio::sync::Mutex;

fn env(k: &str) -> Option<String> { std::env::var(k).ok().filter(|v| !v.is_empty()) }
fn log(m: &str) { eprintln!("[ray-mcp] {m}"); }

#[derive(Clone)]
struct Ship {
    url: String,
    key: Option<String>,
    pilot: Option<String>,
    lang: Option<String>,
    // the connection and its tools; a tool's call holds it (a wait of minutes holds the next call too: one ship)
    tools: Arc<Mutex<Option<ShipTools>>>,
    crew: Arc<Crew>,
    // the file the orders are kept in
    orders: Option<String>,
}

fn all_tools() -> Vec<(&'static str, &'static str, serde_json::Value)> { commander::tools().into_iter().chain(tools::tools()).collect() }

impl Ship {
    // the connection: there — given, not — opened, signed in by the key, into the pilot
    async fn ready(&self, slot: &mut Option<ShipTools>) -> Result<(), String> {
        if slot.as_ref().is_some_and(|t| !t.client.closed()) { return Ok(()); }
        let Some(key) = &self.key else { return Err("Нет ключа API: задайте RAY_KEY в настройках MCP-сервера (ключ делается в игре: Профиль → Ключи API)".into()) };
        log(&format!("Соединяюсь с {}", self.url));
        let c = Client::connect_with(&self.url, Options { lang: self.lang.clone(), ..Options::default() }).await.map_err(|e| e.to_string())?;
        let signed = async {
            c.login_key(key, None).await?;
            c.enter(self.pilot.as_deref()).await
        };
        match signed.await {
            Ok(p) => log(&format!("Вошёл пилотом «{}»", p.get("name").and_then(ray_proto::Val::as_str).unwrap_or("?"))),
            Err(e) => {
                c.close();
                return Err(format!("{} [{}]", e.message, e.code));
            }
        }
        *slot = Some(ShipTools::new(c));
        Ok(())
    }
}

fn text(t: impl Into<String>, error: bool) -> CallToolResponse {
    let content = vec![ContentBlock::text(t.into())];
    (if error { CallToolResult::error(content) } else { CallToolResult::success(content) }).into()
}

impl ServerHandler for Ship {
    fn get_info(&self) -> InitializeResult {
        let mut server = Implementation::new("ray_mcp", env!("CARGO_PKG_VERSION"));
        server.title = Some("Луч: пилоты аккаунта".into());
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(server).with_instructions(format!("{}{}", commander::INSTRUCTIONS, tools::INSTRUCTIONS))
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, ErrorData> {
        let list = all_tools().into_iter().map(|(name, description, schema)| {
            let schema = match schema { serde_json::Value::Object(o) => o, _ => Default::default() };
            Tool::new(name, description, Arc::new(schema))
        });
        Ok(ListToolsResult::with_all_items(list.collect()))
    }

    // A sandbox's run has an end: whatever is asked after it is answered by its last words (its count among them) — not by
    // a lost connection, nor by a new run begun behind the model's back.
    async fn call_tool(&self, req: CallToolRequestParams, _: RequestContext<RoleServer>) -> Result<CallToolResponse, ErrorData> {
        if self.crew.over().is_none() {
            let r = self.tool(req).await;
            if let Some(c) = self.tools.lock().await.as_ref().map(|t| t.client.clone()).filter(Client::closed) { self.crew.heard(&c); }
            if self.crew.over().is_none() { return r; }
        }
        Ok(text(format!("{}.\nПрогон закончен, приказов больше нет. Новый прогон начнётся, когда MCP-сервер запустят заново.", self.crew.over().unwrap_or_default()), false))
    }
}

impl Ship {
    async fn tool(&self, req: CallToolRequestParams) -> Result<CallToolResponse, ErrorData> {
        let name = req.name.to_string();
        if !all_tools().iter().any(|t| t.0 == name) { return Err(ErrorData::invalid_params(format!("Нет такого инструмента: {name}"), None)); }
        let args = serde_json::Value::Object(req.arguments.unwrap_or_default());
        // the commander's: beside each other, none waits for the ship's
        if commander::tools().iter().any(|t| t.0 == name) {
            let r = commander::run(&self.crew, &name, &args).await;
            if let (Some(f), true) = (&self.orders, matches!(name.as_str(), "order" | "dismiss")) {
                if let Err(e) = std::fs::write(f, orders_text(&self.crew.orders())) { log(&format!("приказы не записаны в {f}: {e}")); }
            }
            return Ok(match r {
                Ok(t) => match self.crew.account().await.ok().filter(|_| matches!(name.as_str(), "crew" | "report")).and_then(|c| self.crew.lab_text(&c)) {
                    Some(l) => text(format!("{l}\n{t}"), false),
                    None => text(t, false),
                },
                Err(e) => {
                    log(&format!("{name}: {e}"));
                    text(format!("Ошибка [{}]: {}", e.code, e.message), true)
                }
            });
        }
        let mut slot = self.tools.lock().await;
        if let Err(e) = self.ready(&mut slot).await {
            log(&format!("{name}: {e}"));
            return Ok(text(format!("Ошибка: {e}"), true));
        }
        // (the commander's bots hold the world of a sandbox that waits for them: let go while the ship's tool works)
        let hold = self.crew.holds_world();
        if hold { self.crew.gate().open(f64::INFINITY); }
        let r = slot.as_mut().unwrap().run(&name, &args).await;
        if hold { self.crew.gate().shut(); }
        match r {
            Ok(t) => Ok(text(match self.crew.lab_text(&slot.as_ref().unwrap().client).filter(|_| name == "status") { Some(l) => format!("{l}\n{t}"), None => t }, false)),
            Err(e) => {
                log(&format!("{name}: {e}"));
                Ok(text(format!("Ошибка [{}]: {}", e.code, e.message), true))
            }
        }
    }
}

#[tokio::main]
async fn main() {
    // (a sandbox: the commander's bots and the ship flown by hand — one world)
    let url = run_url(&env("RAY_URL").unwrap_or_else(|| "ws://127.0.0.1:8771/ws".into()));
    let key = key_for(&url, env("RAY_KEY"));
    let pace = env("RAY_PACE").and_then(|p| p.parse().ok()).unwrap_or(1.0);
    let crew = Arc::new(Crew::new(CrewOptions { url: url.clone(), key: key.clone().unwrap_or_default(), lang: env("RAY_LANG"), pace, log: Arc::new(|who, m| log(&format!("[{who}] {m}"))) }));
    let ship = Ship { url: url.clone(), key, pilot: env("RAY_PILOT"), lang: env("RAY_LANG"), tools: Arc::default(), crew: crew.clone(), orders: env("RAY_ORDERS") };
    tokio::spawn(crew.clone().watch());
    // the orders kept from the last time: given again
    if let Some(f) = ship.orders.clone() {
        let (kept, crew) = (orders_of(&std::fs::read_to_string(&f).unwrap_or_default()), crew.clone());
        tokio::spawn(async move {
            // (the game not there yet: waited for; a key not taken: no use)
            while let Err(e) = crew.account().await {
                if ray_miner::FATAL.contains(&e.code.as_str()) { break; }
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            }
            for o in kept {
                match crew.order(&o.pilot, o.goal, o.belt.as_deref()).await {
                    Ok(_) => log(&format!("Приказ из файла: «{}» — {}", o.pilot, o.goal.name())),
                    Err(e) => log(&format!("Приказ из файла не отдан: «{}» — {}", o.pilot, e.message)),
                }
            }
        });
    }
    log(&format!("Готов: {url}, пилот {}", ship.pilot.as_deref().unwrap_or("(первый в аккаунте)")));
    let tools = ship.tools.clone();
    match ship.serve(rmcp::transport::stdio()).await {
        Ok(s) => { let _ = s.waiting().await; }
        Err(e) => log(&format!("сбой: {e}")),
    }
    crew.leave().await;
    if let Some(t) = tools.lock().await.as_ref() { t.client.close(); }
    log("stdin закрыт — выхожу");
}
