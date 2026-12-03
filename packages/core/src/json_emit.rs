use crate::json_number::julia_float_repr;
use crate::json_value::JVal;

pub fn emit_jval(v: &JVal) -> String {
    let mut out = String::new();
    write_jval(&mut out, v);
    out
}

fn write_jval(out: &mut String, v: &JVal) {
    match v {
        JVal::Null => out.push_str("null"),
        JVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JVal::Int(i) => out.push_str(&i.to_string()),
        JVal::Float(x) => out.push_str(&julia_float_repr(*x)),
        JVal::Str(s) => write_jstr(out, s),
        JVal::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_jval(out, item);
            }
            out.push(']');
        }
        JVal::Obj(d) => {
            out.push('{');
            for (i, (k, val)) in d.iter_pairs().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_jstr(out, k);
                out.push(':');
                write_jval(out, val);
            }
            out.push('}');
        }
    }
}

fn write_jstr(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            _ if (c as u32) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            _ => out.push(c),
        }
    }
    out.push('"');
}
