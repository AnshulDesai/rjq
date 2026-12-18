use super::{compile, find};

fn spans(pat: &str, flags: &str, s: &str, global: bool) -> Vec<(i64, i64)> {
    let re = compile(pat, flags).unwrap();
    let mut v = Vec::new();
    for m in find(&re, s, global).unwrap() {
        v.push((m.offset, m.length));
    }
    v
}

#[test]
fn basics() {
    assert_eq!(spans("", "", "abc", true), vec![(0, 0), (1, 0), (2, 0), (3, 0)]);
    assert_eq!(spans("a*", "", "aa", true), vec![(0, 2), (2, 0)]);
    assert_eq!(spans("^b", "", "a\nb", true), vec![]);
    assert_eq!(spans("a.b", "p", "a\nb", false), vec![(0, 3)]);
    assert_eq!(spans("(?m)^b", "", "a\nb", false), vec![(2, 1)]);
    assert_eq!(spans("", "gn", "ab", true), vec![]);
    assert_eq!(spans("\\b\\w+", "", "héllo wörld", true), vec![(0, 5), (6, 5)]);
    assert_eq!(spans("(?<=a)b", "", "cbab", true), vec![(3, 1)]);
    assert_eq!(spans("(a)\\1", "", "xaa", false), vec![(1, 2)]);
}

#[test]
fn ignorecase_full_fold() {
    assert_eq!(spans("STRASSE", "i", "Straße", false), vec![(0, 6)]);
}

#[test]
fn no_catastrophic_backtracking() {
    let mut s = "a".repeat(5000);
    s.push('!');
    assert_eq!(spans("(a+)+$", "", &s, false), vec![]);
    assert_eq!(spans("(a|a)*$", "", &s, false), vec![(5001, 0)]);
}
