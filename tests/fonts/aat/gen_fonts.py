"""AAT の試験の書体を作る（`cargo run -p sumie-tools -- gen-fonts` が呼ぶ）。

使い方：python -I gen_fonts.py <元の NotoSans-Regular.ttf> <書き出すフォルダ>

元の書体の小さな部分集合に、Apple の TrueType の表（morx・kerx・ankr・kern・trak・feat）を足す。輪郭・送り・文字の対応は
元のまま（hint は除く）。morx・ankr・trak・feat・STAT は fontTools の書き手で書き、fontTools が書けない kerx と Apple の形の kern は、
Apple の TrueType Reference Manual からここで組む。同じ入力なら、いつも同じバイト列になる。
"""

import hashlib
import os
import struct
import sys

import fontTools
from fontTools import subset
from fontTools.otlLib.builder import buildStatTable
from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.tables import otTables as ot
from fontTools.ttLib.tables._t_r_a_k import TrackData, TrackTableEntry
from fontTools.ttLib.tables.DefaultTable import DefaultTable

FONTTOOLS = "4.69.1"
SOURCE = "6b04c8dd65af6b73eb4279472ed1580b29102d6496a377340e80a40cdb3b22c9"

LETTERS = [chr(c) for c in range(ord("a"), ord("z") + 1)]
DIGITS = "zero one two three four five six seven eight nine".split()
MARKS_ABOVE = [0x0300, 0x0301, 0x0302, 0x0308]
MARK_BELOW = 0x0327
UNICODES = [
    *range(0x20, 0x7F), 0xAD, 0xC0, 0xC9, 0xD1, 0xE8, 0xE9, 0xF1, 0xF6, *MARKS_ABOVE, MARK_BELOW,
    0x034F, 0x200C, 0x200D, 0x2013, 0x2060, 0xFB01, 0xFB02,
]
EXTRA = [g + ".sc" for g in LETTERS] + [g + ".osf" for g in DIGITS] + ["zero.slash", "f_f", "f_i", "f_l", "f_f_i", "f_f_l"]

NONE = 0xFFFF
PUSH = 0x8000


# 部分集合と名前


def base(source, keep_layout):
    font = TTFont(source, recalcTimestamp=False)
    options = subset.Options()
    options.hinting = False
    options.glyph_names = False
    options.notdef_outline = True
    options.recalc_timestamp = False
    options.layout_features = ["kern", "mark", "mkmk", "liga", "smcp", "ccmp"] if keep_layout else []
    options.drop_tables += ["TTFA", "GlyphOrder"] + ([] if keep_layout else ["GSUB", "GPOS", "GDEF"])
    s = subset.Subsetter(options)
    s.populate(unicodes=UNICODES, glyphs=EXTRA)
    s.subset(font)
    return font


def rename(font, family, what):
    """OFL：元の名前を使わず、著作権とライセンスの文は残す。"""
    table = font["name"]
    keep = {n: table.getDebugName(n) for n in (0, 13, 14)}
    assert all(keep.values()) and "OFL" in keep[14]
    table.names = []
    ps = family.replace(" ", "") + "-Regular"
    names = {
        **keep,
        1: family,
        2: "Regular",
        3: f"sumie;{ps};1",
        4: family,
        5: "Version 1.000",
        6: ps,
        10: "A test font for the sumie SVG renderer: a subset of Noto Sans Regular 2.000 with added tables ("
        + what + "). Not for general use.",
    }
    for number, text in sorted(names.items()):
        table.setName(text, number, 3, 1, 0x409)
    font["OS/2"].achVendID = "    "
    font["head"].fontRevision = 1.0


def raw(font, tag, data):
    font[tag] = t = DefaultTable(tag)
    t.data = data


# morx（fontTools の書き手）


def machine(action, classes, states):
    """classes：字形の名前 → クラス。states：状態ごとの {クラス: 動き}。ない所は「始まりに戻る」。"""
    t = ot.AATStateTable()
    t.GlyphClasses = dict(classes)
    t.GlyphClassCount = max(classes.values()) + 1
    for row in states:
        s = ot.AATState()
        for c in range(t.GlyphClassCount):
            s.Transitions[c] = row.get(c) or action()
        t.States.append(s)
    return t


def act(kind, state, **fields):
    a = kind()
    a.NewState = state
    for name, value in fields.items():
        assert hasattr(a, name), name
        setattr(a, name, value)
    return a


def lig(delta, store=False):
    a = ot.LigAction()
    a.GlyphIndexDelta, a.Store = delta, store
    return a


def subtable(kind, flags, struct_, order="LayoutOrder"):
    s = ot.MorxSubtable()
    s.StructLength, s.Reserved = 0, 0
    s.TextDirection, s.ProcessingOrder = "Horizontal", order
    s.MorphType, s.SubFeatureFlags, s.SubStruct = kind, flags, struct_
    return s


def contextual(classes, states, lookups):
    m = ot.ContextualMorph()
    m.StateTable = machine(ot.ContextualMorphAction, classes, states)
    m.StateTable.PerGlyphLookups = lookups
    return m


def swap(pairs):
    m = ot.NoncontextualMorph()
    m.Substitution = dict(pairs)
    return m


def chain(default, features, subtables):
    c = ot.MorxChain()
    c.DefaultFlags, c.StructLength = default, 0
    c.MorphFeature = []
    for kind, setting, on, off in features:
        f = ot.MorphFeature()
        f.FeatureType, f.FeatureSetting, f.EnableFlags, f.DisableFlags = kind, setting, on, 0xFFFFFFFF & ~off
        c.MorphFeature.append(f)
    c.MorphSubtable = subtables
    c.MorphFeatureCount, c.MorphSubtableCount = len(c.MorphFeature), len(subtables)
    return c


def morx(font, chains):
    font["morx"] = t = newTable("morx")
    t.table = ot.morx()
    t.table.Version, t.table.Reserved = 2, 0
    t.table.MorphChain, t.table.MorphChainCount = chains, len(chains)


def numbers():
    """数のあとの字：0 のあとに x か文の終わりが来れば、その 0 を斜線つきに（印の置き換え）。数のあとの序数の字を小型の大文字に。"""
    a = ot.ContextualMorphAction
    zero, x, digit, letter = 4, 5, 6, 7
    classes = {"zero": zero, "x": x, **{d: digit for d in DIGITS[1:]}, **{c: letter for c in "stndrh"}}
    marked = act(a, 2, SetMark=True)
    small = act(a, 4, CurrentIndex=1)
    start = {zero: marked, digit: act(a, 3)}
    return contextual(
        classes,
        [
            start,
            start,
            {**start, 0: act(a, 0, MarkIndex=0), x: act(a, 0, MarkIndex=0), letter: small},
            {**start, letter: small},
            {**start, letter: small},
        ],
        [{"zero": "zero.slash"}, {c: c + ".sc" for c in "stndrh"}],
    )


def ligatures(font):
    """ff・fi・fl・ffi・ffl。ff は先に合字にし、その合字に i・l を足す（合字が積み上げに残ることを使う）。"""
    a = ot.LigatureMorphAction
    n = font["maxp"].numGlyphs
    # 部品の値：前半は後ろの字形（f=0・i=1・l=2）、後半は前の字形（f=0・ff=3）
    values = [0] * (2 * n)
    values[font.getGlyphID("i")], values[font.getGlyphID("l")] = 1, 2
    values[n + font.getGlyphID("f_f")] = 3
    join = [lig(0), lig(n)]
    f, last = 4, 5
    m = ot.LigatureMorph()
    m.StateTable = t = machine(
        a,
        {"f": f, "i": last, "l": last},
        [
            {f: act(a, 2, SetComponent=True)},
            {f: act(a, 2, SetComponent=True)},
            {f: act(a, 3, SetComponent=True, Actions=join), last: act(a, 0, SetComponent=True, Actions=join)},
            {f: act(a, 2, SetComponent=True), last: act(a, 0, SetComponent=True, Actions=join)},
        ],
    )
    t.LigComponents = values
    t.Ligatures = ["f_f", "f_i", "f_l", "f_f", "f_f_i", "f_f_l"]
    return m


def arrow():
    """終わりから見て、「>」の前の「-」を長い線に。"""
    a = ot.ContextualMorphAction
    return contextual(
        {"greater": 4, "hyphen": 5},
        [{4: act(a, 2)}, {4: act(a, 2)}, {4: act(a, 2), 5: act(a, 0, CurrentIndex=0)}],
        [{"hyphen": "endash"}],
    )


def usual_chains(font):
    context, common, small, old = 1, 2, 4, 8
    first = chain(
        context | common,
        [
            (36, 0, context, 0), (36, 1, 0, context),
            (1, 2, common, 0), (1, 3, 0, common),
            (37, 1, small, 0), (37, 0, 0, small),
            (21, 0, old, 0), (21, 1, 0, old),
        ],
        [
            subtable(1, context, numbers()),
            subtable(2, common, ligatures(font)),
            subtable(4, small, swap((c, c + ".sc") for c in LETTERS)),
            subtable(4, old, swap((d, d + ".osf") for d in DIGITS)),
        ],
    )
    second = chain(
        1,
        [(36, 0, 1, 0), (36, 1, 0, 1)],
        # 「~」は消える
        [subtable(1, 1, arrow(), "ReversedLayoutOrder"), subtable(4, 1, swap([("asciitilde", "glyph65535")]))],
    )
    return [first, second]


def later_chain():
    """並べ替えと挿入の副表：「k」のあとの「i」を前へ動かし、「=」の前に「-」を入れる。"""
    r, i = ot.RearrangementMorphAction, ot.InsertionMorphAction
    move, insert = ot.RearrangementMorph(), ot.InsertionMorph()
    move.StateTable = machine(
        r,
        {"k": 4, "i": 5},
        [{4: act(r, 2, MarkFirst=True)}, {4: act(r, 2, MarkFirst=True)},
         {4: act(r, 2, MarkFirst=True), 5: act(r, 0, MarkLast=True, Verb=1)}],
    )
    row = {4: act(i, 0, CurrentInsertBefore=True, CurrentInsertionAction=["hyphen"])}
    insert.StateTable = machine(i, {"equal": 4}, [row, row])
    return chain(1, [], [subtable(0, 1, move), subtable(5, 1, insert)])


FEATURES = [
    (1, 0, [(2, "On"), (3, "Off")], "Ligatures"),
    (21, 0x8000, [(0, "Old-style"), (1, "Lining")], "Number Case"),
    (36, 0x8000, [(0, "On"), (1, "Off")], "Contextual Alternates"),
    (37, 0x8000, [(0, "Off"), (1, "Small Capitals")], "Lower Case"),
]


def feat(font):
    font["feat"] = t = newTable("feat")
    t.table = ot.feat()
    names = ot.FeatureNames()
    t.table.Version = 0x00010000
    names.Reserved1, names.Reserved2, names.FeatureName = 0, 0, []
    for kind, flags, settings, title in FEATURES:
        f = ot.FeatureName()
        f.FeatureType, f.FeatureFlags = kind, flags
        f.FeatureNameID = font["name"].addMultilingualName({"en": title}, font, mac=False)
        f.Settings = ot.Settings()
        f.Settings.Setting = []
        for value, name in settings:
            s = ot.Setting()
            s.SettingValue = value
            s.SettingNameID = font["name"].addMultilingualName({"en": name}, font, mac=False)
            f.Settings.Setting.append(s)
        names.FeatureName.append(f)
    names.FeatureNameCount = len(names.FeatureName)
    t.table.FeatureNames = names


# trak・STAT


def trak(font):
    font["trak"] = t = newTable("trak")
    t.version, t.format = 1.0, 0
    t.horizData = TrackData({
        -1.0: TrackTableEntry({10.0: 0, 20.0: -30, 40.0: -60}, nameIndex=font["name"].addMultilingualName({"en": "Tight"}, font, mac=False)),
        0.0: TrackTableEntry({10.0: 40, 20.0: 10, 40.0: -20}, nameIndex=2),
    })
    t.vertData = TrackData()


def stat(font):
    buildStatTable(font, [{"tag": "wght", "name": "Weight", "values": [{"value": 400, "name": "Regular", "flags": 2}]}],
                   elidedFallbackName=2, macNames=False)


# kerx・Apple の形の kern（自前の書き手）


def u16(*v):
    return struct.pack(">%dH" % len(v), *v)


def i16(*v):
    return struct.pack(">%dh" % len(v), *v)


def u32(*v):
    return struct.pack(">%dI" % len(v), *v)


def pad4(b):
    return b + bytes(-len(b) % 4)


def search(unit, count):
    """二分探索の頭（unitSize・nUnits・searchRange・entrySelector・rangeShift）。"""
    k = max(count.bit_length() - 1, 0)
    most = unit << k if count else 0
    return u16(unit, count, most, k, max(unit * count - most, 0))


def lookup6(font, values):
    rows = sorted((font.getGlyphID(g), v) for g, v in values.items())
    return u16(6) + search(4, len(rows)) + b"".join(u16(*r) for r in rows) + u16(NONE, 0)


def pair_rows(font, pairs):
    rows = sorted((font.getGlyphID(a), font.getGlyphID(b), v) for (a, b), v in pairs.items())
    return rows, b"".join(u16(a, b) + i16(v) for a, b, v in rows)


def wide_machine(font, classes, states, extra):
    """kerx の状態機械の頭と表：states は、状態ごとに {クラス: (次の状態, 旗, 番号)}。extra は、頭のうしろの位置の欄の数。"""
    count = max(classes.values()) + 1
    entries = [(0, 0, NONE)]
    rows = b""
    for row in states:
        for c in range(count):
            e = row.get(c, entries[0])
            if e not in entries:
                entries.append(e)
            rows += u16(entries.index(e))
    head = 16 + 4 * extra
    a = pad4(lookup6(font, classes))
    b = pad4(rows)
    c = pad4(b"".join(u16(*e) for e in entries))
    at = [head, head + len(a), head + len(a) + len(b)]
    return u32(count, *at), a + b + c, at[2] + len(c)


def kerx(font, tables):
    body = b""
    for coverage, data in tables:
        data = pad4(data)
        body += u32(12 + len(data), coverage, 0) + data
    raw(font, "kerx", u16(2, 0) + u32(len(tables)) + body)


def kerx0(font, pairs):
    rows, data = pair_rows(font, pairs)
    k = len(rows).bit_length() - 1
    return u32(len(rows), 6 << k, k, 6 * len(rows) - (6 << k)) + data


def kerx1(font, classes, states, values):
    head, body, at = wide_machine(font, classes, states, 1)
    return head + u32(at) + body + i16(*values)


def kerx4(font, classes, states, points):
    head, body, at = wide_machine(font, classes, states, 1)
    return head + u32(1 << 30 | at) + body + b"".join(u16(*p) for p in points)


def kerx6(font, left, right, grid):
    columns = len(grid[0])
    a = pad4(lookup6(font, {g: columns * r for g, r in left.items()}))
    b = pad4(lookup6(font, right))
    at = 12 + 24
    return u32(0) + u16(len(grid), columns) + u32(at, at + len(a), at + len(a) + len(b), 0) + a + b + b"".join(i16(*r) for r in grid)


def kern(font, tables):
    body = b""
    for coverage, data in tables:
        data = pad4(data)
        body += u32(8 + len(data)) + u16(coverage, 0) + data
    raw(font, "kern", u32(0x00010000, len(tables)) + body)


def kern0(font, pairs):
    rows, data = pair_rows(font, pairs)
    k = len(rows).bit_length() - 1
    return u16(len(rows), 6 << k, k, 6 * len(rows) - (6 << k)) + data


def kern1(font, classes, states, lists):
    """狭い状態機械。遷移は（次の状態, 旗, 値の並びの番号か None）。値の並びの終わりの値は奇数。"""
    ids = {font.getGlyphID(g): c for g, c in classes.items()}
    first, last = min(ids), max(ids)
    count = max(classes.values()) + 1
    table = u16(first, last - first + 1) + bytes(ids.get(g, 1) for g in range(first, last + 1))
    table += bytes(len(table) % 2)
    entries = [(0, 0, None)]
    rows = b""
    for row in states:
        for c in range(count):
            e = row.get(c, entries[0])
            if e not in entries:
                entries.append(e)
            rows += bytes([entries.index(e)])
    rows += bytes(len(rows) % 2)
    at_states = 10 + len(table)
    at_entries = at_states + len(rows)
    at_values = at_entries + 4 * len(entries)
    values, starts = [], []
    for one in lists:
        starts.append(at_values + 2 * len(values))
        values += one[:-1] + [one[-1] | 1]
    data = b"".join(u16(at_states + s * count, f | (0 if v is None else starts[v])) for s, f, v in entries)
    return u16(count, 10, at_states, at_entries, at_values) + table + rows + data + i16(*values)


def kern2(font, left, right, grid):
    columns = len(grid[0])

    def side(values):
        ids = {font.getGlyphID(g): v for g, v in values.items()}
        first, last = min(ids), max(ids)
        return u16(first, last - first + 1), [ids.get(g) for g in range(first, last + 1)]

    (a_head, a), (b_head, b) = side(left), side(right)
    at_a = 8 + 8
    at_b = at_a + 4 + 2 * len(a)
    start = at_b + 4 + 2 * len(b)
    # 表の中の、組に入らない字形は、行 0・列 0（値は 0 にしておく）
    rows = [start + 2 * columns * (v or 0) for v in a]
    cells = [2 * (v or 0) for v in b]
    return (u16(2 * columns, at_a, at_b, start) + a_head + u16(*rows) + b_head + u16(*cells)
            + b"".join(i16(*r) for r in grid))


def kern3(font, left, right, values, index):
    n = font["maxp"].numGlyphs
    side = lambda m: bytes(m.get(g, 0) for g in range(n))
    ids = lambda m: {font.getGlyphID(g): c for g, c in m.items()}
    return (u16(n) + bytes([len(values), len(index), len(index[0]), 0]) + i16(*values) + side(ids(left)) + side(ids(right))
            + bytes(k for row in index for k in row))


# 書体ごとの中身


def anchors(font):
    """点 0：基の字は上の真ん中、上の記号は下の真ん中。点 1：上の記号は上の真ん中、基の字は下の真ん中。下の記号は点 0 が上の真ん中。"""
    glyf, cmap = font["glyf"], font.getBestCmap()
    gap = 60
    above = {cmap[c] for c in MARKS_ABOVE}
    below = cmap[MARK_BELOW]
    out = {}
    for name in [*LETTERS, *(c.upper() for c in LETTERS), *sorted(above), below]:
        g = glyf[name]
        x = (g.xMin + g.xMax) // 2
        if name == below:
            out[name] = [(x, g.yMax)]
        elif name in above:
            out[name] = [(x, g.yMin), (x, g.yMax + gap)]
        else:
            out[name] = [(x, g.yMax + gap), (x, min(g.yMin, 0))]
    return out


def ankr(font, points):
    font["ankr"] = t = newTable("ankr")
    t.table = ot.ankr()
    t.table.AnchorPoints = a = ot.AnchorPoints()
    a.Format, a.Flags, a.Anchors = 0, 0, {}
    for name, rows in points.items():
        d = ot.AnchorGlyphData()
        d.AnchorPoint = []
        for x, y in rows:
            p = ot.AnchorPoint()
            p.XCoordinate, p.YCoordinate = x, y
            d.AnchorPoint.append(p)
        d.AnchorPointCount = len(rows)
        a.Anchors[name] = d


def every_kerx(font):
    """形 0・1・4・6。形 2 は、harfrust 0.12.0 と HarfBuzz で値の単位の読みが違うので入れない（手作りの表の試験で確かめる）。"""
    cmap = font.getBestCmap()
    above, below = [cmap[c] for c in MARKS_ABOVE], cmap[MARK_BELOW]
    letters = [*LETTERS, *(c.upper() for c in LETTERS)]
    # 「T」のあとの点を 2 つまで詰める。値を 1 つずつ使うのは、−1 で終わる並びを harfrust が積んだ数だけ読み進めるから
    # （積み上げに残りがなければ、同じ結果になる）
    dots = kerx1(
        font, {"T": 4, "period": 5, "comma": 5},
        [{4: (2, 0, NONE)}, {4: (2, 0, NONE)}, {4: (2, 0, NONE), 5: (3, PUSH, 0)}, {4: (2, 0, NONE), 5: (0, PUSH, 2)}],
        [-90, -1, -30, -1],
    )
    # 記号を基の字に。上の記号が重なれば、前の記号の上に
    base_, up, down = 4, 5, 6
    start = {base_: (2, PUSH, NONE)}
    marks = kerx4(
        font, {**{g: base_ for g in letters}, **{g: up for g in above}, below: down},
        [start, start, {**start, up: (3, PUSH, 0), down: (2, 0, 2)}, {**start, up: (3, PUSH, 1)}],
        [(0, 0), (1, 0), (1, 0)],
    )
    kerx(font, [
        (0, kerx0(font, {("A", "V"): -75, ("V", "A"): -75, ("A", "T"): -60, ("T", "A"): -60, ("r", "comma"): -51})),
        (6, kerx6(font, {"K": 0, "X": 0, "P": 1, "L": 2, "R": 2}, {"o": 0, "e": 0, "comma": 1, "period": 1, "V": 2, "Y": 2},
                  [[-22, 0, 0], [-9, -101, 0], [0, 0, -45]])),
        (1, dots),
        (4, marks),
    ])
    ankr(font, anchors(font))


def every_kern(font):
    # 「^」のあとの数を上げ、ほかの字で戻す（行から離れる動き。−32768 が戻す印）
    raised = kern1(
        font, {"asciicircum": 4, **{d: 5 for d in DIGITS}, **{c: 6 for c in [*LETTERS, "space"]}},
        [{4: (2, 0, None)}, {4: (2, 0, None)}, {5: (3, PUSH, 0)}, {4: (2, PUSH, 1), 6: (0, PUSH, 1)}],
        [[300], [-32768]],
    )
    dots = kern1(
        font, {"T": 4, "period": 5, "comma": 5},
        [{4: (2, PUSH, None)}, {4: (2, PUSH, None)}, {4: (2, PUSH, None), 5: (0, PUSH, 0)}],
        [[-90, 14]],
    )
    kern(font, [
        (0, kern0(font, {("A", "V"): -75, ("V", "A"): -75, ("A", "T"): -60, ("T", "A"): -60, ("r", "comma"): -51})),
        (1, dots),
        (2, kern2(font, {"V": 1, "W": 1, "Y": 1}, {"a": 1, "e": 1, "o": 1}, [[0, 0], [0, -40]])),
        (3, kern3(font, {"K": 1, "X": 1, "P": 2}, {"o": 1, "e": 1, "comma": 2, "period": 2}, [0, -22, -9, -101],
                  [[0, 0, 0], [0, 1, 0], [0, 2, 3]])),
        (1 | 0x4000, raised),
    ])


def aat(font):
    morx(font, usual_chains(font))
    feat(font)
    every_kerx(font)
    trak(font)
    stat(font)


def old_kern(font):
    every_kern(font)
    # STAT がないので、効かない
    trak(font)


def later(font):
    morx(font, [later_chain()])


def mixed(font):
    # GDEF と GPOS は元のまま。GSUB は、morx があると使わない
    morx(font, usual_chains(font))
    feat(font)


def track(font):
    trak(font)
    stat(font)


FONTS = [
    ("Sumie Test AAT", False, aat, "morx, feat, kerx, ankr, trak, STAT"),
    ("Sumie Test AAT Kern", False, old_kern, "Apple kern, trak"),
    ("Sumie Test AAT Later", False, later, "morx with rearrangement and insertion"),
    ("Sumie Test AAT Mixed", True, mixed, "morx, feat; GDEF, GSUB and GPOS are kept"),
    ("Sumie Test AAT Track", True, track, "trak, STAT; GDEF, GSUB and GPOS are kept"),
]


def main():
    source, out = sys.argv[1:]
    if fontTools.version != FONTTOOLS:
        sys.exit(f"fontTools は {FONTTOOLS} だけ（{fontTools.version} だった）")
    with open(source, "rb") as f:
        if hashlib.sha256(f.read()).hexdigest() != SOURCE:
            sys.exit("元の書体の SHA-256 が違う")
    for family, keep_layout, build, what in FONTS:
        font = base(source, keep_layout)
        rename(font, family, what)
        build(font)
        path = os.path.join(out, family.replace(" ", "") + "-Regular.ttf")
        font.save(path, reorderTables=True)
        with open(path, "rb") as f:
            data = f.read()
        back = TTFont(path)
        for tag in back.keys():
            back[tag]
        print(os.path.basename(path), len(data), hashlib.sha256(data).hexdigest(), back["maxp"].numGlyphs, sep="\t")


main()
