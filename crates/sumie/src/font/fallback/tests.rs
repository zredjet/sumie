//! 代わりの書体の試験（種つきの組で、別の書き方の答えと照らすのは `tests/mutate_font_select.rs`）。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie_testkit::font_gen::{self, FontBuilder, Os2, cmap, cmap12, cmap14, english, name, named_font, os2, sbix};

use super::super::select::FamilyNames;
use super::super::spec::Slope;
use super::*;
use crate::cancel::Never;
use crate::error::Stage;
use crate::font::set::{FontKey, FontSource};
use crate::limits::FontLimits;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

/// 字 `chars` だけを持つ書体。
fn face(family: &str, style: &str, weight: u16, chars: &str) -> FontBuilder {
    named_font(family, style, weight).table(b"cmap", cmap(&[(3, 10, held(chars))]))
}

fn held(chars: &str) -> Vec<u8> {
    let mut all: Vec<u32> = chars.chars().map(u32::from).collect();
    all.sort_unstable();
    all.dedup();
    cmap12(12, &all.iter().map(|&c| [c, c, 1]).collect::<Vec<_>>())
}

fn set(fonts: &[FontBuilder]) -> FontSet {
    let sources: Vec<_> =
        fonts.iter().map(|f| FontSource { key: FontKey([0; 32]), data: Arc::new(f.build()) }).collect();
    let set = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    assert_eq!(set.faces().len(), fonts.len());
    set
}

/// 並びと指定。
#[derive(Clone, Copy, Default)]
struct Ask<'a> {
    families: &'a [&'a str],
    usual: &'a [&'a str],
    by_language: [&'a [&'a str]; 4],
    language: Option<CjkLang>,
    weight: f64,
}

impl Ask<'_> {
    /// まとまりを順に引く（主な書体と、まとまりごとの書体・足りないもの）。覚えは 1 つ。
    fn all(&self, set: &FontSet, clusters: &[&str]) -> (u32, Vec<(u32, Missing)>, u64) {
        let b = budget();
        let of = |names: &[&str]| FamilyNames::of(&b, names).unwrap();
        let (families, usual, lists) = (of(self.families), of(self.usual), self.by_language.map(of));
        let by_language = lists.each_ref().map(FamilyNames::families);
        let before = b.work();
        let mut s = FontSelector::new(&b, set, Fallbacks { usual: usual.families(), by_language });
        let font = s.font(&self.spec(families.families())).unwrap();
        let picks = clusters.iter().map(|c| {
            let chars: Vec<char> = c.chars().collect();
            let p = s.pick(&font, &chars).unwrap();
            (p.face.0, p.missing)
        });
        let picks = picks.collect();
        (font.main.0, picks, b.work() - before)
    }

    fn one(&self, set: &FontSet, cluster: &str) -> (u32, Missing) {
        self.all(set, &[cluster]).1[0]
    }

    fn spec<'f>(&self, families: Families<'f>) -> FontSpec<'f> {
        FontSpec {
            families,
            weight: if self.weight == 0.0 { 400.0 } else { self.weight },
            stretch: 100.0,
            slope: Slope::Normal,
            size: 16.0,
            optical: true,
            variations: &[],
            language: self.language,
        }
    }
}

use Missing::{Base, Marks, Nothing};

/// 番号の表は、素直な表と同じ番号を付ける（長さの違う鍵・前が同じ鍵・上のビットだけが違う鍵・空の鍵）。
#[test]
fn interner_matches_a_plain_table() {
    fn run<T: Plain + Eq + Into<u32>>(what: &str, keys: &[Vec<T>]) {
        let b = budget();
        let mut x = Interner::new(&b);
        let mut plain: Vec<&Vec<T>> = vec![];
        for key in keys {
            let known = plain.iter().position(|k| *k == key);
            let no = known.unwrap_or(plain.len());
            assert_eq!(x.number(key).unwrap(), (u32::try_from(no).unwrap(), known.is_none()), "{what}");
            if known.is_none() {
                plain.push(key);
            }
        }
        assert!(plain.len() > 30 && plain.len() < keys.len(), "{what}：{}", plain.len());
    }
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x5eed_0f23);
    let mut keys = |most: u64, pool: &[u32]| -> Vec<Vec<u32>> {
        let mut one = |n: u64| usize::try_from(rng.below(n)).unwrap();
        (0..2000).map(|_| (0..one(most + 1)).map(|_| pool[one(pool.len() as u64)]).collect()).collect()
    };
    run("語", &keys(4, &[0, 1, 2, 3, 0x8000_0000, 0xffff_ffff]));
    let small = |k: Vec<Vec<u32>>| k.iter().map(|k| k.iter().map(|&c| c as u8).collect()).collect::<Vec<Vec<u8>>>();
    run("名前", &small(keys(5, &[0, 1, 0x7f, 0xff])));
    // 塊の境をまたぐ長い鍵
    let long = |k: Vec<u32>| (0..COMPARE_CHUNK + 2).map(|i| u8::from(k.contains(&(i as u32)))).collect::<Vec<u8>>();
    run("長い", &keys(3, &[0, 1, 4094, 4095, 4096, 4097]).into_iter().take(300).map(long).collect::<Vec<_>>());
    // 番号が 2 バイトに収まらない数
    let b = budget();
    let mut x = Interner::new(&b);
    for _ in 0..2 {
        for k in 0..70_000u32 {
            assert_eq!(x.number(&[k]).unwrap().0, k);
        }
    }
}

/// 字の種類が増えても、手間は種類の数にほぼ比例する（出た順にも、太さの数にも依らない）。
#[test]
fn many_kinds_of_clusters_are_not_quadratic() {
    let s = set(&[face("Main", "Regular", 400, "x")]);
    let work = |n: u32| {
        let b = budget();
        let empty = FamilyNames::new(&b);
        let mut x =
            FontSelector::new(&b, &s, Fallbacks { usual: empty.families(), by_language: [empty.families(); 4] });
        let fonts: Vec<_> = [400.0, 700.0, 500.0]
            .map(|weight| x.font(&Ask { weight, ..Ask::default() }.spec(empty.families())).unwrap())
            .into();
        let before = b.work();
        for font in &fonts {
            for k in 0..n {
                // 7,919 は素数なので、同じ字は 2 度出ない
                let c = char::from_u32(0x4e00 + k * 7919 % 20000).unwrap();
                assert_eq!(x.pick(font, &[c]).unwrap(), Pick { face: FaceNo(0), substitute: false, missing: Base });
            }
        }
        b.work() - before
    };
    let (few, many) = (work(2000), work(16000));
    assert!(many < few * 10, "{few} → {many}");
}

/// 字ごとの分解の鎖が、全部の字で枠に収まり、最後まで分けてある。
#[test]
fn needs_hold_the_whole_chain() {
    for c in '\0'..=char::MAX {
        let need = Need::of(c);
        let mut now = Some(c);
        for (k, &head) in need.heads.iter().enumerate() {
            assert_eq!(head, now.map_or(NONE, u32::from), "{c:?} の {k} 段");
            let step = now.and_then(decompose_step);
            assert_eq!(need.tails[k], step.and_then(|s| s.1).map_or(NONE, u32::from), "{c:?} の {k} 段");
            now = step.map(|s| s.0);
        }
        assert_eq!(now, None, "{c:?} の鎖が長い");
    }
}

/// 名前の並びは、名前の切れ目まで見分ける（つなぐと同じになる並び）。
#[test]
fn name_lists_are_told_apart() {
    let s =
        set(&[face("Main", "Regular", 400, "x"), face("Alpha", "Regular", 400, "A"), face("Al", "Regular", 400, "A")]);
    let b = budget();
    let none = FamilyNames::new(&b);
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
    let lists: [(&[&str], u32); 6] =
        [(&["Alpha"], 1), (&["Al", "pha"], 2), (&["Alp", "ha"], 0), (&["Alpha", ""], 1), (&["", "Alpha"], 1), (&[], 0)];
    for (names, want) in lists.into_iter().chain(lists) {
        let names = FamilyNames::of(&b, names).unwrap();
        assert_eq!(x.font(&Ask::default().spec(names.families())).unwrap().main, FaceNo(want));
    }
}

/// 探す順：`font-family` → 言語の並び → いつもの並び → 集まりの順。
#[test]
fn substitutes_are_searched_in_order() {
    // 0 番の A は主な書体。漢字は 1〜4 番のどれも持つ
    let s = set(&[
        face("Main", "Regular", 400, "A"),
        face("Far", "Regular", 400, "漢"),
        face("Usual", "Regular", 400, "漢"),
        face("Tongue", "Regular", 400, "漢"),
        face("Second", "Regular", 400, "漢"),
    ]);
    let mut ask = Ask {
        families: &["Main", "Second"],
        usual: &["Nowhere", "Usual"],
        by_language: [&["Tongue"], &[], &[], &[]],
        language: Some(CjkLang::Japanese),
        ..Ask::default()
    };
    assert_eq!(ask.one(&s, "漢"), (4, Nothing));
    ask.families = &["Main"];
    assert_eq!(ask.one(&s, "漢"), (3, Nothing));
    // 並びの違う言語と、言語のない字は、いつもの並び
    ask.language = Some(CjkLang::Korean);
    assert_eq!(ask.one(&s, "漢"), (2, Nothing));
    ask.language = None;
    assert_eq!(ask.one(&s, "漢"), (2, Nothing));
    ask.usual = &[];
    assert_eq!(ask.one(&s, "漢"), (1, Nothing));
    // どこにもなければ、主な書体の .notdef
    assert_eq!(ask.one(&s, "字"), (0, Base));
    // 言語ごとの並びは、それぞれの言語だけに効く
    let tongues: [&[&str]; 4] = [&["Far"], &["Usual"], &["Tongue"], &["Second"]];
    ask.by_language = tongues;
    for (l, k) in [(CjkLang::Japanese, 1), (CjkLang::Simplified, 2), (CjkLang::Traditional, 3), (CjkLang::Korean, 4)] {
        ask.language = Some(l);
        assert_eq!(ask.one(&s, "漢"), (k, Nothing), "{l:?}");
    }
}

/// 代わりの書体の印：`font-family` の家と主な書体は偽、代わりの並びと集まりの順は真。覚えに当たったときも、別の指定のあとでも同じ。
#[test]
fn substitutes_are_marked() {
    let pair = font_gen::Selector { selector: 0xe0101, defaults: vec![], glyphs: vec![(0x6f22, 1)] };
    let s = set(&[
        face("Main", "Regular", 400, "A"),
        face("Second", "Regular", 400, "B"),
        face("Usual", "Regular", 400, "ABCD"),
        face("Tongue", "Regular", 400, "D\u{302}"),
        face("Far", "Regular", 400, "EF\u{301}"),
        named_font("Pair", "Regular", 400).table(b"cmap", cmap(&[(0, 5, cmap14(&[pair])), (3, 10, held("漢"))])),
    ]);
    let b = budget();
    let of = |names: &[&str]| FamilyNames::of(&b, names).unwrap();
    let (usual, tongue, none) = (of(&["Usual"]), of(&["Tongue"]), of(&[]));
    let by_language = [tongue.families(), none.families(), none.families(), none.families()];
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: usual.families(), by_language });
    let (named, lost) = (of(&["Main", "Second"]), of(&["Nowhere"]));
    let japanese = Ask { language: Some(CjkLang::Japanese), ..Ask::default() };
    let clusters = ["漢\u{e0101}", "D\u{302}", "A", "B", "C", "D", "E", "E\u{302}", "G", "\u{200b}", "A\u{301}"];
    // 異体字の組・主な書体の早い道を通らないまとまり・名指しの主な書体・名指しの 2 つ目・いつもの並び・言語の並び・集まりの順・基の字だけ・どこにもない・見えない字・記号だけがない
    let named_want = [
        (5, true),
        (3, true),
        (0, false),
        (1, false),
        (2, true),
        (3, true),
        (4, true),
        (4, true),
        (0, false),
        (0, false),
        (0, false),
    ];
    // 主な書体（Tongue）を代わりの並びから取ったとき：主な書体のままなら偽
    let lost_want = [
        (5, true),
        (3, false),
        (2, true),
        (2, true),
        (2, true),
        (3, false),
        (4, true),
        (4, true),
        (3, false),
        (3, false),
        (2, true),
    ];
    for _ in 0..3 {
        for (families, want) in [(&named, named_want), (&lost, lost_want)] {
            let font = x.font(&japanese.spec(families.families())).unwrap();
            let got = clusters.map(|c| {
                let p = x.pick(&font, &c.chars().collect::<Vec<_>>()).unwrap();
                (p.face.0, p.substitute)
            });
            assert_eq!(got, want);
        }
    }
    // 主な書体を集まりの順から取ったとき
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
    let font = x.font(&Ask::default().spec(lost.families())).unwrap();
    let got = ["A", "A\u{302}", "B", "A"].map(|c| {
        let p = x.pick(&font, &c.chars().collect::<Vec<_>>()).unwrap();
        (p.face.0, p.substitute)
    });
    assert_eq!(got, [(0, false), (0, false), (1, true), (0, false)]);
}

/// 主な書体：`font-family` の最初の当たり → 言語の並び → いつもの並び → 集まりで最初の、字を持つ書体の家。
#[test]
fn main_face_falls_back_in_order() {
    let s = set(&[
        face("Empty", "Regular", 400, ""),
        face("First", "Bold", 700, "A"),
        face("First", "Regular", 400, "A"),
        face("Usual", "Regular", 400, "A"),
        face("Tongue", "Regular", 400, "A"),
    ]);
    let mut ask = Ask {
        families: &["Nowhere", "Empty"],
        usual: &["Empty", "Usual"],
        by_language: [&["Tongue"], &[], &[], &[]],
        language: Some(CjkLang::Japanese),
        ..Ask::default()
    };
    // 名指しした書体は、字がなくても主な書体（字は代わりから）
    assert_eq!(ask.all(&s, &["A"]).0, 0);
    assert_eq!(ask.one(&s, "A"), (4, Nothing));
    ask.families = &["Nowhere"];
    assert_eq!(ask.all(&s, &[]).0, 4);
    ask.language = None;
    assert_eq!(ask.all(&s, &[]).0, 3);
    ask.usual = &["Empty"];
    assert_eq!((ask.all(&s, &[]).0, ask.one(&s, "A")), (2, (2, Nothing)));
    ask.weight = 700.0;
    assert_eq!((ask.all(&s, &[]).0, ask.one(&s, "A")), (1, (1, Nothing)));
}

/// `font-family` の家では、照合で選んだ 1 書体だけを見る。同じ家のほかの書体が字を持っていても、次の家へ進む（Chrome と同じ）。
#[test]
fn named_families_offer_one_face() {
    let s = set(&[
        face("Alpha", "Regular", 400, "A"),
        face("Alpha", "Bold", 700, "AB"),
        face("Alpha", "Black", 900, "ABCD"),
        face("Other", "Bold", 700, "ABC"),
        face("Other", "Regular", 400, "AC\u{301}"),
    ]);
    let mut ask = Ask { families: &["Alpha", "Other"], ..Ask::default() };
    let all = |ask: &Ask<'_>| ask.all(&s, &["A", "B", "C", "D", "A\u{301}", "B\u{301}"]).1;
    // B は Other の Bold にもあるが、選ぶのは Regular。集まりの順では、最初に持つ書体の家（Alpha）の中から
    let want = [(0, Nothing), (1, Nothing), (4, Nothing), (2, Nothing), (4, Nothing), (1, Marks)];
    assert_eq!(all(&ask), want);
    ask.weight = 700.0;
    let want = [(1, Nothing), (1, Nothing), (3, Nothing), (2, Nothing), (4, Nothing), (1, Marks)];
    assert_eq!(all(&ask), want);
    // 2 つ目の名前が同じ家の別の書体を指せば、それを使う
    (ask.families, ask.weight) = (&["Alpha", "Alpha-Black"], 400.0);
    assert_eq!(ask.one(&s, "D"), (2, Nothing));
}

/// 代わりの並びと集まりの順では、まとまりを持つ書体だけを相手に照合する。
#[test]
fn only_faces_with_the_cluster_are_matched() {
    let s = set(&[
        face("Alpha", "Regular", 400, "A"),
        face("Alpha", "Bold", 700, "AB"),
        face("Alpha", "Black", 900, "ABC"),
        face("Other", "Regular", 400, "ABCD"),
    ]);
    let ask = Ask { usual: &["Alpha", "Other"], ..Ask::default() };
    assert_eq!(ask.all(&s, &["A", "B", "C", "D"]).1, [(0, Nothing), (1, Nothing), (2, Nothing), (3, Nothing)]);
    // 集まりの順で見つけた書体も、その家の中から選ぶ（0 番の家の Bold ではなく、同じ字を持つ Regular）
    let s = set(&[
        face("Main", "Regular", 400, "x"),
        face("Beta", "Bold", 700, "A"),
        face("Beta", "Regular", 400, "A"),
        face("Beta", "Light", 300, "B"),
    ]);
    let mut ask = Ask { families: &["Main"], ..Ask::default() };
    assert_eq!(ask.one(&s, "A"), (2, Nothing));
    ask.weight = 700.0;
    assert_eq!(ask.one(&s, "A"), (1, Nothing));
}

/// まとまりの全部を持つ書体 → 基の字を持つ書体 → 主な書体。
#[test]
fn whole_clusters_then_bases() {
    let s = set(&[
        face("Main", "Regular", 400, "x"),
        face("Base", "Regular", 400, "A"),
        face("Whole", "Regular", 400, "A\u{20d7}"),
        face("Mark", "Regular", 400, "B\u{301}"),
    ]);
    let ask = Ask { families: &["Main", "Base"], ..Ask::default() };
    let clusters = ["A\u{20d7}", "A\u{301}", "\u{301}", "\u{301}\u{20d7}", "C\u{301}", "A"];
    // 記号だけのまとまりは、最初の字を基の字とみる
    let want = [(2, Nothing), (1, Marks), (3, Nothing), (3, Marks), (0, Base), (1, Nothing)];
    assert_eq!(ask.all(&s, &clusters).1, want);
}

/// 基の字は、最初の記号でない字（前に記号があっても）。
#[test]
fn base_is_the_first_character_that_is_not_a_mark() {
    let s = set(&[
        face("Main", "Regular", 400, "x"),
        face("Mark", "Regular", 400, "\u{301}"),
        face("Letter", "Regular", 400, "A"),
    ]);
    assert_eq!(Ask { families: &["Main"], ..Ask::default() }.one(&s, "\u{301}A"), (2, Marks));
}

/// 覚えは、探した回りごとに分かれる：言語の並びで全部を持つ書体が見つかった家に、別の言語では、基の字だけで当たる（私用の字は集まりの
/// 順で探さない）。
#[test]
fn memos_are_kept_apart_by_round() {
    let s = set(&[
        face("Main", "Regular", 400, "x"),
        face("Icons", "Regular", 400, "A"),
        face("Icons", "Bold", 700, "A\u{e000}"),
    ]);
    let b = budget();
    let families = FamilyNames::of(&b, &["Main"]).unwrap();
    let (icons, none) = (FamilyNames::of(&b, &["Icons"]).unwrap(), FamilyNames::new(&b));
    let by_language = [icons.families(), none.families(), none.families(), none.families()];
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: none.families(), by_language });
    let ask = Ask { language: Some(CjkLang::Japanese), ..Ask::default() };
    let japanese = x.font(&ask.spec(families.families())).unwrap();
    let plain = x.font(&Ask::default().spec(families.families())).unwrap();
    let cluster = ['A', '\u{e000}'];
    assert_eq!(x.pick(&japanese, &cluster).unwrap(), Pick { face: FaceNo(2), substitute: true, missing: Nothing });
    assert_eq!(x.pick(&plain, &cluster).unwrap(), Pick { face: FaceNo(1), substitute: true, missing: Marks });
    assert_eq!(x.pick(&japanese, &cluster).unwrap(), Pick { face: FaceNo(2), substitute: true, missing: Nothing });
}

/// 並びの一部で探す答え（[`FontSelector::pick_listed`]）の覚えは、太さ・範囲・求める形の違うものを混ぜない（同じ組み手で 2 度ずつ引く）。
#[test]
fn listed_picks_are_kept_apart() {
    // 主な書体は、太さが違っても同じ
    let s = set(&[
        face("One", "Regular", 400, "xα"),
        face("Two", "Regular", 400, "xαΙ"),
        face("Two", "Bold", 700, "xαΙ"),
        face("Three", "Regular", 400, "xα\u{345}"),
    ]);
    let b = budget();
    let (families, none) = (FamilyNames::of(&b, &["One", "Two", "Three"]).unwrap(), FamilyNames::new(&b));
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
    let asks = [400.0, 700.0].map(|weight| Ask { weight, ..Ask::default() });
    let fonts = asks.map(|a| x.font(&a.spec(families.families())).unwrap());
    // 太さ・範囲（始まりと終わり）・大文字に写した字を求めるか
    let rows = [
        (0, (0, 3), true, Some(1)),
        (1, (0, 3), true, Some(2)),
        (0, (2, 3), true, None),
        (0, (0, 3), false, Some(3)),
        (0, (0, 2), false, None),
    ];
    for (font, places, cased, want) in [rows, rows].concat() {
        let clusters: [&[char]; 2] = [&['\u{345}'], &['Ι']];
        let found = x.pick_listed(&fonts[font], clusters, places, [cased.into(), 0], |_| Ok(Some(cased))).unwrap();
        assert_eq!(found, want.map(FaceNo), "{font} {places:?} {cased}");
    }
}

/// 合成した形と分解した形のどちらで持っていても、持つとみる。
#[test]
fn normalization_forms_are_equal() {
    let one = |chars: &str, cluster: &str| {
        let s = set(&[face("Main", "Regular", 400, "x"), face("Alpha", "Regular", 400, chars)]);
        Ask { families: &["Main"], ..Ask::default() }.one(&s, cluster)
    };
    for (chars, cluster, want) in [
        ("e\u{301}", "\u{e9}", (1, Nothing)),
        ("\u{e9}", "e\u{301}", (1, Nothing)),
        ("e", "\u{e9}", (0, Base)),
        ("e", "e\u{301}", (1, Marks)),
        // U+1EC7 = U+1EB9 + U+0302 = e + U+0323 + U+0302
        ("e\u{323}\u{302}", "\u{1ec7}", (1, Nothing)),
        ("\u{1eb9}\u{302}", "\u{1ec7}", (1, Nothing)),
        ("\u{1ec7}", "e\u{302}\u{323}", (1, Nothing)),
        ("\u{1ec7}", "e\u{323}\u{302}", (1, Nothing)),
        ("\u{1eb9}", "\u{1ec7}", (0, Base)),
        // 1 字だけの分解（オングストローム → Å → A + 輪）
        ("\u{c5}", "\u{212b}", (1, Nothing)),
        ("A\u{30a}", "\u{212b}", (1, Nothing)),
        ("\u{212b}", "\u{c5}", (0, Base)),
        ("\u{1112}\u{1161}\u{11ab}", "\u{d55c}", (1, Nothing)),
        ("\u{d55c}", "\u{1112}\u{1161}\u{11ab}", (1, Nothing)),
        // 見えない字をはさんだ記号は合成しない。セレクタが後ろにあるだけなら合成する
        ("e\u{e9}", "e\u{34f}\u{301}", (1, Marks)),
        ("e\u{e9}", "e\u{200d}\u{301}", (1, Marks)),
        ("e\u{301}", "e\u{34f}\u{301}", (1, Nothing)),
        ("e\u{e9}", "e\u{301}\u{fe0f}", (1, Nothing)),
    ] {
        assert_eq!(one(chars, cluster), want, "{chars:?} の書体に {cluster:?}");
    }
}

/// 異体字の組は、組を持つ書体を先に探す。なければ、ふつうの形で描く。絵文字の表示の指定は見ない。
#[test]
fn variation_sequences_prefer_faces_with_the_pair() {
    let pair = |family: &str, selector: u32, default: bool| {
        let row = font_gen::Selector {
            selector,
            defaults: if default { vec![(0x6f22, 0)] } else { vec![] },
            glyphs: if default { vec![] } else { vec![(0x6f22, 2)] },
        };
        named_font(family, "Regular", 400).table(b"cmap", cmap(&[(0, 5, cmap14(&[row])), (3, 10, held("漢"))]))
    };
    let s = set(&[
        face("Main", "Regular", 400, "漢"),
        pair("Default", 0xe0100, true),
        pair("Glyph", 0xe0101, false),
        pair("Standard", 0xfe00, false),
        pair("Emoji", 0xfe0f, false),
    ]);
    let ask = Ask { families: &["Main"], ..Ask::default() };
    let clusters = ["漢", "漢\u{e0100}", "漢\u{e0101}", "漢\u{fe00}", "漢\u{e0102}", "漢\u{fe0f}", "\u{e0100}"];
    let want = [0, 1, 2, 3, 0, 0, 0].map(|k| (k, Nothing));
    assert_eq!(ask.all(&s, &clusters).1, want);
    // 組は、すぐ前の字とのもの。見えない字をはさめば組でない
    assert_eq!(ask.all(&s, &["漢\u{200d}\u{e0100}", "漢\u{34f}\u{fe00}"]).1, [(0, Nothing); 2]);
    // 見るのは最初の 1 組
    assert_eq!(ask.all(&s, &["漢\u{e0101}\u{e0100}", "漢\u{e0102}\u{e0100}"]).1, [(2, Nothing), (0, Nothing)]);
    // 見るセレクタの範囲の端
    for (selector, seen) in [(0xfe00, true), (0xfe0d, true), (0xfe0e, false), (0xe0100, true), (0xe01ef, true)] {
        let s = set(&[face("Main", "Regular", 400, "漢"), pair("Pair", selector, false)]);
        let text = format!("漢{}", char::from_u32(selector).unwrap());
        assert_eq!(ask.one(&s, &text), (u32::from(seen), Nothing), "{selector:x}");
    }
    // 主な書体が基の字も持たなければ、組のない書体のうち基の字を持つもの
    let s = set(&[face("Main", "Regular", 400, "x"), face("Han", "Regular", 400, "漢")]);
    assert_eq!(ask.one(&s, "漢\u{e0100}"), (1, Nothing));
}

/// 私用の字は、集まりの順では探さない（名指しした書体と、代わりの並びは見る）。
#[test]
fn private_characters_are_not_searched_everywhere() {
    let s =
        set(&[face("Main", "Regular", 400, "A"), face("Icons", "Regular", 400, "A\u{301}\u{e000}\u{f0001}\u{10fffd}")]);
    let mut ask = Ask { families: &["Main"], ..Ask::default() };
    let private = ["\u{e000}", "\u{f0001}", "\u{10fffd}", "\u{e000}\u{301}"];
    assert_eq!(ask.all(&s, &private).1, [(0, Base); 4]);
    ask.usual = &["Icons"];
    assert_eq!(ask.all(&s, &private).1, [(1, Nothing); 4]);
    (ask.usual, ask.families) = (&[], &["Main", "Icons"]);
    assert_eq!(ask.all(&s, &private).1, [(1, Nothing); 4]);
    // 範囲の端と、そのすぐ外（U+D7FF は、間に代理の範囲がある）
    let ends = ["\u{e000}", "\u{f8ff}", "\u{f0000}", "\u{ffffd}", "\u{100000}", "\u{10fffd}"];
    let outside = ["\u{d7ff}", "\u{f900}", "\u{effff}", "\u{ffffe}", "\u{fffff}", "\u{10fffe}"];
    let s =
        set(&[face("Main", "Regular", 400, "A"), face("Icons", "Regular", 400, &[ends, outside].concat().concat())]);
    let ask = Ask { families: &["Main"], ..Ask::default() };
    assert_eq!(ask.all(&s, &ends).1, [(0, Base); 6]);
    assert_eq!(ask.all(&s, &outside).1, [(1, Nothing); 6]);
}

/// 絵の表（`sbix`）を持つ書体は、字ごとに輪郭があっても、2 字以上のまとまりを持たない（キーキャップは、組むと絵だけの字形になる）。国旗は
/// 持つとみる（組む側が、国の 2 文字で描く）。
#[test]
fn picture_faces_hold_single_characters_only() {
    let emoji = |strikes: &[Vec<u16>]| face("Emoji", "Regular", 400, "1\u{20e3}🇯🇵♀").table(b"sbix", sbix(4, strikes));
    let keycap = face("Keycap", "Regular", 400, "1\u{20e3}");
    let clusters = ["1\u{fe0f}\u{20e3}", "1\u{20e3}", "🇯🇵", "🇯🇯", "♀\u{fe0f}", "🇯"];
    let ask = Ask { families: &["Main"], usual: &["Emoji"], ..Ask::default() };
    // 絵の字形があるのは、`cmap` から引けない字形だけ
    let s = set(&[face("Main", "Regular", 400, "1x"), emoji(&[vec![3]]), keycap.clone()]);
    let want = [(2, Nothing), (2, Nothing), (1, Nothing), (1, Nothing), (1, Nothing), (1, Nothing)];
    assert_eq!(ask.all(&s, &clusters).1, want);
    // ほかに持つ書体がなければ、基の字だけ。名指しした主な書体でも同じ
    let s = set(&[face("Main", "Regular", 400, "1x"), emoji(&[vec![3]])]);
    assert_eq!(ask.one(&s, "1\u{20e3}"), (0, Marks));
    let named = Ask { families: &["Emoji", "Main"], ..ask };
    assert_eq!(named.all(&s, &["1\u{20e3}", "🇯🇵", "1"]).1, [(0, Marks), (1, Nothing), (1, Nothing)]);
    // 国旗とみるのは、U+1F1E6〜1F1FF だけのまとまり
    let near: String = (0x1_f1e5..=0x1_f200).filter_map(char::from_u32).collect();
    let all = face("Emoji", "Regular", 400, &format!("{near}\u{20e3}")).table(b"sbix", sbix(4, &[vec![60]]));
    let s = set(&[face("Main", "Regular", 400, "1x"), all]);
    let held: Vec<u32> =
        near.chars().filter(|&c| ask.one(&s, &format!("{c}{c}")) == (1, Nothing)).map(u32::from).collect();
    assert_eq!(held, (0x1_f1e6..=0x1_f1ff).collect::<Vec<u32>>());
    assert_eq!(ask.one(&s, "🇯\u{20e3}"), (0, Base));
    // 合成して 1 字になるものは、合成した字と同じ答え（どちらの形で持っていても）
    for held in ["1\u{e9}", "1e\u{301}"] {
        let accents = face("Emoji", "Regular", 400, held).table(b"sbix", sbix(4, &[vec![3]]));
        let s = set(&[face("Main", "Regular", 400, "1x"), accents]);
        assert_eq!(ask.all(&s, &["\u{e9}", "e\u{301}", "e\u{301}\u{301}"]).1, [(1, Nothing), (1, Nothing), (0, Base)]);
    }
    // 大きさの組が 1 つもない表は、ないのと同じ
    let s = set(&[face("Main", "Regular", 400, "1x"), emoji(&[]), keycap]);
    assert_eq!(ask.all(&s, &clusters).1, [(1, Nothing); 6]);
}

/// 描かない字がないだけでは、書体を替えない。
#[test]
fn invisible_characters_do_not_change_the_face() {
    let s = set(&[
        face("Main", "Regular", 400, "A👩"),
        face("All", "Regular", 400, "A👩\u{200d}\u{ad}\u{fe0f}\n\u{2028}\u{200b}\u{a0}"),
    ]);
    let ask = Ask { families: &["Main"], ..Ask::default() };
    let clusters = ["\u{ad}", "\r\n", "\u{2028}", "\u{2029}", "\u{200b}", "A\u{fe0f}", "👩\u{200d}👩", "A\u{200d}"];
    assert_eq!(ask.all(&s, &clusters).1, [(0, Nothing); 8]);
    // 改行しない空白は見える字と同じ（送りがある）
    assert_eq!(ask.one(&s, "\u{a0}"), (1, Nothing));
}

/// 幅の違う空白とハイフンは、元の字を持つ書体なら「持つ」（その書体の空白や `-` で描く）。似たほかの字は、そうみない。
#[test]
fn spaces_and_hyphens_stay_in_the_face() {
    let all: String = (0x2000..=0x206f).chain([0xa0, 0x1680, 0x2212, 0x3000]).filter_map(char::from_u32).collect();
    let wide = || face("All", "Regular", 400, &format!("{all}x -"));
    let of = |main: &str, c: u32| {
        let s = set(&[face("Main", "Regular", 400, main), wide()]);
        Ask { families: &["Main"], ..Ask::default() }.one(&s, &char::from_u32(c).unwrap().to_string()).0
    };
    let moved = |main: &str| -> Vec<u32> {
        (0x2000..=0x2027).chain([0xa0, 0x1680, 0x202f, 0x205f, 0x2212, 0x3000]).filter(|&c| of(main, c) == 0).collect()
    };
    // 見えない字（U+200B〜200F）は、どの書体でもよい
    let hidden = [0x200b, 0x200c, 0x200d, 0x200e, 0x200f];
    let with = |more: &[u32]| {
        let mut v = [&hidden, more].concat();
        v.sort_by_key(|&c| (c < 0x2000, c > 0x2027, c));
        v
    };
    let kept = |main| {
        let mut v = moved(main);
        v.sort_by_key(|&c| (c < 0x2000, c > 0x2027, c));
        v
    };
    assert_eq!(kept("x"), with(&[]));
    let spaces: Vec<u32> = (0x2000..=0x200a).chain([0xa0, 0x202f, 0x205f]).collect();
    assert_eq!(kept("x "), with(&spaces));
    assert_eq!(kept("x-"), with(&[0x2010, 0x2011]));
    assert_eq!(kept("x\u{2010}"), with(&[0x2010, 0x2011]));
    assert_eq!(kept("x\u{2011}"), with(&[0x2011]));
}

/// どの字にも箱を返す書体は、名指ししたときだけ使う。
#[test]
fn last_resort_is_used_only_by_name() {
    let every =
        named_font("LastResort", "Regular", 400).table(b"cmap", cmap(&[(3, 10, cmap12(13, &[[0, 0x10_ffff, 1]]))]));
    // ほかに使える書体が 1 つもなくても、名指ししなければ「ない」
    let empty = face("Empty", "Regular", 400, "");
    for (only, first) in [
        (set(std::slice::from_ref(&every)), 0),
        (set(&[every.clone(), empty.clone()]), 0),
        (set(&[empty, every.clone()]), 1),
    ] {
        let mut ask = Ask { families: &["Nowhere"], usual: &["LastResort"], ..Ask::default() };
        assert_eq!(ask.all(&only, &["漢", "漢\u{301}", "\u{ad}"]).1, [(0, Base), (0, Base), (0, Nothing)]);
        ask.families = &["LastResort"];
        assert_eq!(ask.all(&only, &["漢", "漢\u{301}"]).1, [(first, Nothing); 2]);
    }
    let s = set(&[every, face("Main", "Regular", 400, "A")]);
    let mut ask = Ask { families: &["Main"], usual: &["LastResort"], ..Ask::default() };
    assert_eq!(ask.one(&s, "漢"), (1, Base));
    ask.families = &["Nowhere"];
    assert_eq!(ask.all(&s, &["漢"]), (1, vec![(1, Base)], ask.all(&s, &["漢"]).2));
    ask.families = &["LastResort", "Main"];
    assert_eq!(ask.all(&s, &["漢", "A"]).1, [(0, Nothing), (0, Nothing)]);
}

/// 書体が 1 つもない集まりと、字を持つ書体のない集まり。
#[test]
fn sets_without_characters() {
    let ask = Ask { families: &["Main"], usual: &["Main"], ..Ask::default() };
    assert_eq!(ask.all(&set(&[]), &["A", "", "\n", "A\u{301}"]).1, [(0, Base), (0, Nothing), (0, Nothing), (0, Base)]);
    let s = set(&[face("Main", "Regular", 400, "")]);
    assert_eq!(ask.one(&s, "A"), (0, Base));
    assert_eq!(Ask::default().one(&s, "A"), (0, Base));
}

/// 言語の並びを渡さなければ、言語があってもなくても、答えは同じ。
#[test]
fn language_without_lists_changes_nothing() {
    let s = set(&[
        face("Main", "Regular", 400, "A"),
        face("Han", "Bold", 700, "漢字"),
        face("Kana", "Regular", 400, "か漢"),
    ]);
    let clusters = ["A", "漢", "字", "か", "漢\u{e0100}", "か\u{3099}", "無"];
    let ask = Ask { families: &["Main"], usual: &["Kana"], ..Ask::default() };
    let plain = ask.all(&s, &clusters);
    for language in [CjkLang::Japanese, CjkLang::Simplified, CjkLang::Traditional, CjkLang::Korean] {
        let got = Ask { language: Some(language), ..ask }.all(&s, &clusters);
        assert_eq!((got.0, &got.1), (plain.0, &plain.1), "{language:?}");
    }
}

/// 同じ問いを同じ順で聞けば、手間も同じ。同じまとまりの 2 度目は、覚えから答えて安い。
#[test]
fn repeated_clusters_are_cheap() {
    let mut fonts: Vec<_> = (0..200).map(|k| face(&format!("F{k}"), "Regular", 400, "A")).collect();
    fonts.push(face("Han", "Regular", 400, "漢\u{301}"));
    let s = set(&fonts);
    let ask = Ask { families: &["F0"], ..Ask::default() };
    let once = ask.all(&s, &["漢"]);
    assert_eq!(once, ask.all(&s, &["漢"]));
    assert_eq!(once.1, [(200, Nothing)]);
    let many = ask.all(&s, &["漢"; 101]);
    assert_eq!(many.1, [(200, Nothing); 101]);
    assert!((many.2 - once.2) / 100 < 200, "2 度目からの手間が {}", (many.2 - once.2) / 100);
    // 覚えの中身が変わらない字の大きさは、鍵に入らない（1 つの指定の答えを、ほかの大きさでも使う）
    let b = budget();
    let empty = FamilyNames::new(&b);
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: empty.families(), by_language: [empty.families(); 4] });
    let spec = ask.spec(empty.families());
    let small = x.font(&spec).unwrap();
    assert_eq!(x.font(&FontSpec { size: 99.0, optical: false, ..spec }).unwrap(), small);
}

/// 小さな引きの手間を、数のまま照らす（払いの抜けと、覚えの抜けを見つけるため）。`cost` の係数・`mem` の払い方・探す順を変えたら、
/// 増えたか減ったわけを確かめてから、右の数を書き直す。
#[test]
fn work_of_small_searches() {
    let s = set(&[
        face("Empty", "Regular", 400, ""),
        face("Main", "Regular", 400, "x"),
        face("Near", "Regular", 400, "漢A"),
        face("Near", "Bold", 700, "漢"),
        face("Far", "Regular", 400, "字A\u{301}"),
    ]);
    let ask = |families, usual| Ask { families, usual, ..Ask::default() };
    let work = |a: Ask<'_>, clusters: &[&str]| a.all(&s, clusters).2;
    let main = ask(&["Main"], &["Near"]);
    let got = [
        // 主な書体を、並びから・代わりの並びから・集まりの順から
        work(main, &[]),
        work(ask(&["Nowhere", "Main", "main"], &[]), &[]),
        work(ask(&[], &["Empty", "Near"]), &[]),
        work(ask(&[], &["Empty"]), &[]),
        // まとまりを、主な書体・代わりの並び・集まりの順から、どこにもない字
        work(main, &["x"]),
        work(main, &["漢"]),
        work(main, &["字"]),
        work(main, &["無"]),
        work(main, &["A\u{301}"]),
        work(main, &["A\u{302}\u{200d}"]),
        // 2 度目は覚えから
        work(main, &["漢", "漢"]),
        work(main, &["無", "無"]),
        // 覚えの木の途中に挟む（字の種類が 4 つ以上）
        work(main, &["無", "漢", "字", "A", "一", "二"]),
    ];
    assert_eq!(got, [832, 1187, 1241, 944, 841, 2567, 2844, 2643, 3856, 4410, 2607, 2678, 7298]);
}

/// 番号を覚えて使う口（[`FontSelector::family_list`]・[`FontSelector::font_in`]）の答えは、毎回、新しい選びで名前から解いた答えと同じ：
/// 乱数の並び・太さ・幅・傾き・言語を、覚えを使い回しながら繰り返す。
#[test]
fn remembered_lists_give_the_same_fonts() {
    let names = ["Alpha", "Beta", "Gamma", "Alpha Bold", "Nowhere", "Fall", "", "delta"];
    let set = set(&[
        face("Alpha", "Regular", 400, "a"),
        face("Alpha", "Bold", 700, "ab"),
        face("Beta", "Light", 300, "b"),
        face("Beta", "Black", 900, "c漢"),
        face("Beta", "Condensed", 300, "b").table(b"OS/2", os2(&Os2 { weight: 300, width: 3, ..Os2::default() })),
        face("Alpha", "Italic", 400, "a"),
        face("Gamma", "Regular", 400, ""),
        face("Fall", "Regular", 500, "漢字"),
        face("Delta", "Regular", 400, "が"),
    ]);
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x5eed_0f02);
    let mut below = |n: usize| rng.next_u32() as usize % n;
    let b = budget();
    for _ in 0..12 {
        let mut some = |most: usize| -> Vec<&str> { (0..below(most + 1)).map(|_| names[below(names.len())]).collect() };
        let of = |names: &[&str]| FamilyNames::of(&b, names).unwrap();
        let usual = of(&some(2));
        let lists: [_; 4] = core::array::from_fn(|_| of(&some(2)));
        let by_language = lists.each_ref().map(FamilyNames::families);
        let fallbacks = Fallbacks { usual: usual.families(), by_language };
        let families: Vec<_> = (0..8).map(|_| of(&some(4))).collect();
        let mut known = FontSelector::new(&b, &set, fallbacks);
        let mut numbers = vec![None; families.len()];
        for _ in 0..200 {
            let k = below(families.len());
            let spec = FontSpec {
                weight: [1.0, 350.0, 400.0, 500.0, 501.0, 700.0, 1000.0][below(7)],
                stretch: [75.0, 100.0, 125.0][below(3)],
                slope: [Slope::Normal, Slope::Italic, Slope::Oblique(14.0), Slope::Oblique(-14.0)][below(4)],
                language: [
                    None,
                    Some(CjkLang::Japanese),
                    Some(CjkLang::Simplified),
                    Some(CjkLang::Traditional),
                    Some(CjkLang::Korean),
                ][below(5)],
                ..Ask::default().spec(families[k].families())
            };
            let list = match numbers[k] {
                Some(list) => list,
                None => *numbers[k].insert(known.family_list(spec.families).unwrap()),
            };
            let font = known.font_in(list, Want::of(&spec), spec.language).unwrap();
            let mut fresh = FontSelector::new(&b, &set, fallbacks);
            let plain = fresh.font(&spec).unwrap();
            assert_eq!((font.main, font.want, font.language), (plain.main, plain.want, plain.language), "{spec:?}");
            for c in ['a', 'b', '漢', 'が', '☃'] {
                assert_eq!(known.pick(&font, &[c]).unwrap(), fresh.pick(&plain, &[c]).unwrap(), "{spec:?} {c}");
            }
        }
    }
}

/// 同じ家の書体が 4,096 個あっても、1 度の引きの手間は書体の数に比例する。
#[test]
fn many_faces_cost_what_they_take() {
    let data = Arc::new(face("Alpha", "Regular", 400, "A").build());
    let sources: Vec<_> = (0..4096).map(|_| FontSource { key: FontKey([0; 32]), data: data.clone() }).collect();
    let s = FontSet::new(&sources, &FontLimits::DEFAULT, &Never).unwrap();
    let ask = Ask { families: &["Alpha"], usual: &["Alpha"], ..Ask::default() };
    let (main, picks, work) = ask.all(&s, &["漢"]);
    assert_eq!((main, picks), (0, vec![(0, Base)]));
    // 主な書体の照合・並び 2 本・集まりの順の 4 回だけ、全部の書体を見る
    assert!((4096 * 4..4096 * 200).contains(&work), "{work}");
}

/// 同じ家の名前で太さの違う書体から、書体の様子が返る。
#[test]
fn styles_of_picks() {
    let bold = named_font("Alpha", "Bold", 700)
        .table(b"name", name(&[english(1, "Alpha"), english(2, "Bold"), english(6, "Alpha-Bold")]))
        .table(b"OS/2", os2(&Os2 { weight: 700, selection: 0x20, ..Os2::default() }));
    let s = set(&[face("Alpha", "Regular", 400, "A"), bold]);
    let b = budget();
    let families = FamilyNames::of(&b, &["Alpha"]).unwrap();
    let none = FamilyNames::new(&b);
    let mut x = FontSelector::new(&b, &s, Fallbacks { usual: none.families(), by_language: [none.families(); 4] });
    let font = x.font(&Ask { weight: 700.0, ..Ask::default() }.spec(families.families())).unwrap();
    assert_eq!(font.main, FaceNo(1));
    let (heavy, light) = (x.style(FaceNo(1), &font).unwrap(), x.style(FaceNo(0), &font).unwrap());
    assert_eq!((heavy.weight, heavy.bold, light.weight, light.bold), (700 << 16, true, 400 << 16, false));
    assert_eq!(x.style(FaceNo(2), &font), None);
}
