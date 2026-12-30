//! Shared JSON reader for the launcher and service. Callers cap the input size.
use std::collections::BTreeMap;
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}
impl Value {
    pub fn get(&self, k: &str) -> Option<&Self> {
        if let Self::Object(o) = self {
            o.get(k)
        } else {
            None
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(s) = self {
            Some(s)
        } else {
            None
        }
    }
}

pub fn parse(input: &str) -> Result<Value, String> {
    let mut p = Parser { input, i: 0 };
    let v = p.value(0)?;
    p.ws();
    if p.i == input.len() {
        Ok(v)
    } else {
        p.err("extra JSON data")
    }
}
struct Parser<'a> {
    input: &'a str,
    i: usize,
}
impl Parser<'_> {
    fn err<T>(&self, msg: &str) -> Result<T, String> {
        Err(format!("{msg} at byte {}", self.i))
    }
    fn next(&self) -> Option<u8> {
        self.input.as_bytes().get(self.i).copied()
    }
    fn take(&mut self, c: u8) -> bool {
        if self.next() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn ws(&mut self) {
        while matches!(self.next(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.i += 1;
        }
    }
    fn literal(&mut self, s: &str, v: Value) -> Result<Value, String> {
        if self.input[self.i..].starts_with(s) {
            self.i += s.len();
            Ok(v)
        } else {
            self.err("invalid literal")
        }
    }
    fn value(&mut self, depth: u8) -> Result<Value, String> {
        if depth > 48 {
            return self.err("JSON nesting too deep");
        }
        self.ws();
        match self.next() {
            Some(b'{') => self.object(depth + 1),
            Some(b'[') => self.array(depth + 1),
            Some(b'"') => self.string().map(Value::String),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number().map(Value::Number),
            _ => self.err("expected JSON value"),
        }
    }
    fn object(&mut self, depth: u8) -> Result<Value, String> {
        self.i += 1;
        self.ws();
        let mut map = BTreeMap::new();
        if self.take(b'}') {
            return Ok(Value::Object(map));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            if !self.take(b':') {
                return self.err("missing colon");
            }
            let value = self.value(depth)?;
            if map.insert(key, value).is_some() {
                return self.err("duplicate object key");
            }
            self.ws();
            if self.take(b'}') {
                return Ok(Value::Object(map));
            }
            if !self.take(b',') {
                return self.err("missing comma");
            }
        }
    }
    fn array(&mut self, depth: u8) -> Result<Value, String> {
        self.i += 1;
        self.ws();
        let mut values = Vec::new();
        if self.take(b']') {
            return Ok(Value::Array(values));
        }
        loop {
            values.push(self.value(depth)?);
            self.ws();
            if self.take(b']') {
                return Ok(Value::Array(values));
            }
            if !self.take(b',') {
                return self.err("missing comma");
            }
        }
    }
    fn hex(&mut self) -> Result<u32, String> {
        let mut n = 0;
        for _ in 0..4 {
            let c = self
                .next()
                .and_then(|x| (x as char).to_digit(16))
                .ok_or_else(|| format!("invalid Unicode escape at byte {}", self.i))?;
            self.i += 1;
            n = (n << 4) | c;
        }
        Ok(n)
    }
    fn string(&mut self) -> Result<String, String> {
        if !self.take(b'"') {
            return self.err("expected string");
        }
        let mut s = String::new();
        loop {
            match self.next() {
                None => return self.err("unterminated string"),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(s);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let Some(e) = self.next() else {
                        return self.err("incomplete escape");
                    };
                    self.i += 1;
                    match e {
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'/' => s.push('/'),
                        b'b' => s.push('\u{8}'),
                        b'f' => s.push('\u{c}'),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        b'u' => {
                            let mut a = self.hex()?;
                            if (0xd800..=0xdbff).contains(&a) {
                                if !self.take(b'\\') || !self.take(b'u') {
                                    return self.err("missing low surrogate");
                                }
                                let b = self.hex()?;
                                if !(0xdc00..=0xdfff).contains(&b) {
                                    return self.err("invalid low surrogate");
                                }
                                a = 0x10000 + ((a - 0xd800) << 10) + (b - 0xdc00);
                            }
                            let Some(ch) = char::from_u32(a) else {
                                return self.err("invalid Unicode code point");
                            };
                            s.push(ch);
                        }
                        _ => return self.err("invalid escape"),
                    }
                }
                Some(0..=31) => return self.err("unescaped control character"),
                Some(_) => {
                    let ch = self.input[self.i..].chars().next().expect("byte exists");
                    self.i += ch.len_utf8();
                    s.push(ch);
                }
            }
        }
    }
    fn digits(&mut self) -> bool {
        let a = self.i;
        while matches!(self.next(), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        self.i > a
    }
    fn number(&mut self) -> Result<String, String> {
        let a = self.i;
        self.take(b'-');
        if !self.take(b'0') && !self.digits() {
            return self.err("missing integer");
        }
        if self.take(b'.') && !self.digits() {
            return self.err("missing fractional part");
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') {
                self.take(b'-');
            }
            if !self.digits() {
                return self.err("missing exponent");
            }
        }
        Ok(self.input[a..self.i].to_string())
    }
}
