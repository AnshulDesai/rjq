#!/usr/bin/env python3
"""Generate src/regex/tables.rs from the Unicode Character Database.

Usage: tools/gen_unicode.py UCD_DIR > src/regex/tables.rs

UCD_DIR holds the Unicode 16.0.0 files that Oniguruma 6.9.10 (bundled by
jq 1.8.1) was built from: UnicodeData.txt, DerivedCoreProperties.txt,
Scripts.txt, PropList.txt, emoji-data.txt, PropertyAliases.txt,
PropertyValueAliases.txt, Blocks.txt, CaseFolding.txt and
GraphemeBreakProperty.txt, from https://www.unicode.org/Public/16.0.0/ucd/.

The property set, names and derived POSIX classes follow Oniguruma's
make_unicode_property_data.py, so \\p{...} accepts the same names.
"""

import os
import re
import sys

MAX = 0x10FFFF
POSIX = ['NEWLINE', 'Alpha', 'Blank', 'Cntrl', 'Digit', 'Graph', 'Lower', 'Print',
         'PosixPunct', 'Space', 'Upper', 'XDigit', 'Word', 'Alnum', 'ASCII']
ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'

PR_LINE = re.compile(r"([0-9A-Fa-f]+)(?:\.\.([0-9A-Fa-f]+))?\s*;\s*(\w+)")
PR_TOTAL = re.compile(r"#\s*Total\s+(?:code\s+points|elements):")
PA_LINE = re.compile(r"(\w+)\s*;\s*(\w+)")
PVA_LINE = re.compile(r"(sc|gc)\s*;\s*(\w+)\s*;\s*(\w+)(?:\s*;\s*(\w+))?")
BL_LINE = re.compile(r"([0-9A-Fa-f]+)\.\.([0-9A-Fa-f]+)\s*;\s*(.*)")


def norm(rs):
    out = []
    for s, e in sorted(rs):
        if out and out[-1][1] >= s - 1:
            out[-1] = (out[-1][0], max(out[-1][1], e))
        else:
            out.append((s, e))
    return out


def inverse(rs):
    out, prev = [], 0
    for s, e in rs:
        if prev < s:
            out.append((prev, s - 1))
        prev = e + 1
    if prev < MAX:
        out.append((prev, MAX))
    return out


def sub(a, b):
    out = []
    for s, e in a:
        cur = s
        for s2, e2 in b:
            if e2 < cur or s2 > e:
                continue
            if s2 > cur:
                out.append((cur, s2 - 1))
            cur = max(cur, e2 + 1)
            if cur > e:
                break
        if cur <= e:
            out.append((cur, e))
    return norm(out)


def read(ucd, name):
    with open(os.path.join(ucd, name), encoding='utf-8') as f:
        return f.read().split('\n')


def parse_props(ucd, name, dic, props):
    local = {}
    for line in read(ucd, name):
        s = line.strip()
        if not s:
            continue
        m = PR_LINE.match(s)
        if m:
            start = int(m.group(1), 16)
            end = int(m.group(2), 16) if m.group(2) else start
            local.setdefault(m.group(3), []).append((start, end))
    for k, v in local.items():
        dic[k] = norm(v)
        props[k] = True
    return local


def build_props(ucd):
    dic, assigned = {}, []
    first = None
    for line in read(ucd, 'UnicodeData.txt'):
        if not line.strip():
            continue
        a = line.split(';')
        code, desc, gc = int(a[0], 16), a[1], a[2]
        if desc.endswith(', First>'):
            first = code
            continue
        start = first if desc.endswith(', Last>') else code
        first = None
        assigned.append((start, code))
        dic.setdefault(gc, []).append((start, code))
        dic.setdefault(gc[0], []).append((start, code))
    for k in dic:
        dic[k] = norm(dic[k])
    dic['Assigned'] = norm(assigned)
    dic['Any'] = [(0, MAX)]
    dic['ASCII'] = [(0, 0x7F)]
    dic['NEWLINE'] = [(0x0A, 0x0A)]
    dic['Cn'] = inverse(dic['Assigned'])
    dic['C'] = norm(dic['C'] + dic['Cn'])
    dic['LC'] = norm(dic['Ll'] + dic['Lt'] + dic['Lu'])
    props = {k: True for k in dic if k not in POSIX}
    parse_props(ucd, 'DerivedCoreProperties.txt', dic, props)
    scripts = parse_props(ucd, 'Scripts.txt', dic, props)
    allsc = norm([r for v in scripts.values() for r in v])
    dic['Unknown'] = inverse(allsc)
    props['Unknown'] = True
    parse_props(ucd, 'PropList.txt', dic, props)
    parse_props(ucd, 'emoji-data.txt', dic, props)

    aliases = {}
    for line in read(ucd, 'PropertyAliases.txt'):
        m = PA_LINE.match(line.strip())
        if m and m.group(1) != m.group(2):
            aliases[m.group(1)] = m.group(2)
    for line in read(ucd, 'PropertyValueAliases.txt'):
        m = PVA_LINE.match(line.strip())
        if not m:
            continue
        cat, x2, x3, x4 = m.groups()
        if cat == 'sc':
            if x2 != x3:
                aliases[x2] = x3
            if x4 and x4 != x3:
                aliases[x4] = x3
        else:
            if x2 != x3:
                aliases[x3] = x2
            if x4 and x4 != x2:
                aliases[x4] = x2

    blocks = []
    for line in read(ucd, 'Blocks.txt'):
        m = BL_LINE.match(line.strip())
        if not m:
            continue
        name = 'In_' + re.sub(r'[- ]+', '_', m.group(3))
        dic.setdefault(name, []).append((int(m.group(1), 16), int(m.group(2), 16)))
        blocks.append(name)
    noblock = 'In_No_Block'
    dic[noblock] = inverse(norm([r for b in blocks for r in dic[b]]))
    blocks.append(noblock)

    dic['Alpha'] = dic['Alphabetic']
    dic['Upper'] = dic['Uppercase']
    dic['Lower'] = dic['Lowercase']
    dic['PosixPunct'] = norm(dic['P'] + dic['S'])
    dic['Digit'] = dic['Nd']
    dic['XDigit'] = [(0x30, 0x39), (0x41, 0x46), (0x61, 0x66)]
    dic['Alnum'] = norm(dic['Alphabetic'] + dic['Nd'])
    dic['Space'] = dic['White_Space']
    dic['Blank'] = norm([(9, 9)] + dic['Zs'])
    dic['Cntrl'] = dic['Cc']
    dic['Word'] = norm(dic['Alphabetic'] + dic['M'] + dic['Nd'] + dic['Pc'])
    graph = sub([(0, MAX)], dic['White_Space'])
    for k in ('Cc', 'Cs', 'Cn'):
        graph = sub(graph, dic[k])
    dic['Graph'] = graph
    dic['Print'] = norm(graph + dic['Zs'])

    def nname(n):
        return re.sub(r'[ _]', '', n).lower()

    order = POSIX + sorted(props.keys())
    names = {}
    for i, p in enumerate(order):
        names[nname(p)] = i
    for k, v in sorted(aliases.items(), key=lambda kv: nname(kv[0])):
        nk = nname(k)
        if nk in names:
            continue
        idx = names.get(nname(v))
        if idx is not None:
            names[nk] = idx
    for b in blocks:
        order.append(b)
        names[nname(b)] = len(order) - 1
    data = [dic[p] for p in order]
    return names, data


def enc_num(n, out):
    while True:
        g = n & 31
        n >>= 5
        if n == 0:
            out.append(ALPHABET[32 + g])
            return
        out.append(ALPHABET[g])


def enc_ranges(rs):
    out, prev = [], 0
    for s, e in rs:
        enc_num(s - prev, out)
        enc_num(e - s, out)
        prev = e + 1
    return ''.join(out)


def build_folds(ucd):
    folds, turkish = {}, set()
    for line in read(ucd, 'CaseFolding.txt'):
        s = line.split('#')[0].strip()
        if not s:
            continue
        a = [x.strip() for x in s.split(';')]
        code, status = int(a[0], 16), a[1]
        seq = [int(x, 16) for x in a[2].split()]
        if status == 'T':
            turkish.add(code)
        elif status in ('C', 'F'):
            folds[code] = seq
    unfold = {}
    for line in read(ucd, 'CaseFolding.txt'):
        s = line.split('#')[0].strip()
        if not s:
            continue
        a = [x.strip() for x in s.split(';')]
        code, status = int(a[0], 16), a[1]
        if status not in ('C', 'F'):
            continue
        key = tuple(folds[code])
        unfold.setdefault(key, []).append(code)
    locale = set()
    for code in turkish:
        if code in folds:
            locale.add(tuple(folds[code]))
    return folds, unfold, locale


def egcb(ucd):
    types = ['Other', 'CR', 'LF', 'Control', 'Extend', 'Prepend', 'Regional_Indicator',
             'SpacingMark', 'ZWJ', '', '', '', '', 'L', 'LV', 'LVT', 'T', 'V']
    rs = []
    for line in read(ucd, 'GraphemeBreakProperty.txt'):
        m = PR_LINE.match(line.strip())
        if m:
            s = int(m.group(1), 16)
            e = int(m.group(2), 16) if m.group(2) else s
            rs.append((s, e, types.index(m.group(3))))
    rs.sort()
    out = []
    for s, e, t in rs:
        if out and out[-1][2] == t and out[-1][1] + 1 == s:
            out[-1] = (out[-1][0], e, t)
        else:
            out.append((s, e, t))
    return out


def emit_u32(name, vals, out):
    out.append('pub static %s: [u32; %d] = [' % (name, len(vals)))
    line = '   '
    for v in vals:
        item = ' 0x%x,' % v
        if len(line) + len(item) > 99:
            out.append(line)
            line = '   '
        line += item
    out.append(line)
    out.append('];')


def main():
    ucd = sys.argv[1]
    names, data = build_props(ucd)
    uniq, data_idx = [], []
    seen = {}
    for d in data:
        key = tuple(d)
        if key not in seen:
            seen[key] = len(uniq)
            uniq.append(enc_ranges(d))
        data_idx.append(seen[key])
    folds, unfold, locale = build_folds(ucd)
    eg = egcb(ucd)

    out = ['// Generated by tools/gen_unicode.py from the Unicode 16.0.0 UCD. Do not edit.', '']
    out.append('/// Unicode version these tables were generated from.')
    out.append('pub const UNICODE_VERSION: (u32, u32, u32) = (16, 0, 0);')
    out.append('')
    sorted_names = sorted(names.items())
    out.append('/// Normalized property names, sorted, for binary search.')
    out.append('pub static PROP_NAMES: [&str; %d] = [' % len(sorted_names))
    line = '   '
    for n, _ in sorted_names:
        item = ' "%s",' % n
        if len(line) + len(item) > 99:
            out.append(line)
            line = '   '
        line += item
    out.append(line)
    out.append('];')
    out.append('')
    out.append('/// Index into PROP_DATA for each entry of PROP_NAMES.')
    emit_u32('PROP_INDEX', [data_idx[i] for _, i in sorted_names], out)
    out.append('')
    out.append('/// Range lists in base-64 varint form: alternating gap and length, 5 bits a digit.')
    out.append('pub static PROP_DATA: [&str; %d] = [' % len(uniq))
    for s in uniq:
        out.append('    "%s",' % s)
    out.append('];')
    out.append('')

    out.append('/// PROP_DATA indexes of the POSIX ctypes, in Oniguruma ctype order.')
    emit_u32('POSIX_DATA', [data_idx[i] for i in range(len(POSIX))], out)
    out.append('')
    ep = names['extendedpictographic']
    out.append('/// PROP_DATA index of Extended_Pictographic.')
    out.append('pub const EXT_PICT_DATA: usize = %d;' % data_idx[ep])
    out.append('')

    codes = sorted(folds)
    one = [c for c in codes if len(folds[c]) == 1]
    multi = [c for c in codes if len(folds[c]) > 1]
    out.append('/// Codes whose case fold is one code point, sorted.')
    emit_u32('FOLD1_FROM', one, out)
    out.append('/// Case fold of each FOLD1_FROM entry.')
    emit_u32('FOLD1_TO', [folds[c][0] for c in one], out)
    out.append('/// Codes whose full case fold is two or three code points, sorted.')
    emit_u32('FOLDM_FROM', multi, out)
    out.append('/// Folds of FOLDM_FROM, three slots each, zero padded.')
    emit_u32('FOLDM_TO', [x for c in multi for x in (folds[c] + [0, 0])[:3]], out)
    out.append('')

    for n in (1, 2, 3):
        keys = [k for k in unfold if len(k) == n]
        normal = sorted(k for k in keys if k not in locale)
        loc = sorted(k for k in keys if k in locale)
        keys_order = normal + loc
        flat_keys = [x for k in keys_order for x in k]
        starts, vals = [0], []
        for k in keys_order:
            vals.extend(unfold[k])
            starts.append(len(vals))
        out.append('/// Fold targets of length %d in Oniguruma table order (locale entries last).' % n)
        emit_u32('UNFOLD%d_KEYS' % n, flat_keys, out)
        out.append('/// Start of each key\'s unfolds in UNFOLD%d_CODES.' % n)
        emit_u32('UNFOLD%d_STARTS' % n, starts, out)
        out.append('/// Codes that fold to each key, in CaseFolding.txt order.')
        emit_u32('UNFOLD%d_CODES' % n, vals, out)
        out.append('')

    out.append('/// Grapheme_Cluster_Break ranges: start, end, type triples.')
    emit_u32('EGCB', [x for r in eg for x in r], out)
    sys.stdout.write('\n'.join(out) + '\n')


main()
