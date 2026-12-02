//! JSON control messages (§1): every text frame is one object with a string `t`; unknown types are ignored.

use serde_json::{Map, Value};

/// A message under construction: `msg("ping").num("ts", 1).build()`.
pub struct Builder(Map<String, Value>);

pub fn msg(t: &str) -> Builder {
    let mut m = Map::new();
    m.insert("t".into(), Value::String(t.into()));
    Builder(m)
}

impl Builder {
    pub fn str(mut self, k: &str, v: impl Into<String>) -> Self {
        self.0.insert(k.into(), Value::String(v.into()));
        self
    }
    pub fn num(mut self, k: &str, v: impl Into<serde_json::Number>) -> Self {
        self.0.insert(k.into(), Value::Number(v.into()));
        self
    }
    pub fn bool(mut self, k: &str, v: bool) -> Self {
        self.0.insert(k.into(), Value::Bool(v));
        self
    }
    pub fn value(mut self, k: &str, v: Value) -> Self {
        self.0.insert(k.into(), v);
        self
    }
    pub fn build(self) -> Value {
        Value::Object(self.0)
    }
}

/// Reading fields leniently: wrong types read as absent (design rule: malformed → ignore).
pub trait Read {
    fn t(&self) -> Option<&str>;
    fn s(&self, k: &str) -> Option<&str>;
    fn u(&self, k: &str) -> Option<u64>;
    fn b(&self, k: &str) -> Option<bool>;
}

impl Read for Value {
    fn t(&self) -> Option<&str> {
        self.s("t")
    }
    fn s(&self, k: &str) -> Option<&str> {
        self.get(k)?.as_str()
    }
    fn u(&self, k: &str) -> Option<u64> {
        let v = self.get(k)?;
        v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < 9e15).map(|f| f as u64))
    }
    fn b(&self, k: &str) -> Option<bool> {
        self.get(k)?.as_bool()
    }
}

/// Parses one text frame; `None` unless it is an object with a string `t` (design rule 1).
pub fn parse(text: &str) -> Option<Value> {
    if text.len() > crate::consts::MAX_TEXT_FRAME {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    v.t()?;
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_reads() {
        let m = msg("ping").num("ts", 1_700_000_000_000u64).bool("x", true).build();
        assert_eq!(m.to_string(), r#"{"t":"ping","ts":1700000000000,"x":true}"#);
        assert_eq!(m.t(), Some("ping"));
        assert_eq!(m.u("ts"), Some(1_700_000_000_000));
        assert_eq!(m.b("x"), Some(true));
    }

    #[test]
    fn lenient_reading() {
        let m = parse(r#"{"t":"x","n":"5","f":3.0,"neg":-1}"#).unwrap();
        assert_eq!(m.u("n"), None, "a string is not a number");
        assert_eq!(m.u("f"), Some(3), "a whole float is fine");
        assert_eq!(m.u("neg"), None);
    }

    #[test]
    fn only_objects_with_a_type() {
        assert!(parse(r#"{"t":"hello"}"#).is_some());
        assert!(parse(r#"{"type":"hello"}"#).is_none());
        assert!(parse(r#"["t"]"#).is_none());
        assert!(parse("not json").is_none());
    }
}
