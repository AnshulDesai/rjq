// Generated from src/lib.rt by tools/strip_contracts.py, without its contracts. Do not edit.
//! Bytes as text, with U+FFFD where they aren't UTF-8, as jq makes every string it reads.

#![allow(unused_labels)]

/// The bytes as text, with jq's U+FFFD for each bad sequence.
#[inline]
pub fn utf8_lossy(bytes: Vec<u8>) -> String
{
    match into_text(bytes) {
        Ok(text) => text,
        Err(back) => replace_bad(&back),
    }
}

const WANTS: [u8; 256] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    3, 3, 3, 3, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// How many continuation bytes `c` wants, or 0 for a byte that starts no longer character.
#[inline]
fn wants(c: u8) -> usize
{
    WANTS[c as usize] as usize
}

// At `c * 4 + d / 64`, so that the test is one load: in mixed bytes, a branch on each part is a coin toss.
const STARTS_NOTHING: [u8; 1024] = [
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1,
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1,
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1,
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1,
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1,
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1,
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];

/// Whether `c` followed by `d` is one unit: `c` wants no byte after it, or `d` continues nothing.
#[inline]
fn starts_nothing(c: u8, d: u8) -> bool
{
    STARTS_NOTHING[c as usize * 4 + (d / 64) as usize] != 0
}

/// The first byte, or 0xff, which continues nothing, if there is none.
#[inline]
fn first(b: &[u8]) -> u8
{
    match b {
        [x, ..] => *x,
        [] => 0xff,
    }
}

// Each is four bytes, so the copy has one size and `truncate` keeps the right part of it.
const UNITS: [&str; 129] = [
    "\u{0}\0\0\0", "\u{1}\0\0\0", "\u{2}\0\0\0", "\u{3}\0\0\0", "\u{4}\0\0\0", "\u{5}\0\0\0", "\u{6}\0\0\0", "\u{7}\0\0\0",
    "\u{8}\0\0\0", "\u{9}\0\0\0", "\u{a}\0\0\0", "\u{b}\0\0\0", "\u{c}\0\0\0", "\u{d}\0\0\0", "\u{e}\0\0\0", "\u{f}\0\0\0",
    "\u{10}\0\0\0", "\u{11}\0\0\0", "\u{12}\0\0\0", "\u{13}\0\0\0", "\u{14}\0\0\0", "\u{15}\0\0\0", "\u{16}\0\0\0", "\u{17}\0\0\0",
    "\u{18}\0\0\0", "\u{19}\0\0\0", "\u{1a}\0\0\0", "\u{1b}\0\0\0", "\u{1c}\0\0\0", "\u{1d}\0\0\0", "\u{1e}\0\0\0", "\u{1f}\0\0\0",
    "\u{20}\0\0\0", "\u{21}\0\0\0", "\u{22}\0\0\0", "\u{23}\0\0\0", "\u{24}\0\0\0", "\u{25}\0\0\0", "\u{26}\0\0\0", "\u{27}\0\0\0",
    "\u{28}\0\0\0", "\u{29}\0\0\0", "\u{2a}\0\0\0", "\u{2b}\0\0\0", "\u{2c}\0\0\0", "\u{2d}\0\0\0", "\u{2e}\0\0\0", "\u{2f}\0\0\0",
    "\u{30}\0\0\0", "\u{31}\0\0\0", "\u{32}\0\0\0", "\u{33}\0\0\0", "\u{34}\0\0\0", "\u{35}\0\0\0", "\u{36}\0\0\0", "\u{37}\0\0\0",
    "\u{38}\0\0\0", "\u{39}\0\0\0", "\u{3a}\0\0\0", "\u{3b}\0\0\0", "\u{3c}\0\0\0", "\u{3d}\0\0\0", "\u{3e}\0\0\0", "\u{3f}\0\0\0",
    "\u{40}\0\0\0", "\u{41}\0\0\0", "\u{42}\0\0\0", "\u{43}\0\0\0", "\u{44}\0\0\0", "\u{45}\0\0\0", "\u{46}\0\0\0", "\u{47}\0\0\0",
    "\u{48}\0\0\0", "\u{49}\0\0\0", "\u{4a}\0\0\0", "\u{4b}\0\0\0", "\u{4c}\0\0\0", "\u{4d}\0\0\0", "\u{4e}\0\0\0", "\u{4f}\0\0\0",
    "\u{50}\0\0\0", "\u{51}\0\0\0", "\u{52}\0\0\0", "\u{53}\0\0\0", "\u{54}\0\0\0", "\u{55}\0\0\0", "\u{56}\0\0\0", "\u{57}\0\0\0",
    "\u{58}\0\0\0", "\u{59}\0\0\0", "\u{5a}\0\0\0", "\u{5b}\0\0\0", "\u{5c}\0\0\0", "\u{5d}\0\0\0", "\u{5e}\0\0\0", "\u{5f}\0\0\0",
    "\u{60}\0\0\0", "\u{61}\0\0\0", "\u{62}\0\0\0", "\u{63}\0\0\0", "\u{64}\0\0\0", "\u{65}\0\0\0", "\u{66}\0\0\0", "\u{67}\0\0\0",
    "\u{68}\0\0\0", "\u{69}\0\0\0", "\u{6a}\0\0\0", "\u{6b}\0\0\0", "\u{6c}\0\0\0", "\u{6d}\0\0\0", "\u{6e}\0\0\0", "\u{6f}\0\0\0",
    "\u{70}\0\0\0", "\u{71}\0\0\0", "\u{72}\0\0\0", "\u{73}\0\0\0", "\u{74}\0\0\0", "\u{75}\0\0\0", "\u{76}\0\0\0", "\u{77}\0\0\0",
    "\u{78}\0\0\0", "\u{79}\0\0\0", "\u{7a}\0\0\0", "\u{7b}\0\0\0", "\u{7c}\0\0\0", "\u{7d}\0\0\0", "\u{7e}\0\0\0", "\u{7f}\0\0\0",
    "\u{fffd}\0",
];

/// Appends `c` if it is ASCII, else U+FFFD.
#[inline]
fn push_unit(out: &mut String, c: u8)
{
    let end = out.len() + 1 + 2 * (c / 128) as usize;
    out.push_str(&UNITS[if c < 0x80 { c as usize } else { 128 }][..4]);
    out.truncate(end);
}

/// The bits of the character that a start byte gives.
#[inline]
fn lead(c: u8) -> u32
{
    if c < 0xe0 {
        (c - 0xc0) as u32
    } else if c < 0xf0 {
        (c - 0xe0) as u32
    } else {
        (c - 0xf0) as u32
    }
}

/// The least character that a start byte may spell.
#[inline]
fn least(c: u8) -> u32
{
    if c < 0xe0 {
        0x80
    } else if c < 0xf0 {
        0x800
    } else {
        0x1_0000
    }
}

/// Appends what the start byte `c` and the bytes after it begin with, and returns how many of those it took.
#[inline]
fn push_long(out: &mut String, c: u8, w: usize, tail: &[u8]) -> usize
{
    if tail.len() < w {
        out.push_str("\u{fffd}");
        return tail.len();
    }
    let [d, rest @ ..] = tail else { return 0 };
    if *d / 64 != 2 {
        out.push_str("\u{fffd}");
        return 0;
    }
    let cp = lead(c) * 64 + (*d - 0x80) as u32;
    if w == 1 {
        out.push(spelled(cp, least(c)));
        return 1;
    }
    let [e, rest @ ..] = rest else { return 0 };
    if *e / 64 != 2 {
        out.push_str("\u{fffd}");
        return 1;
    }
    let cp = cp * 64 + (*e - 0x80) as u32;
    if w == 2 {
        out.push(spelled(cp, least(c)));
        return 2;
    }
    let [f, ..] = rest else { return 0 };
    if *f / 64 != 2 {
        out.push_str("\u{fffd}");
        return 2;
    }
    out.push(spelled(cp * 64 + (*f - 0x80) as u32, least(c)));
    3
}

/// Whether `b` starts with 16 ASCII bytes.
#[inline]
fn ascii_ahead(b: &[u8]) -> bool
{
    let Some((head, more)) = b.split_first_chunk::<8>() else { return false };
    let Some(next) = more.first_chunk::<8>() else { return false };
    (u64::from_le_bytes(*head) | u64::from_le_bytes(*next)) & 0x8080_8080_8080_8080 == 0
}

/// `utf8_lossy` of bytes it borrows.
// Not inlined: its callers' input is almost always UTF-8, and its size slows their loops.
#[inline(never)]
pub fn replace_bad(b: &[u8]) -> String
{
    let mut out = String::with_capacity(b.len().saturating_add(b.len() / 2).saturating_add(4));
    let mut rest = b;
    'units: while let [c, tail @ ..] = rest {
        // Text that is mostly UTF-8 is copied a run at a time; the test is rarely true in mixed bytes.
        if ascii_ahead(rest) {
            if let Some(chunk) = rest.utf8_chunks().next() {
                let text = chunk.valid();
                if text.len() > 0 {
                    out.push_str(text);
                    rest = rest.split_at(text.len()).1;
                    continue;
                }
            }
        }
        let w = wants(*c);
        if let [d, _, _, ..] = tail {
            if starts_nothing(*c, *d) {
                push_unit(&mut out, *c);
                rest = tail;
                continue;
            }
        }
        // Not `||` and `&&`: in mixed bytes, a branch on each test is a coin toss.
        if (w == 0) | ((first(tail) / 64 != 2) & (tail.len() >= w)) {
            push_unit(&mut out, *c);
            rest = tail;
        } else {
            let taken = push_long(&mut out, *c, w, tail);
            rest = tail.split_at(taken).1;
        }
    }
    out
}

/// The character `cp` if it is a scalar value of at least `least`, which rules out overlong forms, else U+FFFD.
#[inline]
fn spelled(cp: u32, least: u32) -> char
{
    if cp < least || (cp >= 0xd800 && cp < 0xe000) || cp >= 0x110000 {
        return '\u{fffd}';
    }
    match char::from_u32(cp) {
        Some(c) => c,
        None => '\u{fffd}',
    }
}

const ERROR: u64 = 0;

const BETWEEN: u64 = 6;

// Row `c` holds at bit `s` the six-bit state after `c` in state `s`: 0 is a fault, 6 is between characters.
const ROWS: [u64; 256] = [
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x180, 0x180, 0x180, 0x180,
    0x1200c012306000, 0x1200c012306000, 0x1200c012306000, 0x1200c012306000,
    0x1200c012306000, 0x1200c012306000, 0x1200c012306000, 0x1200c012306000,
    0x1200c012306000, 0x1200c012306000, 0x1200c012306000, 0x1200c012306000,
    0x1200c012306000, 0x1200c012306000, 0x1200c012306000, 0x1200c012306000,
    0x48c012306000, 0x48c012306000, 0x48c012306000, 0x48c012306000,
    0x48c012306000, 0x48c012306000, 0x48c012306000, 0x48c012306000,
    0x48c012306000, 0x48c012306000, 0x48c012306000, 0x48c012306000,
    0x48c012306000, 0x48c012306000, 0x48c012306000, 0x48c012306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x480312306000, 0x480312306000, 0x480312306000, 0x480312306000,
    0x0, 0x0, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x300, 0x300, 0x300, 0x300,
    0x780, 0x480, 0x480, 0x480,
    0x480, 0x480, 0x480, 0x480,
    0x480, 0x480, 0x480, 0x480,
    0x480, 0x900, 0x480, 0x480,
    0xa80, 0x600, 0x600, 0x600,
    0xc00, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0,
    0x0, 0x0, 0x0, 0x0,
];

/// How many bytes `b` starts with that are UTF-8, as std's `Utf8Error::valid_up_to` counts.
#[inline(never)]
pub fn valid_prefix(b: &[u8]) -> usize
{
    let len = b.len();
    let (mut index, mut state, mut mark) = (0, BETWEEN, 0);
    'blocks: while len - index >= 16 {
        if state == BETWEEN {
            index = skip_ascii(b, index);
            mark = index;
        }
        let Some(block) = b.split_at(index).1.first_chunk::<16>() else { break };
        // A step waits only for the shift: the bits above the state stay until the block ends.
        let mut shifted = state;
        let mut k = 0;
        'block: while k < 16 {
            shifted = ROWS[block[k] as usize] >> (shifted & 63);
            k += 1;
        }
        state = shifted & 63;
        if state == ERROR {
            return rescan(b, mark);
        }
        index += 16;
    }
    let mut shifted = state;
    'tail: while index < len {
        shifted = ROWS[b[index] as usize] >> (shifted & 63);
        index += 1;
    }
    if shifted & 63 == BETWEEN { len } else { rescan(b, mark) }
}

/// Where the run of ASCII from `from` ends, to a multiple of 16 bytes.
#[inline]
fn skip_ascii(b: &[u8], from: usize) -> usize
{
    let mut index = from;
    'pairs: while let Some(c) = b.split_at(index).1.first_chunk::<32>() {
        if !c.is_ascii() {
            break;
        }
        index += 32;
    }
    if let Some(c) = b.split_at(index).1.first_chunk::<16>() {
        if c.is_ascii() {
            index += 16;
        }
    }
    index
}

/// `valid_prefix` of bytes whose first `from` are UTF-8, a byte at a time.
#[inline(never)]
fn rescan(b: &[u8], from: usize) -> usize
{
    let (mut last, mut state, mut index) = (from, BETWEEN, from);
    'bytes: while index < b.len() {
        state = (ROWS[b[index] as usize] >> state) & 63;
        index += 1;
        if state == BETWEEN {
            last = index;
        } else if state == ERROR {
            break;
        }
    }
    last
}

/// The bytes as text, if they are UTF-8.
#[inline]
pub fn as_text(b: &[u8]) -> Option<&str>
{
    if valid_prefix(b) == b.len() {
        Some(unsafe { std::str::from_utf8_unchecked(b) })
    } else {
        None
    }
}

/// The bytes as text if they are UTF-8, else the bytes back.
#[inline]
pub fn into_text(b: Vec<u8>) -> Result<String, Vec<u8>>
{
    if valid_prefix(&b) == b.len() {
        Ok(unsafe { String::from_utf8_unchecked(b) })
    } else {
        Err(b)
    }
}
