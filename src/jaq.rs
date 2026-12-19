//! Native builtins that jaq 3.2 has and jq 1.8 lacks; `JAQ_JQ` defines the rest in jq.
use crate::builtins::Ctx;
use crate::fmt::{cbor, csv, toml, xml, yaml};
use std::io::{BufRead, Write};
use crate::json;
use crate::value::{str_bytes, Kind, Value};

/// jaq's extra builtins written in jq. `builtins` leaves them out, so jq's list stays as it is.
pub const JAQ_JQ: &str = include_str!("jaq.jq");

// A value as jaq shows it in errors: JSON, but a byte string as `b"..."`.
pub fn show(v: &Value) -> String {
    let b = match v {
        Value::Bytes(b) => b,
        _ => return json::to_json(v),
    };
    let mut out = String::from("b\"");
    for &c in b.iter() {
        match c {
            0x08 => out.push_str("\\b"),
            0x0c => out.push_str("\\f"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            0x00..=0x1f | 0x7f..=0xff => out.push_str(&format!("\\x{:02x}", c)),
            _ => out.push(c as char),
        }
    }
    out.push('"');
    out
}

// jaq takes only text strings where it needs UTF-8.
fn text(v: &Value) -> Result<&str, String> {
    match v {
        Value::Str(_) | Value::Tiny(..) => Ok(v.as_str().unwrap_or("")),
        _ => Err(format!("cannot use {} as string", show(v))),
    }
}

// Byte input: a text string's UTF-8 or a byte string's bytes.
fn bytes(v: &Value) -> Result<&[u8], String> {
    match v.kind() {
        Kind::String => Ok(str_bytes(v)),
        _ => Err(format!("cannot use {} as string", show(v))),
    }
}

/// `fromyaml` and the like: `[values, error]`, where the error, or null, follows the values read before it.
#[inline(never)]
pub fn from_format(input: &Value, name: &str) -> Result<Value, String> {
    let fail = |what: &str, e: String| Value::string(format!("cannot parse {} as {}: {}", show(input), what, e));
    let (vals, err) = match name {
        "yaml" => {
            let (vals, e) = yaml::parse_docs(text(input)?);
            (vals, e.map(|e| Value::string(yaml::from_error(input, &e))))
        }
        "xml" => {
            let (vals, e) = xml::parse_partial(text(input)?);
            (vals, e.map(|e| fail("XML", e)))
        }
        "toml" => match toml::parse(text(input)?) {
            Ok(vals) => (vals, None),
            Err(e) => (Vec::new(), Some(fail("TOML", e))),
        },
        "cbor" => {
            let d = bytes(input)?;
            let mut pos = 0;
            let mut vals = Vec::new();
            let mut err = None;
            while let Some(r) = cbor::next(d, &mut pos) {
                match r {
                    Ok(v) => vals.push(v),
                    Err(e) => {
                        err = Some(fail("CBOR", e));
                        break;
                    }
                }
            }
            (vals, err)
        }
        _ => {
            let d = bytes(input)?;
            let mut pos = 0;
            let mut vals = Vec::new();
            let mut width = 0;
            while let Some(row) = csv::next_row_sized(d, input.as_str(), &mut pos, name == "tsv", &mut width) {
                vals.push(row);
            }
            (vals, None)
        }
    };
    Ok(Value::arr(vec![Value::arr(vals), err.unwrap_or(Value::Null)]))
}

/// `toyaml` and the like.
#[inline(never)]
pub fn to_format(input: &Value, name: &str) -> Result<Value, String> {
    let fail = |what: &str, e: String| format!("cannot serialise {} as {}: {}", show(input), what, e);
    let mut s = String::new();
    match name {
        "yaml" => return Ok(Value::string(yaml::to_flow(input))),
        "cbor" => {
            let mut out = Vec::new();
            cbor::write(input, &mut out);
            return Ok(Value::bytes(out));
        }
        "toml" => toml::write(input, &mut s).map_err(|e| fail("TOML", e))?,
        "xml" => xml::write(input, &mut s).map_err(|e| fail("XML", e))?,
        _ => {
            let tsv = name == "tsv";
            let mut out = Vec::new();
            csv::write(input, tsv, &mut out).map_err(|e| fail(if tsv { "TSV" } else { "CSV" }, e))?;
            return Ok(Value::string(json::utf8_lossy(out)));
        }
    }
    Ok(Value::string(s))
}

/// `tobytes`: a string's bytes, or an array of bytes and strings, flattened.
#[inline(never)]
pub fn to_bytes(input: &Value) -> Result<Value, String> {
    if let Value::Bytes(_) = input {
        return Ok(input.clone());
    }
    let mut out = Vec::new();
    let mut stack = vec![input];
    while let Some(v) = stack.pop() {
        match v {
            Value::Arr(a) => {
                let mut i = a.len();
                while i > 0 {
                    i -= 1;
                    stack.push(&a[i]);
                }
            }
            _ if v.kind() == Kind::String => out.extend_from_slice(str_bytes(v)),
            _ => match v.as_f64() {
                Some(x) if x >= 0.0 && x <= 255.0 && x.fract() == 0.0 => out.push(x as u8),
                _ => return Err(format!("cannot convert {} to bytes", show(v))),
            },
        }
    }
    Ok(Value::bytes(out))
}

// Every match of `pats` in one left-to-right pass, as jaq's Aho-Corasick replace does.
fn replace(s: &str, pats: &[&str], reps: &[&str]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    'outer: while i < s.len() {
        let rest = &s[i..];
        let mut k = 0;
        while k < pats.len() {
            if rest.starts_with(pats[k]) {
                out.push_str(reps[k]);
                i += pats[k].len();
                continue 'outer;
            }
            k += 1;
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    out
}

const HTML_PATS: [&str; 5] = ["<", ">", "&", "'", "\""];
const HTML_REPS: [&str; 5] = ["&lt;", "&gt;", "&amp;", "&apos;", "&quot;"];

/// One of jaq's string builtins on `input`.
#[inline(never)]
pub fn text_op(input: &Value, name: &str) -> Result<Value, String> {
    let s = text(input)?;
    let out = match name {
        "escape_html" => replace(s, &HTML_PATS, &HTML_REPS),
        "unescape_html" => replace(s, &HTML_REPS, &HTML_PATS),
        "escape_sh" => s.replace('\'', "'\\''"),
        "encode_uri" => {
            let mut out = String::with_capacity(s.len());
            for b in s.bytes() {
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' || b == b'~' {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{:02X}", b));
                }
            }
            out
        }
        "decode_uri" => json::utf8_lossy(decode_uri(s.as_bytes())),
        "encode_base64" => crate::builtins::base64_encode(s.as_bytes()),
        _ => json::utf8_lossy(decode_base64(s.as_bytes())?),
    };
    Ok(Value::string(out))
}

// A `%` not followed by two hex digits stays as it is.
fn decode_uri(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn b64(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a' + 26) as u32),
        b'0'..=b'9' => Some((c - b'0' + 52) as u32),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn bad_symbol(at: usize, c: u8) -> String {
    format!("Invalid symbol {}, offset {}.", c, at)
}

/// Strict padded base64, failing with the base64 crate's messages, as jaq's `decode_base64`.
pub fn decode_base64(d: &[u8]) -> Result<Vec<u8>, String> {
    let rem = d.len() % 4;
    if rem == 1 && d[d.len() - 1] != b'=' && b64(d[d.len() - 1]).is_none() {
        return Err(bad_symbol(d.len() - 1, d[d.len() - 1]));
    }
    // Every quad but the last goes whole; the last may hold padding.
    let quads = d.len().saturating_sub(rem).saturating_sub(if rem == 0 { 4 } else { 0 });
    let mut out = Vec::with_capacity(d.len() / 4 * 3 + 3);
    let mut i = 0;
    while i < quads {
        let mut n: u32 = 0;
        let mut k = 0;
        while k < 4 {
            match b64(d[i + k]) {
                Some(v) => n = (n << 6) | v,
                None => return Err(bad_symbol(i + k, d[i + k])),
            }
            k += 1;
        }
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
        i += 4;
    }
    let mut morsels = [0u32; 4];
    let mut count = 0;
    let mut pads = 0;
    let mut first_pad = 0;
    let mut last = 0u8;
    let mut k = 0;
    while quads + k < d.len() {
        let c = d[quads + k];
        if c == b'=' {
            if k < 2 {
                return Err(bad_symbol(quads + k, c));
            }
            if pads == 0 {
                first_pad = k;
            }
            pads += 1;
        } else if pads > 0 {
            return Err(bad_symbol(quads + first_pad, b'='));
        } else {
            match b64(c) {
                Some(v) => morsels[count] = v,
                None => return Err(bad_symbol(quads + k, c)),
            }
            last = c;
            count += 1;
        }
        k += 1;
    }
    if !d.is_empty() && count < 2 {
        return Err(format!("Invalid input length: {}", quads + count));
    }
    if (pads + count) % 4 != 0 {
        return Err("Invalid padding".to_string());
    }
    let take = count * 6 / 8;
    let mut n = (morsels[0] << 26) | (morsels[1] << 20) | (morsels[2] << 14) | (morsels[3] << 8);
    let mask = if take == 0 { u32::MAX } else { u32::MAX >> (take * 8) };
    if n & mask != 0 {
        return Err(format!("Invalid last symbol {}, offset {}.", last, quads + count - 1));
    }
    let mut j = 0;
    while j < take {
        out.push((n >> 24) as u8);
        n <<= 8;
        j += 1;
    }
    Ok(out)
}

/// C's `ilogb`, with glibc's results for zero, NaN and infinity.
pub fn ilogb(x: f64) -> f64 {
    if x == 0.0 || x.is_nan() {
        return i32::MIN as f64;
    }
    if x.is_infinite() {
        return i32::MAX as f64;
    }
    let bits = x.abs().to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i64;
    if exp == 0 {
        // Subnormal: count from the highest set bit of the fraction.
        let frac = bits & ((1u64 << 52) - 1);
        return (-1023 - (frac.leading_zeros() as i64 - 12)) as f64;
    }
    (exp - 1023) as f64
}

/// `repl`: reads programs line by line from the terminal and prints what each gives on `input`.
#[inline(never)]
pub fn repl(input: &Value, ctx: &Ctx) {
    let tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty");
    if let Ok(t) = tty {
        if let Ok(w) = t.try_clone() {
            return repl_on(input, ctx, std::io::BufReader::new(t), w);
        }
    }
    repl_on(input, ctx, std::io::BufReader::new(std::io::stdin()), std::io::stderr());
}

// The loop of `repl`, reading lines from `lines` and writing prompts to `prompt`.
fn repl_on<R: BufRead, W: Write>(input: &Value, ctx: &Ctx, mut lines: R, mut prompt: W) {
    let opts = crate::program::Options { lib_paths: ctx.search_list.clone(), origin: ctx.jq_origin.as_str().unwrap_or("").to_string(), prog_dir: ".".to_string() };
    loop {
        let _ = write!(prompt, "{}> ", "  ".repeat(ctx.repl_depth));
        let _ = prompt.flush();
        let mut line = String::new();
        match lines.read_line(&mut line) {
            Ok(0) | Err(_) => {
                let _ = writeln!(prompt);
                return;
            }
            Ok(_) => {}
        }
        if line.trim().is_empty() {
            continue;
        }
        let compiled = match crate::program::compile(&line, &[], &opts) {
            Ok(c) => c,
            Err(errs) => {
                eprint!("{}", crate::program::report(&errs, &line));
                continue;
            }
        };
        let mut inner = Ctx::new();
        inner.search_list = ctx.search_list.clone();
        inner.jq_origin = ctx.jq_origin.clone();
        inner.prog_origin = ctx.prog_origin.clone();
        inner.debug_style = ctx.debug_style.clone();
        inner.out_style = ctx.out_style.clone();
        inner.repl_depth = ctx.repl_depth + 1;
        let mut vm = crate::vm::Vm::new(compiled.prog, compiled.globals, inner);
        vm.start(input.clone());
        let mut out = std::io::stdout();
        while let Some(step) = vm.next() {
            match step {
                crate::vm::Step::Out(v) => {
                    let mut s = String::new();
                    json::dump(&v, &ctx.out_style, &mut s);
                    s.push('\n');
                    let _ = out.write_all(s.as_bytes());
                    let _ = out.flush();
                }
                crate::vm::Step::Err(e) => {
                    match e.as_str() {
                        Some(m) => eprintln!("jq: error (at <unknown>): {}", m),
                        None => eprintln!("jq: error (at <unknown>) (not a string): {}", json::to_json(&e)),
                    }
                    break;
                }
                crate::vm::Step::Halt(..) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(s: &str) -> String {
        match decode_base64(s.as_bytes()) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => e,
        }
    }

    #[test]
    fn base64_errors() {
        assert_eq!(dec("YcOp"), "aé");
        assert_eq!(dec(""), "");
        assert_eq!(dec("YQ"), "Invalid padding");
        assert_eq!(dec("YQ="), "Invalid padding");
        assert_eq!(dec("YR=="), "Invalid last symbol 82, offset 1.");
        assert_eq!(dec("Y"), "Invalid input length: 1");
        assert_eq!(dec("YWJj\n"), "Invalid symbol 10, offset 4.");
        assert_eq!(dec("YQ==YQ=="), "Invalid symbol 61, offset 2.");
        assert_eq!(dec("===="), "Invalid symbol 61, offset 0.");
    }

    #[test]
    fn ilogb_edges() {
        assert_eq!(ilogb(8.0), 3.0);
        assert_eq!(ilogb(0.1), -4.0);
        assert_eq!(ilogb(1e-310), -1030.0);
        assert_eq!(ilogb(0.0), i32::MIN as f64);
    }

    #[test]
    fn html_one_pass() {
        assert_eq!(replace("&amp;lt;", &HTML_REPS, &HTML_PATS), "&lt;");
    }
}
