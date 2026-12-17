// The game's protocol for bots in JavaScript (Node: the npm package «ray-proto», this folder; built by
// wasm-bindgen for Node into pkg-node, see the README). ray-proto alone: the packets from and to frames,
// the protocol's version, and the pilot's mirror of space flown as the server flies it — to the bit. The game's content
// and words come from the server (HELLO, the texts in its answers), as for any bot.
//
//   const P = require('ray-proto');
//   const ws = new WebSocket(P.withVersion('wss://…/ws')); ws.binaryType = 'arraybuffer';
//   const p = JSON.parse(P.decode(new Uint8Array(e.data)));   // [0, schema, info] | [1, id, class, state] | … | [6, tick, view]
//   ws.send(P.encodeCall(callId, objId, methodIdx, JSON.stringify(args)));
//   const m = new P.Mirror(JSON.stringify(rulesSetting)); m.setCelestials(JSON.stringify(celestials)); m.apply(frame);
use ray_proto::mirror::Mirror as Inner;
use ray_proto::motion::{Id, Rules, Target};
use ray_proto::protocol::{with_param, Pkt, CLOSE_VERSION, PROTOCOL_VERSION, VERSION_PARAM};
use ray_proto::Val;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

fn bad(e: impl std::fmt::Display) -> JsError { JsError::new(&e.to_string()) }
fn val(v: &Val) -> Value { Value::from(v) }

/// { PROTOCOL_VERSION, CLOSE_VERSION, Pkt: {HELLO…} }
#[wasm_bindgen]
pub fn constants() -> String {
    json!({ "PROTOCOL_VERSION": PROTOCOL_VERSION, "CLOSE_VERSION": CLOSE_VERSION,
        "Pkt": { "HELLO": 0, "ADD": 1, "REMOVE": 2, "EVENT": 3, "CALL": 4, "RESULT": 5, "TICK": 6, "PING": 7, "PONG": 8 } })
    .to_string()
}

/// the socket's address with the protocol's version this package speaks (?v=3)
#[wasm_bindgen(js_name = withVersion)]
pub fn with_version(url: &str) -> String { with_param(url, VERSION_PARAM, &PROTOCOL_VERSION.to_string()) }

/// a packet from its frame as JSON: [kind, …] — a tick with its view ([6, tick, view])
#[wasm_bindgen]
pub fn decode(frame: &[u8]) -> Result<String, JsError> { decode_json(frame).map(|v| v.to_string()).map_err(bad) }
fn decode_json(frame: &[u8]) -> Result<Value, postcard::Error> {
    Ok(match Pkt::decode(frame)? {
        Pkt::Hello { schema, info } => json!([0, schema, val(&info)]),
        Pkt::Add { id, class, state } => json!([1, id, class, val(&state)]),
        Pkt::Remove { id } => json!([2, id]),
        Pkt::Event { id, event, data } => json!([3, id, event, val(&data)]),
        Pkt::Call { call, id, method, args } => json!([4, call, id, method, val(&args)]),
        Pkt::Result { call, ok, value } => json!([5, call, ok as u8, val(&value)]),
        Pkt::Tick { tick, view } => json!([6, tick, serde_json::to_value(&view).unwrap_or(Value::Null)]),
        Pkt::Ping { n } => json!([7, n]),
        Pkt::Pong { n } => json!([8, n]),
    })
}

/// a call's frame: args — JSON
#[wasm_bindgen(js_name = encodeCall)]
pub fn encode_call(call: u32, obj: u32, method: u32, args: &str) -> Result<Vec<u8>, JsError> { call_frame(call, obj, method, args).map_err(bad) }
fn call_frame(call: u32, obj: u32, method: u32, args: &str) -> Result<Vec<u8>, serde_json::Error> {
    let args: Value = serde_json::from_str(args)?;
    Ok(Pkt::Call { call, id: obj, method, args: Val::from(args) }.encode())
}
#[wasm_bindgen(js_name = encodePing)]
pub fn encode_ping(n: f64) -> Vec<u8> { Pkt::Ping { n }.encode() }
#[wasm_bindgen(js_name = encodePong)]
pub fn encode_pong(n: f64) -> Vec<u8> { Pkt::Pong { n }.encode() }

/// What a pilot knows of space, flown as the server flies it: a tick's frame applied; the ships and rocks as JSON.
#[wasm_bindgen]
pub struct Mirror(Inner);

fn rules_of(rules: &str) -> Result<Rules, serde_json::Error> {
    let r: Value = serde_json::from_str(rules)?;
    Ok(Rules::from_setting(|k| r.get(k).and_then(Value::as_f64)))
}

#[wasm_bindgen]
impl Mirror {
    /// rules — the content's setting «rules» (HELLO: info.content.setting) as JSON
    #[wasm_bindgen(constructor)]
    pub fn new(rules: &str) -> Result<Mirror, JsError> { Ok(Mirror(Inner::new(rules_of(rules).map_err(bad)?))) }
    /// the system's celestials (Pilot.state.system.celestials) as JSON: [{id, pos, radius}, …]
    #[wasm_bindgen(js_name = setCelestials)]
    pub fn set_celestials(&mut self, list: &str) -> Result<(), JsError> {
        let l: Vec<Value> = serde_json::from_str(list).map_err(bad)?;
        let t = l.iter().filter_map(|c| {
            let p = c.get("pos")?.as_array()?;
            Some((c.get("id")?.as_u64()? as Id, Target { pos: [p.first()?.as_f64()?, p.get(1)?.as_f64()?, p.get(2)?.as_f64()?], radius: c.get("radius")?.as_f64()? }))
        });
        self.0.set_celestials(t.collect::<Vec<_>>());
        Ok(())
    }
    /// the pilot's own ship (Ship.state.entity; none — undefined)
    #[wasm_bindgen(js_name = setMe)]
    pub fn set_me(&mut self, id: Option<u32>) { self.0.me = id; }
    /// a tick's frame: applied, the tick flown; false — its check sum did not match (ask Ship.resync); not a tick — an error
    pub fn apply(&mut self, frame: &[u8]) -> Result<bool, JsError> { self.apply_frame(frame).ok_or_else(|| JsError::new("not a tick")) }
    fn apply_frame(&mut self, frame: &[u8]) -> Option<bool> {
        match Pkt::decode(frame).ok()? {
            Pkt::Tick { tick, view } => {
                self.0.apply(tick, &view);
                Some(!self.0.lost)
            }
            _ => None,
        }
    }
    pub fn clear(&mut self) { self.0.clear(); }
    #[wasm_bindgen(getter)]
    pub fn tick(&self) -> f64 { self.0.tick as f64 }
    #[wasm_bindgen(getter)]
    pub fn lost(&self) -> bool { self.0.lost }
    /// the ships: [{id, name, hull, pos, vel, radius, vmax, mode, target, far, fx}] — fx: its modules at work
    /// [{type, target, start, cycle}]
    pub fn ships(&self) -> String { ships_json(&self.0).to_string() }
    /// the asteroids: [{id, type, name, pos, radius, qty, belt, far}]
    pub fn rocks(&self) -> String { rocks_json(&self.0).to_string() }
    /// the wrecks known: [{id, name (the lost ship's pilot), hull, pos, radius, far}]
    pub fn wrecks(&self) -> String { wrecks_json(&self.0).to_string() }
}

fn ships_json(m: &Inner) -> Value {
    let one = |s: &ray_proto::mirror::MShip| {
        json!({ "id": s.craft.id, "name": s.name, "hull": s.hull, "pos": s.craft.pos, "vel": s.craft.vel, "radius": s.craft.radius,
            "vmax": s.craft.vmax, "mode": s.craft.nav.mode as u8, "target": s.craft.nav.target, "far": s.far, "fx": s.fx, "hp": s.hp })
    };
    Value::Array(m.ships.iter().map(one).collect())
}
fn wrecks_json(m: &Inner) -> Value {
    Value::Array(m.wrecks.values().map(|w| json!({ "id": w.id, "name": w.name, "hull": w.hull, "pos": w.pos, "radius": w.radius, "far": w.far })).collect())
}
fn rocks_json(m: &Inner) -> Value {
    Value::Array(m.rocks.values().map(|r| json!({ "id": r.id, "type": r.ty, "name": r.name, "pos": r.pos, "radius": r.radius, "qty": r.qty, "belt": r.belt, "far": r.far })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ray_proto::motion::{Mode, Nav};
    use ray_proto::protocol::{Entity, Motion, Turn, View};

    #[test]
    fn packets_as_json_and_back() {
        assert_eq!(with_version("ws://h/ws?lang=en"), format!("ws://h/ws?lang=en&v={PROTOCOL_VERSION}"));
        assert_eq!(decode_json(&encode_ping(5.0)).unwrap(), json!([7, 5.0]));
        let call = Pkt::Call { call: 3, id: 9, method: 2, args: Val::from(json!({ "target": 12 })) };
        assert_eq!(Pkt::decode(&call_frame(3, 9, 2, r#"{"target":12}"#).unwrap()).unwrap(), call);
        let r = Pkt::Result { call: 3, ok: false, value: Val::from(json!({ "code": "bad_key", "key": "key.bad" })) }.encode();
        assert_eq!(decode_json(&r).unwrap(), json!([5, 3, 0, { "code": "bad_key", "key": "key.bad" }]));
    }

    #[test]
    fn the_mirror_flies_a_tick_and_checks_its_sum() {
        let rules = r#"{"id":"rules","grid":250000,"warpMin":150000,"warpAlign":0.75,"warpCone":10,"warpExit":100,"warpBrake":0.5,"approach":50}"#;
        let mut a = Mirror(Inner::new(rules_of(rules).unwrap()));
        let mut b = Inner::new(rules_of(rules).unwrap());
        let motion = Motion { id: 7, pos: [0.0; 3], vel: [0.0; 3], vmax: 300.0, tau: 3.0, nav: Nav::default() };
        let add = View { reset: true, add: vec![Entity::Ship { name: "x".into(), hull: "h".into(), radius: 40.0, mass: 1.3e6, look: 1, motion, fx: vec![], hp: ray_proto::protocol::HP_FULL }], ..Default::default() };
        b.apply(1, &add);
        assert_eq!(a.apply_frame(&Pkt::tick(1, add).encode()), Some(true));
        let go = View { mv: vec![Turn { id: 7, at: 0, nav: Some(Nav { point: Some([1e4, 0.0, 0.0]), ..Nav::new(Mode::Goto) }), vmax: None, tau: None }], ..Default::default() };
        b.apply(2, &go);
        let sum = b.sum();
        assert_eq!(a.apply_frame(&Pkt::tick(2, View { sum: Some(sum), ..go.clone() }).encode()), Some(true), "the same sum");
        assert_eq!(a.apply_frame(&Pkt::tick(3, View { sum: Some(sum ^ 1), ..Default::default() }).encode()), Some(false), "another sum: lost");
        assert_eq!(a.apply_frame(&encode_ping(1.0)), None);
        let ships: Value = serde_json::from_str(&a.ships()).unwrap();
        assert!(ships[0]["vel"][0].as_f64().unwrap() > 0.0, "it flies: {ships}");
    }
}
