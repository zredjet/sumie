//! `cmap` の試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use sumie_testkit::font_gen::{Segment4, Selector, cmap, cmap0, cmap4, cmap4_bomb, cmap6, cmap12, cmap14};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::basic::MAX_FACE_STEPS;

fn budget() -> Budget<'static> {
    Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never)
}

/// 使う副表と、持つ字の全部（字, 字形）。引きと、範囲の並びの両方で作って同じことを確かめる。
fn read_all(d: &[u8], glyphs: u16) -> (Cmap, Vec<(u32, u16)>) {
    let b = budget();
    let mut quota = Quota::new(&b);
    let m = Cmap::read(d, &mut quota).unwrap();
    let mut runs = Vec::new();
    m.runs(d, glyphs, &mut quota, &mut |_, r| {
        for c in r.first..=r.last {
            let g = if r.same { r.glyph } else { r.glyph + u16::try_from(c - r.first).unwrap() };
            runs.push((c, g));
        }
        Ok(())
    })
    .unwrap();
    assert!(runs.windows(2).all(|w| w[0].0 < w[1].0), "小さい順で、重ならない");
    // 引く字：頭の方の全部と、続きの切れ目のまわりと、全体からとびとび
    let near = runs.iter().zip(runs.iter().skip(1)).filter(|(a, b)| b.0 != a.0 + 1).flat_map(|(a, b)| [a.0, b.0]);
    let ends = runs.first().into_iter().chain(runs.last()).map(|r| r.0);
    let mut probe: Vec<u32> = near.chain(ends).flat_map(|c| c.saturating_sub(2)..=c + 2).collect();
    probe.extend((0..0x300).chain((0..=LAST_CHAR).step_by(499)));
    probe.sort_unstable();
    probe.dedup();
    let held: std::collections::BTreeMap<u32, u16> = runs.iter().copied().collect();
    for c in probe.into_iter().filter_map(char::from_u32) {
        let g = m.glyph_of(&b, d, glyphs, c).unwrap().map(|g| g.0);
        assert_eq!(g, held.get(&c.into()).copied(), "引きと範囲の並びが違う（{c:?}）");
    }
    runs.retain(|r| char::from_u32(r.0).is_some());
    (m, runs)
}

fn all(d: &[u8], glyphs: u16) -> Vec<(u32, u16)> {
    read_all(d, glyphs).1
}

/// Unicode の副表 1 つの `cmap` の、持つ字の全部。
fn one(data: Vec<u8>, glyphs: u16) -> Vec<(u32, u16)> {
    all(&cmap(&[(3, 10, data)]), glyphs)
}

/// Mac Roman の 0x80〜0xFF（Python の `mac_roman` の符号化が出したもの。自分の表の写しでない）。
const MAC_ROMAN_BY_PYTHON: &str = "\
    ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™\u{b4}\u{a8}≠ÆØ∞±≤\
    ≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{a0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍ\
    ÎÏÌÓÔ\u{f8ff}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ\
";

#[test]
fn mac_roman_round_trips() {
    let want: Vec<u32> = (0..128).chain(MAC_ROMAN_BY_PYTHON.chars().map(u32::from)).collect();
    assert_eq!((0..=255u8).map(mac_char).collect::<Vec<_>>(), want);
    let mut order: Vec<u8> = (128..=255).collect();
    order.sort_by_key(|&b| mac_char(b));
    assert_eq!(order, MAC_ORDER);
    for b in 0..=255u8 {
        assert_eq!(mac_byte(mac_char(b)), Some(b));
    }
    assert_eq!([mac_char(0x80), mac_char(0xd2), mac_char(0xdb), mac_char(0x7f)], [0xc4, 0x201c, 0x20ac, 0x7f]);
    assert_eq!([mac_byte(0x80), mac_byte(0x2028), mac_byte(0x1_0041)], [None; 3]);
}

/// 形 0：字形 0 と、字形の数の外は「ない」。
#[test]
fn form_0() {
    let mut g = [0u8; 256];
    (g[0x41], g[0x42], g[0xe9], g[0xff]) = (1, 9, 10, 3);
    assert_eq!(one(cmap0(&g), 10), [(0x41, 1), (0x42, 9), (0xff, 3)]);
    // 途中で切れていれば、ある分だけ
    let mut cut = cmap(&[(3, 1, cmap0(&g))]);
    cut.truncate(12 + 6 + 0x42);
    assert_eq!(all(&cut, 10), [(0x41, 1)]);
}

/// 形 4：差だけの区切り（折り返しを含む）と、字形の並びを持つ区切り。
#[test]
fn form_4() {
    let t = cmap4(&[
        Segment4::new(0x41, 0x43, 0u16.wrapping_sub(0x40)),
        Segment4::with_glyphs(0x50, 0x53, 2, &[1, 0, 0xfffe, 5]),
        // U+0100 が字形 65,534 で、U+0102 から 0・1・2 に折り返す
        Segment4::new(0x100, 0x104, 0xfffe - 0x100),
        Segment4::new(0xffff, 0xffff, 1),
    ]);
    // 並びの 0 は差を足さずに「ない」。0xfffe ＋ 2 は 0 に折り返して「ない」
    let want = [(0x41, 1), (0x42, 2), (0x43, 3), (0x50, 3), (0x53, 7), (0x103, 1), (0x104, 2)];
    assert_eq!(one(t.clone(), 8), want);
    // 字形の数の外は「ない」（数を増やせば出る）
    let more = one(t, u16::MAX);
    assert_eq!(more[..5], want[..5]);
    assert_eq!(more[5..], [(0x100, 0xfffe), (0x103, 1), (0x104, 2)]);
}

/// 形 4 の、並びの位置が表の外を指す区切りと、途中で切れた並び：手元にある分だけ。位置は表の終わりまで読む（`length` の嘘は
/// 見ない。macOS の書体にもある）。
#[test]
fn form_4_out_of_the_table() {
    let t =
        cmap4(&[Segment4::with_glyphs(0x41, 0x44, 0, &[1, 2, 3, 4]), Segment4::with_glyphs(0xffff, 0xffff, 0, &[5])]);
    let mut d = cmap(&[(3, 1, t)]);
    let whole = d.len();
    // 長さの欄を短く書いても、変わらない
    d[14..16].copy_from_slice(&20u16.to_be_bytes());
    assert_eq!(all(&d, 9), [(0x41, 1), (0x42, 2), (0x43, 3), (0x44, 4), (0xffff, 5)]);
    d.truncate(whole - 6);
    assert_eq!(all(&d, 9), [(0x41, 1), (0x42, 2)]);
    // 区切りの並びの途中で切れたら、全部の欄がある区切りだけ
    d.truncate(12 + 16 + 2 * 6 + 2);
    assert_eq!(all(&d, 9), []);
}

/// 形 6：U+FFFF で切る。
#[test]
fn form_6() {
    assert_eq!(one(cmap6(0x41, &[3, 0, 1, 9]), 9), [(0x41, 3), (0x43, 1)]);
    assert_eq!(one(cmap6(0xfffe, &[1, 2, 3, 4]), 9), [(0xfffe, 1), (0xffff, 2)]);
    assert_eq!(one(cmap6(0x41, &[]), 9), []);
}

/// 形 12：字形の数の外・字形 0・U+10FFFF の外・32 ビットのあふれは「ない」。
#[test]
fn form_12() {
    let t = cmap12(12, &[[0x20, 0x22, 0], [0x41, 0x50, 6], [0x1_f600, 0x1_f601, 1], [0x10_fffe, 0x11_0005, 3]]);
    assert_eq!(
        one(t, 8),
        [(0x21, 1), (0x22, 2), (0x41, 6), (0x42, 7), (0x1_f600, 1), (0x1_f601, 2), (0x10_fffe, 3), (0x10_ffff, 4)]
    );
    assert_eq!(one(cmap12(12, &[[0, u32::MAX, u32::MAX - 1], [0, u32::MAX, 1]]), 8), []);
    assert_eq!(one(cmap12(12, &[[0x41, 0x42, u32::MAX], [0x43, 0x43, 1]]), 8), [(0x43, 1)]);
}

/// サロゲートは字ではない（範囲の並びには出ても、引けない）。
#[test]
fn surrogates_are_not_characters() {
    let got = one(cmap12(12, &[[0xd7ff, 0xe000, 1]]), 0x900);
    assert_eq!(got, [(0xd7ff, 1), (0xe000, 0x802)]);
}

/// 重なった区切りは前のものが勝つ。終わりの字が減る所から後ろは読まない（同じ終わりなら続ける）。
#[test]
fn overlapping_and_descending_segments() {
    let t = |groups: &[[u32; 3]]| one(cmap12(12, groups), 99);
    assert_eq!(
        t(&[[0x41, 0x43, 1], [0x42, 0x45, 11], [0x40, 0x45, 21], [0x44, 0x46, 31]]),
        [(0x41, 1), (0x42, 2), (0x43, 3), (0x44, 13), (0x45, 14), (0x46, 33)]
    );
    assert_eq!(t(&[[0x41, 0x42, 1], [0x61, 0x62, 3], [0x51, 0x52, 5], [0x71, 0x72, 7]]).len(), 4);
    // 始めが終わりより後ろの区切りは空
    assert_eq!(t(&[[0x50, 0x45, 1], [0x46, 0x47, 3]]), [(0x46, 3), (0x47, 4)]);
}

/// 全部の区切りが全部の字を持つと言う形 4：2,000 × 65,536 ＝ 1.3 億でなく、1 つの字を 1 度だけ引く。区切りの数を最大にした書体は、
/// 数が 2³¹ になる。
#[test]
fn overlapping_segments_are_not_multiplied() {
    for n in [1, 2, 2000, 0x7fff] {
        let d = cmap4_bomb(n);
        let b = budget();
        let mut quota = Quota::new(&b);
        let m = Cmap::read(&d, &mut quota).unwrap();
        let mut chars = 0u32;
        m.runs(&d, 3, &mut quota, &mut |_, r| {
            chars += r.last - r.first + 1;
            Ok(())
        })
        .unwrap();
        let steps = 65_536 + 2 * u64::from(n) + 1;
        // 0x7fff 個では、後ろの並びが表の頭の数え方（16 ビットの位置）に収まるので、どの区切りも同じ並びを読む
        assert_eq!((chars, b.work()), (65_536, steps * cost::INDEX_STEP), "{n}");
        assert!(steps < MAX_FACE_STEPS.into() && b.max_spend() < crate::budget::CANCEL_INTERVAL);
    }
}

/// 歩数の頭打ち：区切りが多すぎる形 12 は、途中でやめる。
#[test]
fn too_many_groups_stop() {
    let groups: Vec<_> = (0..MAX_FACE_STEPS / 2 + 1).map(|k| [k * 2, k * 2, 1]).collect();
    let run = |n: usize| {
        let d = cmap(&[(3, 10, cmap12(12, &groups[..n]))]);
        let b = budget();
        let mut quota = Quota::new(&b);
        let m = Cmap::read(&d, &mut quota)?;
        m.runs(&d, 9, &mut quota, &mut |_, _| Ok(()))
    };
    // 記録 1 つと、区切りごとに 2 歩
    let most = usize::try_from((MAX_FACE_STEPS - 1) / 2).unwrap();
    assert_eq!((run(most), run(most + 1)), (Ok(()), Err(Stop::TooComplex)));
}

/// 副表の選びの順。
#[test]
fn picks_the_widest_unicode_table() {
    let t = |g: u32| cmap12(12, &[[0x41, 0x41, g]]);
    let order = [(3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 2), (0, 1), (0, 0), (3, 0), (1, 0)];
    for skip in 0..order.len() {
        let rest = &order[skip..];
        // どの並びでも同じ（小さい順と大きい順）
        for reversed in [false, true] {
            let mut tables: Vec<_> = rest
                .iter()
                .zip(1u32..)
                .map(|(&(p, e), g)| (p, e, t(g)))
                .chain([(3, 4, t(90)), (2, 1, t(91))])
                .collect();
            if reversed {
                tables.reverse();
            }
            assert_eq!(all(&cmap(&tables), 99), [(0x41, 1)], "{skip} {reversed}");
        }
    }
    // 同じ組が 2 つあれば前のもの
    assert_eq!(all(&cmap(&[(3, 1, t(5)), (3, 1, t(6))]), 99), [(0x41, 5)]);
    // 読めない形は選ばない
    let unreadable = [8u16, 2, 10, 14, 99].map(|f| (3, 10, [&f.to_be_bytes()[..], &[0; 40]].concat()));
    let tables: Vec<_> = unreadable.into_iter().chain([(0, 3, t(7))]).collect();
    assert_eq!(all(&cmap(&tables), 99), [(0x41, 7)]);
    // 選べる副表がない・表が空・切れている
    for d in [cmap(&[(3, 4, t(1))]), cmap(&[]), vec![], vec![0, 0, 0, 9, 0, 3], cmap(&[(3, 1, vec![])])] {
        assert_eq!(all(&d, 99), []);
    }
}

/// 形 13 は、ほかにないときだけ使って印を付ける。
#[test]
fn form_13_is_the_last_resort() {
    let every = cmap12(13, &[[0, 0x10_ffff, 4]]);
    let d = cmap(&[(0, 4, every.clone())]);
    let b = budget();
    let mut quota = Quota::new(&b);
    let m = Cmap::read(&d, &mut quota).unwrap();
    let mut runs = Vec::new();
    m.runs(&d, 5, &mut quota, &mut |_, r| {
        runs.push(r);
        Ok(())
    })
    .unwrap();
    assert!(m.last_resort);
    assert_eq!(runs, [Run { first: 0, last: 0x10_ffff, glyph: 4, same: true }]);
    assert_eq!(m.glyph_of(&b, &d, 5, 'あ').unwrap(), Some(GlyphId(4)));
    // 字形が数の外なら、どの字もない
    assert_eq!(m.glyph_of(&b, &d, 4, 'あ').unwrap(), None);
    // 順が後ろの副表でも、字を読める形があればそちら
    let (m, got) = read_all(&cmap(&[(3, 10, every), (1, 0, cmap6(0x41, &[2]))]), 5);
    assert_eq!((m.last_resort, got), (false, vec![(0x41, 2)]));
}

/// Mac Roman：番号は字のバイト。
#[test]
fn mac_roman_table() {
    let mut g = [0u8; 256];
    (g[0x41], g[0x80], g[0xdb], g[0xca]) = (1, 2, 3, 4);
    let got = all(&cmap(&[(1, 0, cmap0(&g))]), 9);
    assert_eq!(got, [(0x41, 1), (0xa0, 4), (0xc4, 2), (0x20ac, 3)]);
}

/// 1 字ずつ引く道（Mac Roman の 256 字と、記号用の副表の U+0000〜00FF）は、歩のほかに、引く手間も払う。
#[test]
fn single_lookups_pay() {
    let groups: Vec<_> = (0..4000u32).map(|k| [0xf000 + k, 0xf000 + k, 1]).collect();
    let work = |d: &[u8]| {
        let b = budget();
        let mut quota = Quota::new(&b);
        let m = Cmap::read(d, &mut quota).unwrap();
        let before = b.work();
        m.runs(d, 9, &mut quota, &mut |_, _| Ok(())).unwrap();
        b.work() - before
    };
    let mac = work(&cmap(&[(1, 0, cmap0(&[1; 256]))]));
    assert_eq!(mac, 256 * (cost::INDEX_STEP + cost::search(1) + cost::search(0) + cost::SEARCH_STEP));
    // 記号用の副表だけ：256 字を引いたあと、区切りを 1 つずつ
    let symbol = work(&cmap(&[(3, 0, cmap12(12, &groups))]));
    assert_eq!(symbol, 256 * (cost::INDEX_STEP + 2 * cost::search(4000) + cost::SEARCH_STEP) + 4000 * cost::INDEX_STEP);
}

/// 記号用の副表：U+0000〜00FF は、選んだ副表になければ U+F000 を足して引く。
#[test]
fn symbol_table() {
    let symbol = || cmap12(12, &[[0xf020, 0xf022, 5], [0xf0ff, 0xf101, 8]]);
    // 記号用の副表だけ（Mac Roman の副表は見ない）
    let got = all(&cmap(&[(1, 0, cmap6(0x30, &[1])), (3, 0, symbol())]), 99);
    let base = [(0xf020, 5), (0xf021, 6), (0xf022, 7), (0xf0ff, 8), (0xf100, 9), (0xf101, 10)];
    let low = [(0x20, 5), (0x21, 6), (0x22, 7), (0xff, 8)];
    assert_eq!(got, [&low[..], &base[..]].concat());
    // Unicode の副表もあれば、そちらが先
    let got = all(&cmap(&[(3, 0, symbol()), (0, 3, cmap6(0x21, &[1, 0, 0, 2]))]), 99);
    assert_eq!(got, [(0x20, 5), (0x21, 1), (0x22, 7), (0x24, 2), (0xff, 8)]);
}

/// 同じ組の副表が 2 つあれば前のもの（記号用・異体字も）。Mac Roman の組の形 13 は、字のバイトで引く。
#[test]
fn first_of_the_same_kind() {
    let symbol = |g: u32| cmap12(12, &[[0xf041, 0xf041, g]]);
    assert_eq!(
        all(&cmap(&[(3, 1, cmap6(0x30, &[9])), (3, 0, symbol(1)), (3, 0, symbol(2))]), 99),
        [(0x30, 9), (0x41, 1)]
    );
    let v = |g| cmap14(&[Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x41, g)] }]);
    let d = cmap(&[(0, 5, v(3)), (0, 5, v(4)), (3, 1, cmap6(0x41, &[1]))]);
    let b = budget();
    let m = Cmap::read(&d, &mut Quota::new(&b)).unwrap();
    assert_eq!(m.variant_of(&b, &d, 9, 'A', '\u{fe00}').unwrap(), Variant::Glyph(GlyphId(3)));
    let (m, got) = read_all(&cmap(&[(1, 0, cmap12(13, &[[0x80, 0x81, 5]]))]), 9);
    assert_eq!((m.last_resort, got), (true, vec![(0xc4, 5), (0xc5, 5)]));
}

/// 異体字の組。
#[test]
fn variation_sequences() {
    let v = cmap14(&[
        Selector {
            selector: 0xfe00,
            defaults: vec![(0x41, 2), (0x61, 0)],
            glyphs: vec![(0x42, 7), (0x50, 8), (0x51, 9)],
        },
        Selector { selector: 0xfe0f, defaults: vec![], glyphs: vec![(0x41, 3), (0x43, 0)] },
        Selector { selector: 0xe0100, defaults: vec![(0x10_ffff, 255)], glyphs: vec![] },
    ]);
    let d = cmap(&[(0, 5, v), (3, 1, cmap6(0x41, &[1]))]);
    let b = budget();
    let m = Cmap::read(&d, &mut Quota::new(&b)).unwrap();
    let get = |c: u32, s: u32| m.variant_of(&b, &d, 9, char::from_u32(c).unwrap(), char::from_u32(s).unwrap()).unwrap();
    use Variant::{Default, Glyph, None};
    for (c, s, want) in [
        (0x40, 0xfe00, None),
        (0x41, 0xfe00, Default),
        // 両方にあれば、ふつうの字形の方
        (0x42, 0xfe00, Default),
        (0x43, 0xfe00, Default),
        (0x44, 0xfe00, None),
        (0x61, 0xfe00, Default),
        (0x62, 0xfe00, None),
        (0x50, 0xfe00, Glyph(GlyphId(8))),
        // 字形が数の外・0
        (0x51, 0xfe00, None),
        (0x43, 0xfe0f, None),
        (0x41, 0xfe0f, Glyph(GlyphId(3))),
        (0x41, 0xfe01, None),
        (0x41, 0xe0100, None),
        (0x10_ffff, 0xe0100, Default),
        (0x10_ffff, 0xe0101, None),
    ] {
        assert_eq!(get(c, s), want, "{c:x} {s:x}");
    }
    // 形 14 がない・位置が表の外
    let plain = cmap(&[(3, 1, cmap6(0x41, &[1]))]);
    let m = Cmap::read(&plain, &mut Quota::new(&b)).unwrap();
    assert_eq!(m.variant_of(&b, &plain, 9, 'A', '\u{fe00}').unwrap(), None);
    let cut = &d[..40];
    let m = Cmap::read(cut, &mut Quota::new(&b)).unwrap();
    assert_eq!(m.variant_of(&b, cut, 9, 'A', '\u{fe00}').unwrap(), None);
}
