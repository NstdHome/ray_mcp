// A value of the network objects' layer: states, calls' arguments and results, events — JSON's shapes (the browser and
// the bots read them as before), carried in postcard. In binary it is a tagged enum (no guessing: postcard is not
// self-describing); for JSON, JS and Python (human-readable) it is the plain value — null, true, 5, 2.5, "x", [..], {..}.
// Whole numbers that fit stay Int (a varint on the wire), the rest are Num (8 bytes, every bit kept).
use serde::de::{self, DeserializeSeed, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Val {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    List(Vec<Val>),
    Map(Vec<(String, Val)>),
}

impl Val {
    pub fn map() -> Val { Val::Map(Vec::new()) }
    pub fn get(&self, k: &str) -> Option<&Val> {
        match self {
            Val::Map(m) => m.iter().find(|(x, _)| x == k).map(|(_, v)| v),
            _ => None,
        }
    }
    /// set a key of a map (a new one goes last)
    pub fn set(&mut self, k: &str, v: impl Into<Val>) {
        if let Val::Map(m) = self {
            let v = v.into();
            match m.iter_mut().find(|(x, _)| x == k) {
                Some(e) => e.1 = v,
                None => m.push((k.to_string(), v)),
            }
        }
    }
    pub fn with(mut self, k: &str, v: impl Into<Val>) -> Val { self.set(k, v); self }
    pub fn is_null(&self) -> bool { matches!(self, Val::Null) }
    pub fn as_str(&self) -> Option<&str> { if let Val::Str(s) = self { Some(s) } else { None } }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Int(i) => Some(*i as f64),
            Val::Num(f) => Some(*f),
            _ => None,
        }
    }
    /// a whole number (JS's Number.isInteger)
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Val::Int(i) => Some(*i),
            Val::Num(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.007199254740992e15 => Some(*f as i64),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> { if let Val::Bool(b) = self { Some(*b) } else { None } }
    pub fn as_list(&self) -> Option<&[Val]> { if let Val::List(l) = self { Some(l) } else { None } }
    /// JS's truthiness
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Bool(b) => *b,
            Val::Int(i) => *i != 0,
            Val::Num(f) => *f != 0.0 && !f.is_nan(),
            Val::Str(s) => !s.is_empty(),
            Val::List(_) | Val::Map(_) => true,
        }
    }
    /// a number as JSON keeps it: whole ones as Int
    pub fn num(f: f64) -> Val {
        if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.007199254740992e15 && !(f == 0.0 && f.is_sign_negative()) { Val::Int(f as i64) } else { Val::Num(f) }
    }
}

impl From<bool> for Val { fn from(b: bool) -> Val { Val::Bool(b) } }
impl From<i64> for Val { fn from(i: i64) -> Val { Val::Int(i) } }
impl From<i32> for Val { fn from(i: i32) -> Val { Val::Int(i as i64) } }
impl From<u32> for Val { fn from(i: u32) -> Val { Val::Int(i as i64) } }
impl From<u64> for Val { fn from(i: u64) -> Val { Val::Int(i as i64) } }
impl From<usize> for Val { fn from(i: usize) -> Val { Val::Int(i as i64) } }
impl From<f64> for Val { fn from(f: f64) -> Val { Val::num(f) } }
impl From<&str> for Val { fn from(s: &str) -> Val { Val::Str(s.to_string()) } }
impl From<String> for Val { fn from(s: String) -> Val { Val::Str(s) } }
impl From<&String> for Val { fn from(s: &String) -> Val { Val::Str(s.clone()) } }
impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(o: Option<T>) -> Val { o.map(Into::into).unwrap_or(Val::Null) }
}
impl<T: Into<Val>> From<Vec<T>> for Val {
    fn from(v: Vec<T>) -> Val { Val::List(v.into_iter().map(Into::into).collect()) }
}
impl From<[f64; 3]> for Val {
    fn from(v: [f64; 3]) -> Val { Val::List(v.iter().map(|&x| Val::num(x)).collect()) }
}

// ---- JSON ----
impl From<&Value> for Val {
    fn from(v: &Value) -> Val {
        match v {
            Value::Null => Val::Null,
            Value::Bool(b) => Val::Bool(*b),
            Value::Number(n) => match n.as_i64() {
                Some(i) => Val::Int(i),
                None => match n.as_u64() {
                    Some(u) if u <= i64::MAX as u64 => Val::Int(u as i64),
                    _ => Val::num(n.as_f64().unwrap_or(f64::NAN)),
                },
            },
            Value::String(s) => Val::Str(s.clone()),
            Value::Array(a) => Val::List(a.iter().map(Val::from).collect()),
            Value::Object(o) => Val::Map(o.iter().map(|(k, v)| (k.clone(), Val::from(v))).collect()),
        }
    }
}
impl From<Value> for Val { fn from(v: Value) -> Val { Val::from(&v) } }

impl From<&Val> for Value {
    fn from(v: &Val) -> Value {
        match v {
            Val::Null => Value::Null,
            Val::Bool(b) => Value::Bool(*b),
            Val::Int(i) => Value::from(*i),
            Val::Num(f) => serde_json::Number::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
            Val::Str(s) => Value::String(s.clone()),
            Val::List(l) => Value::Array(l.iter().map(Value::from).collect()),
            Val::Map(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), Value::from(v))).collect()),
        }
    }
}
impl From<Val> for Value { fn from(v: Val) -> Value { Value::from(&v) } }

/// any serde value as a Val (by way of JSON)
pub fn to_val<T: Serialize + ?Sized>(t: &T) -> Val { serde_json::to_value(t).map(Val::from).unwrap_or(Val::Null) }
/// a Val read as a serde type (by way of JSON)
pub fn from_val<T: serde::de::DeserializeOwned>(v: &Val) -> Result<T, serde_json::Error> { serde_json::from_value(Value::from(v)) }

/// a Val as a JSON object literal: val!({ "a": 1, "b": x, "c": { "d": y } }) — keys in order, objects in objects
#[macro_export]
macro_rules! val {
    ({ $($body:tt)* }) => {{
        #[allow(unused_mut)]
        let mut m: Vec<(String, $crate::val::Val)> = Vec::new();
        $crate::val!(@obj m; $($body)*);
        $crate::val::Val::Map(m)
    }};
    (@obj $m:ident; ) => {};
    (@obj $m:ident; $k:literal : { $($inner:tt)* } $(, $($rest:tt)*)?) => {
        $m.push(($k.to_string(), $crate::val!({ $($inner)* })));
        $( $crate::val!(@obj $m; $($rest)*); )?
    };
    (@obj $m:ident; $k:literal : $v:expr $(, $($rest:tt)*)?) => {
        $m.push(($k.to_string(), $crate::val::Val::from($v)));
        $( $crate::val!(@obj $m; $($rest)*); )?
    };
}

// ---- the wire ----
#[derive(Serialize)]
enum ValRef<'a> {
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(&'a str),
    List(&'a [Val]),
    Map(&'a [(String, Val)]),
}
// (ValRef's variants in their order: the index is what travels)
const VARIANTS: &[&str] = &["Null", "Bool", "Int", "Num", "Str", "List", "Map"];

/// How deep lists and maps may nest in a value read (a frame, JSON): deeper is an error, not a recursion that takes the
/// reader's stack — a frame of nothing but brackets would. The deepest the game sends is far below it (HELLO with the
/// content: 6; ray-server's tests/protocol.rs keeps it under a quarter of this).
pub const MAX_DEPTH: usize = 64;

impl Serialize for Val {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if !s.is_human_readable() {
            return match self {
                Val::Null => ValRef::Null,
                Val::Bool(b) => ValRef::Bool(*b),
                Val::Int(i) => ValRef::Int(*i),
                Val::Num(f) => ValRef::Num(*f),
                Val::Str(x) => ValRef::Str(x),
                Val::List(l) => ValRef::List(l),
                Val::Map(m) => ValRef::Map(m),
            }
            .serialize(s);
        }
        match self {
            Val::Null => s.serialize_unit(),
            Val::Bool(b) => s.serialize_bool(*b),
            Val::Int(i) => s.serialize_i64(*i),
            Val::Num(f) => s.serialize_f64(*f),
            Val::Str(x) => s.serialize_str(x),
            Val::List(l) => l.serialize(s),
            Val::Map(m) => {
                let mut map = s.serialize_map(Some(m.len()))?;
                for (k, v) in m { map.serialize_entry(k, v)?; }
                map.end()
            }
        }
    }
}

// Reading counts the depth: a value at `depth` is inside that many lists and maps. Binary — the tagged enum ValRef
// writes, its variant by index; human-readable — whatever the value is.
#[derive(Clone, Copy)]
struct ValSeed(usize);
impl<'de> DeserializeSeed<'de> for ValSeed {
    type Value = Val;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Val, D::Error> {
        if self.0 > MAX_DEPTH { return Err(de::Error::custom(format_args!("a value nested deeper than {MAX_DEPTH}"))); }
        if d.is_human_readable() { d.deserialize_any(AnyVisitor(self.0)) } else { d.deserialize_enum("Val", VARIANTS, TagVisitor(self.0)) }
    }
}

struct TagVisitor(usize);
impl<'de> Visitor<'de> for TagVisitor {
    type Value = Val;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a tagged value") }
    fn visit_enum<A: EnumAccess<'de>>(self, a: A) -> Result<Val, A::Error> {
        let (tag, v): (u32, _) = a.variant()?;
        Ok(match tag {
            0 => { v.unit_variant()?; Val::Null }
            1 => Val::Bool(v.newtype_variant()?),
            2 => Val::Int(v.newtype_variant()?),
            3 => Val::Num(v.newtype_variant()?),
            4 => Val::Str(v.newtype_variant()?),
            5 => v.newtype_variant_seed(ListSeed(self.0 + 1))?,
            6 => v.newtype_variant_seed(MapSeed(self.0 + 1))?,
            n => return Err(de::Error::invalid_value(de::Unexpected::Unsigned(n as u64), &"a variant 0…6")),
        })
    }
}

// a list's items and a map's pairs, each at the depth given
struct ListSeed(usize);
impl<'de> DeserializeSeed<'de> for ListSeed {
    type Value = Val;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Val, D::Error> { d.deserialize_seq(self) }
}
impl<'de> Visitor<'de> for ListSeed {
    type Value = Val;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a list") }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Val, A::Error> {
        let mut l = Vec::with_capacity(a.size_hint().unwrap_or(0).min(4096));
        while let Some(v) = a.next_element_seed(ValSeed(self.0))? { l.push(v); }
        Ok(Val::List(l))
    }
}
struct MapSeed(usize);
impl<'de> DeserializeSeed<'de> for MapSeed {
    type Value = Val;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Val, D::Error> { d.deserialize_seq(self) }
}
impl<'de> Visitor<'de> for MapSeed {
    type Value = Val;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a map's pairs") }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Val, A::Error> {
        let mut m = Vec::with_capacity(a.size_hint().unwrap_or(0).min(4096));
        while let Some(kv) = a.next_element_seed(PairSeed(self.0))? { m.push(kv); }
        Ok(Val::Map(m))
    }
}
// (a pair is a tuple of two on the wire, as (String, Val) was)
struct PairSeed(usize);
impl<'de> DeserializeSeed<'de> for PairSeed {
    type Value = (String, Val);
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(String, Val), D::Error> { d.deserialize_tuple(2, self) }
}
impl<'de> Visitor<'de> for PairSeed {
    type Value = (String, Val);
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a key and a value") }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<(String, Val), A::Error> {
        let k: String = a.next_element()?.ok_or_else(|| de::Error::invalid_length(0, &self))?;
        let v = a.next_element_seed(ValSeed(self.0))?.ok_or_else(|| de::Error::invalid_length(1, &self))?;
        Ok((k, v))
    }
}

struct AnyVisitor(usize);
impl<'de> Visitor<'de> for AnyVisitor {
    type Value = Val;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("any value") }
    fn visit_unit<E>(self) -> Result<Val, E> { Ok(Val::Null) }
    fn visit_none<E>(self) -> Result<Val, E> { Ok(Val::Null) }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Val, D::Error> { ValSeed(self.0).deserialize(d) }
    fn visit_bool<E>(self, b: bool) -> Result<Val, E> { Ok(Val::Bool(b)) }
    fn visit_i64<E>(self, i: i64) -> Result<Val, E> { Ok(Val::Int(i)) }
    fn visit_u64<E>(self, u: u64) -> Result<Val, E> { Ok(if u <= i64::MAX as u64 { Val::Int(u as i64) } else { Val::Num(u as f64) }) }
    fn visit_f64<E>(self, f: f64) -> Result<Val, E> { Ok(Val::num(f)) }
    fn visit_str<E>(self, s: &str) -> Result<Val, E> { Ok(Val::Str(s.to_string())) }
    fn visit_string<E>(self, s: String) -> Result<Val, E> { Ok(Val::Str(s)) }
    fn visit_seq<A: SeqAccess<'de>>(self, a: A) -> Result<Val, A::Error> { ListSeed(self.0 + 1).visit_seq(a) }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Val, A::Error> {
        let mut m = Vec::new();
        while let Some(k) = a.next_key::<String>()? { m.push((k, a.next_value_seed(ValSeed(self.0 + 1))?)); }
        Ok(Val::Map(m))
    }
}

impl<'de> Deserialize<'de> for Val {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Val, D::Error> { ValSeed(0).deserialize(d) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_goes_over_the_wire_and_back() {
        let v = val!({ "a": 1, "b": 2.5, "c": "щ", "d": Val::List(vec![Val::Null, true.into(), (-7i64).into()]), "e": val!({ "x": f64::MAX }) });
        let b = postcard::to_allocvec(&v).unwrap();
        assert_eq!(postcard::from_bytes::<Val>(&b).unwrap(), v);
        let j = serde_json::to_string(&v).unwrap();
        assert_eq!(j, r#"{"a":1,"b":2.5,"c":"щ","d":[null,true,-7],"e":{"x":1.7976931348623157e+308}}"#);
        assert_eq!(serde_json::from_str::<Val>(&j).unwrap(), v);
    }

    // n lists one in another, a null at the bottom
    fn nested(n: usize) -> Val { (0..n).fold(Val::Null, |v, _| Val::List(vec![v])) }

    #[test]
    fn a_value_nested_too_deep_is_an_error_not_a_stack_overflow() {
        // as deep as allowed: read, the binary and the JSON way
        let ok = nested(MAX_DEPTH);
        assert_eq!(postcard::from_bytes::<Val>(&postcard::to_allocvec(&ok).unwrap()).unwrap(), ok);
        assert_eq!(serde_json::from_str::<Val>(&serde_json::to_string(&ok).unwrap()).unwrap(), ok);
        let deep = val!({ "a": nested(MAX_DEPTH - 1) });
        assert_eq!(postcard::from_bytes::<Val>(&postcard::to_allocvec(&deep).unwrap()).unwrap(), deep);
        // one deeper: refused
        let over = nested(MAX_DEPTH + 1);
        assert!(postcard::from_bytes::<Val>(&postcard::to_allocvec(&over).unwrap()).is_err());
        let over_map = val!({ "a": nested(MAX_DEPTH) });
        assert!(postcard::from_bytes::<Val>(&postcard::to_allocvec(&over_map).unwrap()).is_err());
        assert!(serde_json::from_str::<Val>(&serde_json::to_string(&over).unwrap()).is_err());
        // half a million lists in a frame of 1 MB (List = variant 5, one item), never built as a value: an error at once
        let mut b = Vec::with_capacity(1 << 20);
        for _ in 0..500_000 { b.extend_from_slice(&[5, 1]); }
        b.push(0);
        assert!(postcard::from_bytes::<Val>(&b).is_err());
        // a variant past the last
        assert!(postcard::from_bytes::<Val>(&[7]).is_err());
    }
}
