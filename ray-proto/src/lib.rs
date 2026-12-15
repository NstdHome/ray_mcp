// What it takes to talk to the game «Луч»: the wire (protocol.rs — the packets in postcard, the protocol's version,
// the error codes, a tick's view), its values (val.rs — JSON's shapes), the flight (motion.rs on detmath.rs) and what a
// pilot knows of space flown as the server flies it (mirror.rs; ballpark.rs — the same flown on between ticks for a
// page's frames). No input or output, no rules of the game, no content: the server, the browser, the bots and the MCP
// server all speak it, and the bots' side (ray-client, ray-mcp, the JS package ray-proto-wasm) needs nothing more.
//
// Determinism: the flight and everything it leans on use only + − × ÷ and sqrt (IEEE-exact on every machine) and the
// functions of detmath.rs (fdlibm's, as V8 has them) — never the platform's exp, sin, cos, pow, hypot. No fused
// multiply-add: Rust never fuses on its own.
pub mod ballpark;
pub mod detmath;
pub mod mirror;
pub mod motion;
pub mod protocol;
pub mod val;

pub use val::Val;
