//! フォントの集まりの試験。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects
)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sumie_testkit::alloc::measure;
use sumie_testkit::font_gen::{
    Be, FontBuilder, NameRecord, Os2, Segment4, Selector, cmap, cmap4, cmap4_bomb, cmap12, cmap14, collection, english,
    name, named_font, os2, sbix, set_seeds, shared_cmap, utf16,
};

use super::*;
use crate::cancel::Never;
use crate::font::GlyphId;
use crate::font::basic::MAX_FILE_STEPS;
use crate::font::cmap::Variant;

fn font() -> FontBuilder {
    FontBuilder::new(1000, &[(500, 0), (600, 1)])
}

fn source(k: u8, data: &Arc<Vec<u8>>) -> FontSource {
    FontSource { key: FontKey([k; 32]), data: data.clone() }
}

fn set(sources: &[FontSource]) -> FontSet {
    FontSet::new(sources, &FontLimits::DEFAULT, &Never).unwrap()
}

/// バイト列は写さずに共有し、集まりを捨てれば返す。持ち続ける量はヒープの増えと同じ。
#[test]
fn shares_the_bytes() {
    let mut file = font().build();
    file.resize(1 << 20, 0);
    let data = Arc::new(file);
    let sources = [source(1, &data), source(2, &data)];
    assert_eq!(Arc::strong_count(&data), 3);
    let (set, heap) = measure(|| set(&sources));
    assert_eq!(Arc::strong_count(&data), 5);
    assert!(!set.is_empty());
    assert_eq!(u64::try_from(heap.current).unwrap(), set.held_bytes());
    assert!(set.held_bytes() < 4096, "{}", set.held_bytes());
    drop(sources);
    drop(set);
    assert_eq!(Arc::strong_count(&data), 1);
}

#[test]
fn empty_set_allocates_nothing() {
    let (set, heap) = measure(|| set(&[]));
    assert!(set.is_empty() && set.faces().is_empty());
    assert_eq!((set.held_bytes(), set.report().skipped().len(), heap.count), (0, 0, 0));
}

/// 渡した順・TTC は中の順に登録し、壊れたものは理由つきで飛ばす。番号は元の番号のまま。
#[test]
fn registers_in_order_and_skips_the_broken() {
    let one = Arc::new(font().build());
    let broken = FontBuilder::new(0, &[(1, 1)]);
    let ttc =
        Arc::new(collection(&[font(), broken.clone(), FontBuilder::new(2048, &[(7, 0)]), font().version(b"typ1")]));
    let junk = Arc::new(b"not a font".to_vec());
    let empty = Arc::new(collection(&[]));
    let bad = Arc::new(broken.build());
    let s = set(&[source(1, &ttc), source(2, &junk), source(3, &one), source(4, &empty), source(5, &bad)]);
    let id = |k: u8, index| FaceId { key: FontKey([k; 32]), index };
    assert_eq!(s.faces(), [id(1, 0), id(1, 2), id(3, 0)]);
    let skipped: Vec<_> = s.report().skipped().map(|x| (x.key.0[0], x.index, x.reason)).collect();
    assert_eq!(
        skipped,
        [
            (1, Some(1), SkipReason::BrokenFace),
            (1, Some(3), SkipReason::BrokenFace),
            (2, None, SkipReason::NotAFont),
            (4, None, SkipReason::EmptyCollection),
            (5, Some(0), SkipReason::BrokenFace),
        ]
    );
    // 番号から、その書体を読める
    let face = |n| s.face(FaceNo(n)).map(|f| (f.record().upem, f.advance(GlyphId(0))));
    assert_eq!([face(0), face(1), face(2)], [Some((1000, Some(500))), Some((2048, Some(7))), Some((1000, Some(500)))]);
    assert_eq!(face(3), None);
    assert_eq!(face(u32::MAX), None);
    // 書体が 1 つも登録できなければ空
    let s = set(&[source(2, &junk), source(5, &bad)]);
    assert!(s.is_empty());
    assert_eq!(s.report().skipped().len(), 2);
}

/// 1 つの TTC の書体の数の頭打ち：超えた分だけ飛ばし、集まりは断らない。
#[test]
fn a_huge_collection_is_cut() {
    let file = font().build();
    let at = 12 + 4 * 300;
    // 同じ書体を 300 回指す（表の位置はファイルの頭からなので、書体を頭に置く形に直す）
    let mut b = Be::new().bytes(b"ttcf").u16(1).u16(0).u32(300);
    for _ in 0..300 {
        b = b.u32(at);
    }
    let mut f = file.clone();
    for row in 0..4 {
        let k = 12 + 16 * row + 8;
        let old = u32::from_be_bytes(f[k..k + 4].try_into().unwrap());
        f[k..k + 4].copy_from_slice(&(old + at).to_be_bytes());
    }
    let s = set(&[source(9, &Arc::new(b.bytes(&f).0)), source(8, &Arc::new(file))]);
    assert_eq!(s.faces().len(), 257);
    let skipped: Vec<_> = s.report().skipped().map(|x| (x.index, x.reason)).collect();
    assert_eq!(skipped, [(Some(256), SkipReason::TooManyFaces)]);
}

/// TTC の書体の並びが途中で切れている：ある分は登録し、そこから後ろをまとめて 1 件載せる。
#[test]
fn a_cut_collection_says_where_it_stops() {
    let run = |claimed: u32, offsets: usize| {
        let head = 12 + 4 * u32::try_from(offsets).unwrap();
        let mut b = Be::new().bytes(b"ttcf").u16(1).u16(0).u32(claimed);
        for _ in 0..offsets {
            b = b.u32(head);
        }
        let s = set(&[source(1, &Arc::new(b.0))]);
        s.report().skipped().map(|x| (x.index, x.reason)).collect::<Vec<_>>()
    };
    let broken = |i| (Some(i), SkipReason::BrokenFace);
    assert_eq!(run(3, 2), [broken(0), broken(1), (Some(2), SkipReason::TruncatedCollection)]);
    assert_eq!(run(1000, 1), [broken(0), (Some(1), SkipReason::TruncatedCollection)]);
    assert_eq!(run(1000, 0), [(Some(0), SkipReason::TruncatedCollection)]);
    assert_eq!(run(0, 0), [(None, SkipReason::EmptyCollection)]);
}

/// 書体の数の上限は、登録する書体だけを数える。
#[test]
fn face_limit() {
    let ttc = Arc::new(collection(&[font(), FontBuilder::new(0, &[(1, 1)]), font()]));
    let sources = [source(1, &ttc), source(2, &ttc)];
    let with = |faces| FontSet::new(&sources, &FontLimits { faces, ..FontLimits::DEFAULT }, &Never);
    assert_eq!(with(4).unwrap().faces().len(), 4);
    let e = with(3).unwrap_err();
    assert!(
        matches!(e, Error::Limit(l) if (l.resource, l.needed, l.allowed, l.stage) == (Resource::Faces, 4, 3, Stage::FontSet)),
        "{e:?}"
    );
}

/// 手間と索引の確保の上限：どこで止まっても、共有を持ち続けず、ヒープに残さない。払うのは要る分ちょうど。
#[test]
fn limits_at_every_step() {
    let data = Arc::new(collection(&[font(), FontBuilder::new(0, &[(1, 1)]), font()]));
    let sources = [source(1, &data), source(2, &data)];
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let held = FontSet::register(&b, &sources, 9).unwrap().held_bytes();
    let (work, peak) = (b.work(), b.peak());
    assert!(peak >= held);
    let mut errors = [0u32; 2];
    for (limits, resource) in (0..work)
        .map(|w| (FontLimits { work: w, ..FontLimits::DEFAULT }, Resource::Work))
        .chain((0..peak).step_by(7).map(|m| (FontLimits { index_bytes: m, ..FontLimits::DEFAULT }, Resource::Memory)))
    {
        let (e, heap) = measure(|| FontSet::new(&sources, &limits, &Never).unwrap_err());
        assert!(matches!(e, Error::Limit(l) if l.resource == resource && l.stage == Stage::FontSet), "{e:?}");
        assert_eq!((Arc::strong_count(&data), heap.current), (3, 0), "{limits:?}");
        errors[usize::from(resource == Resource::Memory)] += 1;
    }
    assert!(errors.iter().all(|&n| n > 100), "{errors:?}");
    assert!(FontSet::new(&sources, &FontLimits { faces: 4, work, index_bytes: peak }, &Never).is_ok());
}

/// 払いは、共有・ファイルごと・書体ごと・表の一覧の行ごと・索引・並びに足す分の和ちょうど。
#[test]
fn pays_per_file_face_and_table() {
    let (good, bad) = (Arc::new(font().build()), Arc::new(b"junk".to_vec()));
    let sources = [source(1, &good), source(2, &bad), source(3, &good)];
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let set = FontSet::register(&b, &sources, 9).unwrap();
    // 同じ共有と、同じ並びを作る手間
    let parts = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    let _shares = FrozenShares::of(&parts, &sources, |s| &s.data).unwrap();
    let (mut faces, mut records, mut skipped) = (MVec::new(&parts), MVec::new(&parts), MVec::new(&parts));
    let mut index = Builder::new(&parts);
    for no in 0..2u32 {
        let mut record = *set.face(FaceNo(no)).unwrap().record();
        faces.push(set.faces()[usize::try_from(no).unwrap()]).unwrap();
        index.next_file();
        assert_eq!(index.add_face(&good, no, &mut record), Ok(true));
        records.push(record).unwrap();
    }
    let _index = index.finish(records.as_mut_slice()).unwrap();
    skipped.push(set.report.skipped.as_slice()[0]).unwrap();
    _ = (faces.freeze(), records.freeze(), skipped.freeze());
    let tables = u64::from(u16::from_be_bytes([good[4], good[5]]));
    let want = 3 * cost::OP_STEP + 2 * (cost::FONT_FACE + tables * cost::OP_STEP);
    assert_eq!(b.work() - parts.work(), want);
}

/// 中止の印は `CANCEL_INTERVAL` ごとに見る（数の多い集まりなら途中で止まり、共有を返す）。
#[test]
fn cancels_midway() {
    let data = Arc::new(font().build());
    let many: Vec<FontSource> = (0..4000).map(|_| source(3, &data)).collect();
    let flag = AtomicBool::new(true);
    let limits = FontLimits { faces: 4000, ..FontLimits::DEFAULT };
    let (e, heap) = measure(|| FontSet::new(&many, &limits, &flag).unwrap_err());
    assert_eq!((e, heap.current, Arc::strong_count(&data)), (Error::Cancelled, 0, 4001));
    assert_eq!(FontSet::new(&many, &limits, &Never).unwrap().faces().len(), 4000);
}

/// 何も借りず、スレッドをまたげる（呼び手がプロセスで 1 つを共有する。ADR-34 (2)）。
#[test]
fn is_static_send_sync() {
    fn check<T: Send + Sync + 'static>() {}
    check::<FontSet>();
    check::<FontSource>();
}

// ---- 索引（単位 F）----

fn budget() -> Budget<'static> {
    Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never)
}

fn sources(files: &[Vec<u8>]) -> Vec<FontSource> {
    files.iter().zip(1u8..).map(|(f, k)| source(k, &Arc::new(f.clone()))).collect()
}

fn named(s: &FontSet, kind: NameKind, name: &str) -> Vec<u32> {
    s.named(&budget(), kind, name.as_bytes()).unwrap().iter().map(|f| f.0).collect()
}

fn has(s: &FontSet, no: u32, c: char) -> bool {
    s.has(&budget(), FaceNo(no), c).unwrap()
}

/// 名前から書体：渡した順・大文字と小文字を分けない・種類ごと。同じ家の書体も引ける。
#[test]
fn finds_faces_by_name() {
    let medium = named_font("Test Sans", "Regular", 500).table(
        b"name",
        name(&[
            english(1, "Test Sans Medium"),
            english(2, "Regular"),
            english(6, "TestSans-Medium"),
            english(16, "TEST Sans"),
            (3, 1, 0x411, 16, utf16("試しのゴシック")),
        ]),
    );
    let s = set(&sources(&[
        named_font("Test Sans", "Bold", 700).build(),
        named_font("Other", "Regular", 400).build(),
        collection(&[medium, named_font("Test Sans", "Italic", 400)]),
        named_font("Test Sans", "Regular", 400).without(b"name").build(),
    ]));
    use NameKind::{Family, Legacy, Postscript};
    assert_eq!(named(&s, Family, "test sans"), [0, 2, 3]);
    assert_eq!(named(&s, Family, "Test SANS"), [0, 2, 3]);
    assert_eq!(named(&s, Family, "試しのゴシック"), [2]);
    assert_eq!(named(&s, Family, "Other"), [1]);
    assert_eq!(named(&s, Legacy, "Test Sans Medium"), [2]);
    assert_eq!(named(&s, Postscript, "testsans-bold"), [0]);
    for (kind, miss) in [
        (Family, ""),
        (Family, "Test San"),
        (Family, "Test Sans "),
        (Family, "Test Sans Medium"),
        (Legacy, "Test Sans"),
        (Postscript, "zzz"),
        (Family, "\0"),
    ] {
        assert_eq!(named(&s, kind, miss), [], "{miss:?}");
    }
    let family = |no| s.family(FaceNo(no)).iter().map(|f| f.0).collect::<Vec<_>>();
    assert_eq!([family(0), family(1), family(2), family(3)], [vec![0, 2, 3], vec![1], vec![0, 2, 3], vec![0, 2, 3]]);
    // 名前のない書体と、ない番号
    assert_eq!((family(4), family(5), s.faces().len()), (vec![], vec![], 5));
    // 引く手間は、呼び手の名前がどれだけ長くても、索引の名前の長さまで
    let b = budget();
    assert_eq!(s.named(&b, Family, &vec![b't'; 1 << 20]).unwrap(), []);
    assert!(b.work() < 200, "{}", b.work());
}

/// 持つ字：範囲・サロゲートの切れ目。
#[test]
fn covers_characters() {
    let font = |c: Vec<u8>| FontBuilder::new(1000, &[(1, 0); 9]).with_empty_outlines().table(b"cmap", c);
    let s = set(&sources(&[
        font(cmap(&[(3, 10, cmap12(12, &[[0x41, 0x43, 1], [0x44, 0x45, 7], [0x47, 0x47, 1]]))])).build(),
        font(cmap(&[(0, 4, cmap12(13, &[[0, u32::MAX, 1]]))])).build(),
        font(vec![]).build(),
    ]));
    let ranges = |no| s.ranges(FaceNo(no)).iter().map(|r| (r.first, r.last)).collect::<Vec<_>>();
    // 0x45 は字形 8、0x44 は 7：隣り合う区切りは 1 つの範囲になる
    assert_eq!(ranges(0), [(0x41, 0x45), (0x47, 0x47)]);
    assert_eq!(ranges(1), [(0, 0xd7ff), (0xe000, 0x10_ffff)]);
    let record = |no| *s.face(FaceNo(no)).unwrap().record();
    assert_eq!(ranges(2), []);
    assert_eq!([0, 1, 2].map(|n| record(n).cmap.last_resort), [false, true, false]);
    assert_eq!(['@', 'A', 'E', 'F', 'G', 'H'].map(|c| has(&s, 0, c)), [false, true, true, false, true, false]);
    assert_eq!(['\0', '\u{d7ff}', '\u{e000}', char::MAX].map(|c| has(&s, 1, c)), [true; 4]);
    assert_eq!([has(&s, 2, 'A'), has(&s, 3, 'A')], [false; 2]);
}

/// 輪郭のない書体と、絵（`sbix`）のある字は「持たない」。`cmap` を引けば字形はある。
#[test]
fn pictures_and_missing_outlines() {
    let table = || {
        cmap(&[(3, 1, cmap4(&[Segment4::new(0x41, 0x44, 0u16.wrapping_sub(0x40)), Segment4::new(0xffff, 0xffff, 1)]))])
    };
    let font = || FontBuilder::new(1000, &[(1, 0); 5]).with_empty_outlines().table(b"cmap", table());
    let cff = FontBuilder::new(1000, &[(1, 0); 5]).version(b"OTTO").table(b"cmap", table()).table(b"CFF ", vec![1]);
    let every = cmap(&[(0, 4, cmap12(13, &[[0x41, 0x50, 2]]))]);
    let s = set(&sources(&[
        font().table(b"sbix", sbix(5, &[vec![2], vec![], vec![2, 4]])).build(),
        font().table(b"sbix", sbix(5, &[])).build(),
        font().without(b"glyf").build(),
        font().without(b"loca").build(),
        cff.build(),
        font().table(b"cmap", every.clone()).table(b"sbix", sbix(5, &[vec![2]])).build(),
        font().table(b"cmap", every).table(b"sbix", sbix(5, &[vec![1]])).build(),
    ]));
    let held = |no| ['A', 'B', 'C', 'D', 'E'].map(|c| has(&s, no, c));
    assert_eq!(held(0), [true, false, true, false, false]);
    assert_eq!([held(1), held(4)], [[true, true, true, true, false]; 2]);
    assert_eq!([held(2), held(3), held(5)], [[false; 5]; 3]);
    assert_eq!(held(6), [true; 5]);
    for no in [0, 2, 5] {
        assert!(s.face(FaceNo(no)).unwrap().glyph(&budget(), 'B').unwrap().is_some());
    }
}

/// 同じ `cmap` を指す TTC の書体は、範囲を共有する。字形の数・輪郭・`sbix` が違えば分ける。
#[test]
fn collections_share_coverage() {
    let seeds = set_seeds();
    let shared = &seeds.iter().find(|s| s.0 == "collection-shared").unwrap().1;
    let s = set(&sources(core::slice::from_ref(shared)));
    let r = |no| *s.face(FaceNo(no)).unwrap().record();
    assert_eq!((r(0).ranges_at, r(0).ranges, r(0).cmap), (r(1).ranges_at, r(1).ranges, r(1).cmap));
    assert_eq!((r(0).metrics.weight, r(1).metrics.weight), (400, 700));
    // 2 つ目の書体の字形の数だけを 3 に減らすと、U+0043（字形 3）を持たない
    let mut other = shared.clone();
    let at = |c: &[u8], k: usize| usize::try_from(u32::from_be_bytes(c[k..k + 4].try_into().unwrap())).unwrap();
    let dir = at(&other, 16);
    let maxp = (0..20).map(|k| dir + 12 + 16 * k).find(|&k| &other[k..k + 4] == b"maxp").unwrap();
    let maxp = at(&other, maxp + 8);
    other[maxp + 4..maxp + 6].copy_from_slice(&[0, 3]);
    let s = set(&sources(&[other]));
    assert_eq!([0, 1].map(|no| has(&s, no, 'C')), [true, false]);
    // 2 つ目の書体だけに絵の表がある・輪郭がない
    let plain = named_font("A", "Regular", 400);
    let has_b = |second: FontBuilder| {
        let s = set(&sources(&[shared_cmap(&plain, &second)]));
        assert_eq!([0, 1].map(|no| s.face(FaceNo(no)).unwrap().record().cmap).map(|c| c == r(0).cmap), [true; 2]);
        [0, 1].map(|no| ['A', 'B', 'C'].map(|c| has(&s, no, c)))
    };
    assert_eq!(has_b(plain.clone()), [[true; 3]; 2]);
    assert_eq!(has_b(plain.clone().table(b"sbix", sbix(4, &[vec![2]]))), [[true; 3], [true, false, true]]);
    assert_eq!(has_b(plain.clone().without(b"glyf")), [[true; 3], [false; 3]]);
    // 別のファイルとは共有しない（位置が同じでも、中身は別）
    let s = set(&sources(&[shared.clone(), shared.clone()]));
    let at = |no| s.face(FaceNo(no)).unwrap().record().ranges_at;
    assert_eq!((at(0) == at(1), at(1) == at(2), at(2) == at(3)), (true, false, true));
}

/// 頭打ちを超えた書体だけを飛ばす。足しかけた名前と範囲は残さない。ほかの書体の番号と中身は、その書体がないときと同じ。
#[test]
fn skips_only_the_complex_face() {
    let good = named_font("Good", "Regular", 400);
    // 名前は読めるが、範囲の数が頭打ちを超える
    let groups: Vec<_> = (0..u32::try_from(index::MAX_FACE_RANGES).unwrap() + 1).map(|k| [k * 2, k * 2, 1]).collect();
    let run = |n: usize| {
        let bad = named_font("Bad", "Regular", 400).table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups[..n]))]));
        // サロゲートの所の 1,024 個は、範囲にならない
        set(&sources(&[collection(&[good.clone(), bad, named_font("Good", "Bold", 700)])]))
    };
    let s = run(groups.len());
    assert_eq!(s.faces().len(), 3);
    assert_eq!(named(&s, NameKind::Family, "bad"), [1]);

    let many: Vec<_> = (0..70_000u32).map(|k| [k * 3, k * 3, 1]).collect();
    let bad = named_font("Bad", "Regular", 400).table(b"cmap", cmap(&[(3, 10, cmap12(12, &many))]));
    let s = set(&sources(&[collection(&[good.clone(), bad, named_font("Good", "Bold", 700)])]));
    let skipped: Vec<_> = s.report().skipped().map(|x| (x.index, x.reason)).collect();
    assert_eq!(skipped, [(Some(1), SkipReason::TooComplex)]);
    assert_eq!(s.faces().iter().map(|f| f.index).collect::<Vec<_>>(), [0, 2]);
    assert_eq!((named(&s, NameKind::Family, "bad"), named(&s, NameKind::Family, "good")), (vec![], vec![0, 1]));
    let without = set(&sources(&[collection(&[good, named_font("Good", "Bold", 700)])]));
    assert!(s.names().eq(without.names()));
    for no in [0, 1] {
        assert_eq!(s.ranges(FaceNo(no)), without.ranges(FaceNo(no)));
    }
}

/// ファイルごとの頭打ち：1 つの TTC の書体の合計が超えたら、そこから先の書体を飛ばす。次のファイルには持ち越さない。
#[test]
fn file_caps() {
    let reasons = |s: &FontSet| s.report().skipped().map(|x| x.reason).collect::<Vec<_>>();
    // 範囲：書体ごとに 40,000 個（合計の頭打ち 524,288 は 13 書体分）
    let groups: Vec<_> = (0..40_000u32).map(|k| [0x1_0000 + k * 2, 0x1_0000 + k * 2, 1]).collect();
    let heavy = named_font("Heavy", "Regular", 400).table(b"cmap", cmap(&[(3, 10, cmap12(12, &groups))]));
    let light = named_font("Light", "Regular", 400);
    let mut faces = vec![heavy; 16];
    faces.push(light.clone());
    let file = collection(&faces);
    let s = set(&sources(&[file.clone(), light.build(), file]));
    assert_eq!(reasons(&s), [SkipReason::TooComplex; 6]);
    assert_eq!(s.faces().len(), 14 + 1 + 14);
    // 名前の数：書体ごとに 200 個（合計の頭打ち 4,096 は 20 書体分）
    let names: Vec<NameRecord> = (0..200).map(|k| english(1, &format!("N{k}"))).collect();
    let s = set(&sources(&[collection(&vec![light.table(b"name", name(&names)); 25])]));
    assert_eq!((s.faces().len(), reasons(&s)), (20, vec![SkipReason::TooComplex; 5]));
    // ID 16 と同じで外した ID 1 は、数に入れない（外す前の数なら 16 書体まで）
    let same = |id| (0..128).map(move |k| english(id, &format!("N{k}")));
    let names: Vec<NameRecord> = same(16).chain(same(1)).collect();
    let twice = named_font("Twice", "Regular", 400).table(b"name", name(&names));
    let s = set(&sources(&[collection(&vec![twice; 33])]));
    assert_eq!((s.faces().len(), reasons(&s)), (32, vec![SkipReason::TooComplex]));
    // 名前の長さ：書体ごとに 40 × 500 バイト（合計の頭打ち 131,072 は 6 書体分）
    let names: Vec<NameRecord> = (0..40).map(|k| (1, 0, 0, 1, [&[b'a' + k; 1][..], &[b'x'; 499]].concat())).collect();
    let long = named_font("Long", "Regular", 400).table(b"name", name(&names));
    let s = set(&sources(&[collection(&vec![long; 9])]));
    assert_eq!((s.faces().len(), reasons(&s)), (6, vec![SkipReason::TooComplex; 3]));
}

/// 重なった区切りの爆弾を並べた TTC：歩数のファイルごとの頭打ちに当たった所から後ろの書体だけを飛ばす。歩数は次のファイルに持ち越さず、
/// 手間はファイルごとの頭打ちに収まる。
#[test]
fn a_bomb_does_not_refuse_the_set() {
    // 1 書体の歩数は、65,536 字 ＋ 区切り 2 × 100 と、記録の数
    let bomb = named_font("Bomb", "Regular", 400).table(b"cmap", cmap4_bomb(100));
    let fit = usize::try_from(MAX_FILE_STEPS / (65_536 + 200)).unwrap();
    let file = collection(&vec![bomb; fit + 9]);
    let b = budget();
    let good = named_font("Good", "Regular", 400).build();
    let s = FontSet::register(&b, &sources(&[file.clone(), good, file]), 4096).unwrap();
    assert_eq!(named(&s, NameKind::Family, "good"), [u32::try_from(fit).unwrap()]);
    assert_eq!((named(&s, NameKind::Family, "bomb").len(), s.report().skipped().len()), (2 * fit, 18));
    let first = u32::try_from(fit).unwrap();
    assert!(s.report().skipped().all(|x| x.reason == SkipReason::TooComplex && x.index >= Some(first)));
    let most = 2 * u64::from(MAX_FILE_STEPS) * cost::INDEX_STEP;
    assert!(b.work() > most * 9 / 10 && b.work() < most * 11 / 10, "{}", b.work());
    assert!(b.max_spend() < crate::budget::CANCEL_INTERVAL);
}

/// 太さ・幅などの値は、書体の記録に入る。
#[test]
fn records_hold_the_metrics() {
    let v = Os2 { weight: 250, width: 3, selection: 0, x_height: 480, cap_height: 690, ..Os2::default() };
    let s = set(&sources(&[named_font("A", "Black Italic", 400).table(b"OS/2", os2(&v)).build()]));
    let m = s.face(FaceNo(0)).unwrap().record().metrics;
    assert_eq!((m.weight, m.stretch, m.x_height, m.cap_height), (250, 750, 480, 690));
    assert_eq!((m.bold, m.sloped, m.plain), (true, true, false));
    assert_eq!((m.ascent, m.descent), (800, 200));
}

/// 索引の確保も、数えた量とヒープの増えが同じ。捨てれば残らない。
#[test]
fn index_is_counted() {
    let sources = sources(&set_seeds().into_iter().map(|s| s.1).collect::<Vec<_>>());
    let b = budget();
    let (s, heap) = measure(|| FontSet::register(&b, &sources, 4096).unwrap());
    assert_eq!(u64::try_from(heap.current).unwrap(), s.held_bytes());
    assert_eq!((heap.peak, b.bytes()), (b.peak(), s.held_bytes()));
    let ((), heap) = measure(|| drop(s));
    assert_eq!(u64::try_from(-heap.current).unwrap(), b.bytes());
}

/// `font` 1 つの集まりを作る手間。
fn work_of(font: &FontBuilder) -> u64 {
    let b = budget();
    let s = FontSet::register(&b, &sources(&[font.build()]), 4096).unwrap();
    assert_eq!(s.faces().len(), 1);
    b.work()
}

/// 絵の表の払い：字ごとに 1 歩と、見た組ごとに 1 歩。組が 1 つもなければ、表がないのと同じ（1 字ずつは見ない）。
#[test]
fn pays_for_every_character_with_pictures() {
    let chars = 60_000u32;
    let glyphs = u16::try_from(chars + 1).unwrap();
    let font = |s: Vec<u8>| {
        let f = FontBuilder::new(1000, &vec![(1, 0); usize::from(glyphs)]).with_empty_outlines();
        f.table(b"cmap", cmap(&[(3, 10, cmap12(12, &[[0x1_0000, 0x1_0000 + chars - 1, 1]]))])).table(b"sbix", s)
    };
    let without = work_of(&font(sbix(glyphs, &[])));
    for k in 1..4u64 {
        let strikes = vec![vec![]; usize::try_from(k).unwrap()];
        let more = work_of(&font(sbix(glyphs, &strikes))) - without;
        assert_eq!(more, u64::from(chars) * (1 + k) * cost::INDEX_STEP, "組 {k} 個");
    }
    // 途中で切れた表（組の数を読めない）も、組のない表と同じ
    assert_eq!(work_of(&font(vec![0, 1, 0, 1])), without);
    assert!(without < 4096, "{without}");
    // 全部の字を持つと言う形 13 は、字形 1 つを見るだけ
    let same = |s| work_of(&font(s).table(b"cmap", cmap(&[(0, 4, cmap12(13, &[[0, 0x10_ffff, 4]]))])));
    assert_eq!(same(sbix(glyphs, &[vec![], vec![]])) - same(sbix(glyphs, &[])), 2 * cost::INDEX_STEP);
}

/// 名前の払い：記録ごとに 2 歩（同じ言語の続きを見る分と、読む分）、読む文字 2 バイトごとに 1 歩、比べる名前ごとに 1 歩と 64 バイトごとに 1 歩。
#[test]
fn pays_for_every_name() {
    let font = |r: &[NameRecord]| named_font("A", "Regular", 400).table(b"name", name(r));
    let base = work_of(&font(&[]));
    // 使わない名前は、記録だけ
    let unused: Vec<_> = (0..500).map(|_| english(4, "まったく使わない名前")).collect();
    assert_eq!(work_of(&font(&unused)) - base, 500 * 2 * cost::INDEX_STEP);
    // 様式の名前は、記録と、最初の 1 つの文字（ほかに、置き場に書く分）
    let long = vec![b'q'; 1000];
    let styles: Vec<_> = (0..60).map(|_| (1, 0, 0, 2, long.clone())).collect();
    let paid = work_of(&font(&styles)) - base;
    let steps = (60 + 500) * cost::INDEX_STEP;
    assert!(paid >= steps && paid < steps * 3, "{paid} {steps}");
    // 同じ長さの違う名前 60 個は、組ごとに比べる（60 × 59 ÷ 2 組）
    let names: Vec<_> = (0..60).map(|k| (1, 0, 0, 1, [&long[..], &[k]].concat())).collect();
    let paid = work_of(&font(&names)) - base;
    let steps = (60 * (1 + 500) + 60 * 59 / 2 * (1 + 1001 / 64)) * cost::INDEX_STEP;
    assert!(paid >= steps, "{paid} {steps}");
}

/// 引く口は、索引の大きさの対数に比例した手間を払う。
#[test]
fn pays_for_lookups() {
    let groups: Vec<_> = (0..5000u32).map(|k| [k * 4, k * 4, 1]).collect();
    let v = cmap14(&[Selector { selector: 0xfe00, defaults: vec![], glyphs: vec![(0x41, 1)] }]);
    let font = named_font("A", "Regular", 400);
    let s = set(&sources(&[font.table(b"cmap", cmap(&[(0, 5, v), (3, 10, cmap12(12, &groups))])).build()]));
    let paid = |f: &dyn Fn(&Budget<'_>)| {
        let b = budget();
        f(&b);
        b.work()
    };
    let face = s.face(FaceNo(0)).unwrap();
    assert!(paid(&|b| assert!(face.glyph(b, '\u{4000}').unwrap().is_some())) >= cost::search(5000));
    assert!(paid(&|b| assert!(s.has(b, FaceNo(0), '\u{4000}').unwrap())) >= cost::search(4488));
    assert!(paid(&|b| assert_ne!(face.variant(b, 'A', '\u{fe00}').unwrap(), Variant::None)) >= 2 * cost::search(1));
    let name = paid(&|b| assert_eq!(s.named(b, NameKind::Postscript, b"A-Regular").unwrap(), [FaceNo(0)]));
    assert!(name >= 2 * 9, "{name}");
}

/// 飛ばした書体の名前の文字は、ファイルの合計に残らない。
#[test]
fn skipped_names_do_not_use_up_the_file() {
    // Mac Roman の 0xDB（€）は UTF-8 で 3 バイト：1 書体で 30 × 1,000 × 3 バイトを読んだあと、長すぎる名前で飛ばす
    let names: Vec<NameRecord> = (0..30).map(|k| (1, 0, 0, 1, [&[0xdb; 1000][..], &[k]].concat())).collect();
    let bad = [&names[..], &[(1, 0, 0, 1, vec![b'x'; 1100])]].concat();
    let bad = named_font("Bad", "Regular", 400).table(b"name", name(&bad));
    let s = set(&sources(&[collection(&[bad.clone(), bad.clone(), bad, named_font("Good", "Regular", 400)])]));
    assert_eq!((s.report().skipped().len(), named(&s, NameKind::Family, "good")), (3, vec![0]));
}
