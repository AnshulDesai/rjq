// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! The text escapes of jq's `@html`, `@sh`, `@csv` and `@tsv`.

#![allow(unused_labels)]

#[derive(Clone, Copy)]
enum Format {
    Html,
    Sh,
    Csv,
    Tsv,
}

#[inline]
fn special(format: Format, b: u8) -> bool
{
    match format {
        Format::Html => b == b'&' || b == b'<' || b == b'>' || b == b'\'' || b == b'"' || b == 0,
        Format::Sh => b == b'\'' || b == 0,
        Format::Csv => b == b'"' || b == 0,
        Format::Tsv => b == b'\t' || b == b'\r' || b == b'\n' || b == b'\\' || b == 0,
    }
}

#[inline]
fn push_escape(out: &mut String, format: Format, b: u8)
{
    let escape = match format {
        Format::Html => match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'\'' => "&apos;",
            b'"' => "&quot;",
            _ => "\\0",
        },
        Format::Sh => match b {
            b'\'' => "'\\''",
            _ => "\\0",
        },
        Format::Csv => match b {
            b'"' => "\"\"",
            _ => "\\0",
        },
        Format::Tsv => match b {
            b'\t' => "\\t",
            b'\r' => "\\r",
            b'\n' => "\\n",
            b'\\' => "\\\\",
            _ => "\\0",
        },
    };
    out.push_str(escape);
}

#[inline]
fn escape(out: &mut String, s: &str, format: Format)
{
    let mut rest = s;
    'runs: loop {
        let bytes = rest.as_bytes();
        let mut i = 0;
        'plain: while i < bytes.len() && !special(format, bytes[i]) {
            i += 1;
        }
        if i == bytes.len() {
            out.push_str(rest);
            return;
        }
        out.push_str(&rest[..i]);
        push_escape(out, format, bytes[i]);
        rest = &rest[i + 1..];
    }
}

/// jq's `@html` of a text.
#[inline]
pub fn html_escape(s: &str) -> String
{
    let mut out = String::with_capacity(s.len());
    escape(&mut out, s, Format::Html);
    out
}

/// Appends jq's `@sh` of a text: the text in single quotes.
#[inline]
pub fn sh_quote(out: &mut String, s: &str)
{
    out.push('\'');
    escape(out, s, Format::Sh);
    out.push('\'');
}

/// Appends jq's `@csv` field for a text: the text in double quotes.
#[inline]
pub fn csv_field(out: &mut String, s: &str)
{
    out.push('"');
    escape(out, s, Format::Csv);
    out.push('"');
}

/// Appends jq's `@tsv` field for a text.
#[inline]
pub fn tsv_field(out: &mut String, s: &str)
{
    escape(out, s, Format::Tsv);
}
