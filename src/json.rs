//! Service-side JSON helpers. The launcher only uses the shared reader.
#[path = "json_read.rs"]
mod read;
pub use read::{Value, parse};

impl Value {
    pub fn as_array(&self) -> Option<&[Self]> {
        if let Self::Array(s) = self {
            Some(s)
        } else {
            None
        }
    }
}

fn push_quoted(dst: &mut String, input: &str) {
    use std::fmt::Write;
    dst.push('"');
    for c in input.chars() {
        match c {
            '"' => dst.push_str("\\\""),
            '\\' => dst.push_str("\\\\"),
            '\n' => dst.push_str("\\n"),
            '\r' => dst.push_str("\\r"),
            '\t' => dst.push_str("\\t"),
            c if (c as u32) < 32 => {
                let _ = write!(dst, "\\u{:04x}", c as u32);
            }
            c => dst.push(c),
        }
    }
    dst.push('"');
}
fn push(dst: &mut String, v: &Value) {
    match v {
        Value::Null => dst.push_str("null"),
        Value::Bool(b) => dst.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => dst.push_str(n),
        Value::String(s) => push_quoted(dst, s),
        Value::Array(a) => {
            dst.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    dst.push(',');
                }
                push(dst, v);
            }
            dst.push(']');
        }
        Value::Object(o) => {
            dst.push('{');
            for (i, (k, v)) in o.iter().enumerate() {
                if i > 0 {
                    dst.push(',');
                }
                push_quoted(dst, k);
                dst.push(':');
                push(dst, v);
            }
            dst.push('}');
        }
    }
}
pub fn stringify(v: &Value) -> String {
    let mut out = String::new();
    push(&mut out, v);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_and_roundtrip() {
        let x = parse(r#"{"内容":"🌾\ud83c\udf3e","items":[-12e-2,0,null,true,"x\n"]}"#).unwrap();
        assert_eq!(x.get("内容").and_then(Value::as_str), Some("🌾🌾"));
        assert_eq!(x.get("items").and_then(Value::as_array).unwrap().len(), 5);
        assert_eq!(parse(&stringify(&x)).unwrap(), x);
    }
    #[test]
    fn rejects_ambiguous_input() {
        for s in [
            r#"{"id":1,"id":2}"#,
            "01",
            "1.",
            "-",
            "[1,]",
            r#""\uDC00""#,
            "true false",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
    }
}
