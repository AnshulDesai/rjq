//! Raw input decodes bad UTF-8 one fgets chunk at a time, as jq 1.8.1 does.

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static RUNS: AtomicUsize = AtomicUsize::new(0);

fn run(args: &[&str], files: &[(&str, &[u8])]) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("rjq-raw-{}-{}", std::process::id(), RUNS.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rjq"));
    cmd.args(args);
    for (name, data) in files {
        let path = dir.join(name);
        std::fs::write(&path, data).unwrap();
        cmd.arg(path);
    }
    let out = cmd.output().unwrap();
    std::fs::remove_dir_all(&dir).ok();
    out.stdout
}

const LONG: &[u8] = &[b'x'; 4094];

fn long_line() -> Vec<u8> {
    let mut b = LONG.to_vec();
    b.extend_from_slice(b"\xc3\xa9\n\xf0AB\n");
    b
}

#[test]
fn slurp_cut_sequence_swallows_newline() {
    assert_eq!(run(&["-R", "-s", "-c", "."], &[("a", b"A\xe0\nAAA")]), "\"A\u{FFFD}AAA\"\n".as_bytes());
    assert_eq!(run(&["-R", "-s", "length"], &[("a", b"A\xe0\nAAA")]), b"5\n");
}

#[test]
fn files_decode_apart() {
    let files: &[(&str, &[u8])] = &[("c", b"ok\xe2\x82"), ("e", b"\xac\n")];
    assert_eq!(run(&["-R", "-s", "-c", "."], files), "\"ok\u{FFFD}\u{FFFD}\\n\"\n".as_bytes());
    assert_eq!(run(&["-R", "-c", "."], files), "\"ok\u{FFFD}\u{FFFD}\"\n".as_bytes());
}

#[test]
fn long_lines_split_at_4095_bytes() {
    let b = long_line();
    let x = "x".repeat(4094);
    let lines = format!("\"{}\u{FFFD}\u{FFFD}\"\n\"\u{FFFD}\"\n", x);
    assert_eq!(run(&["-R", "-c", "."], &[("b", &b)]), lines.as_bytes());
    let slurp = format!("\"{}\u{FFFD}\u{FFFD}\\n\u{FFFD}AB\\n\"\n", x);
    assert_eq!(run(&["-R", "-s", "-c", "."], &[("b", &b)]), slurp.as_bytes());
    assert_eq!(run(&["-n", "-R", "-c", "[inputs | length]"], &[("b", &b)]), b"[4096,1]\n");
}
