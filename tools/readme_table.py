#!/usr/bin/env python3
"""Rewrites the README benchmark table from tools/bench.py output.

Usage: readme_table.py BENCH_OUT [RECHECK_OUT ...]
BENCH_OUT comes from `bench.py <rattle> --with cargo=... --with jaq=...`. Rows in a RECHECK_OUT
(same format, more runs) replace that row's jq, rjq and cargo numbers.
"""
import re
import sys

COLS = ["jq", "jaq", "cargo", "rjq"]


def parse(path):
    rows, total = {}, None
    for line in open(path):
        if line.startswith("*"):
            continue
        if line.startswith("total"):
            total = {k: float(v) for k, v in re.findall(r"(jq|rjq|cargo|jaq)\s+([\d.]+)s", line)}
            continue
        cells = re.findall(r"(jq|rjq|cargo|jaq|old)\s+([\d.]+)s\s+(\d+)MB(\*?)", line)
        if cells:
            rows[line[:19].strip()] = {k: (float(t), int(m), star) for k, t, m, star in cells}
    return rows, total


def split_row(line):
    # Splits on cell bars, not on `\|` inside a label.
    return re.split(r"(?<!\\)\|", line)


def main():
    rows, total = parse(sys.argv[1])
    order = list(rows)
    for extra in sys.argv[2:]:
        for name, cells in parse(extra)[0].items():
            for k in ("jq", "rjq", "cargo"):
                if k in cells:
                    rows[name][k] = cells[k]
    text = open("README.md").read().split("\n")
    i = next(n for n, x in enumerate(text) if x.startswith("| Workload | jq | jaq | rjq (cargo)")) + 2
    for name in order:
        d = rows[name]
        label = split_row(text[i])[1]
        live = [k for k in COLS if not (name == "stream" and k == "jaq")]
        best_t = min(d[k][0] for k in live)
        best_m = min(d[k][1] for k in live)
        times, mems = [], []
        for k in COLS:
            if k not in live:
                times.append("unsupported")
                mems.append("unsupported")
                continue
            t, m, star = d[k]
            ts = f"{t:.3f} s"
            ts = f"**{ts}**" if t == best_t else ts
            ms = f"**{m}**" if m == best_m else str(m)
            if star:
                ts += r"\*"
                ms += r"\*"
            times.append(ts)
            mems.append(ms)
        if name.startswith("startup"):
            mems = [""] * 4
        text[i] = "|" + label + "| " + " | ".join(times + mems) + " |"
        i += 1
    assert text[i].startswith("| **Total**"), text[i]
    tt = [f"{total[k]:.3f} s" for k in COLS[:3]] + [f"**{total['rjq']:.3f} s**"]
    text[i] = "| **Total** | " + " | ".join(tt) + " | | | | |"
    open("README.md", "w").write("\n".join(text))


main()
