//! AAT の試験の書体（`tests/fonts/aat/`。作り方は `gen_fonts.py`）の組版の結果を、期待値で固定する（M5 の単位 K）。期待値は HarfBuzz 15.2.0
//! の出力で、harfrust 0.12.0 とも同じ（`trak` の書体だけは、整数に丸めた hb-shape の送り。組版の口は端数のまま渡す）。書き方は「字形=もとの字+送り@ずれ」。結合の記号を基の字と
//! 1 つのまとまりにするのは前の段（単位 H）なので、ここでは字ごとに分かれる。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use sumie::fuzzing::{AatInput, Check, ShapeInput, ShapeMethod, ShapedGlyph, aat_shape, shape_run};
use sumie::{FontKey, FontLimits, FontSet, FontSource, Never};

struct Font(FontSet);

fn font(name: &str) -> Font {
    let path = format!("{}/../../tests/fonts/aat/SumieTest{name}-Regular.ttf", env!("CARGO_MANIFEST_DIR"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}：{e}"));
    let set = FontSet::new(&[FontSource { key: FontKey([1; 32]), data: Arc::new(data) }], &FontLimits::DEFAULT, &Never);
    Font(set.unwrap())
}

impl Font {
    fn shape(&self, text: &str, size: f64, features: &[([u8; 4], u32)]) -> Vec<ShapedGlyph> {
        let mut glyphs = Vec::new();
        let input = AatInput { text, features, point_size: Some(size), ..AatInput::default() };
        let out = aat_shape(&self.0, 0, &input, &Never, &mut |g| glyphs.push(g));
        assert_eq!((out.check, out.stopped), (Check::Ok, false), "{text}");
        glyphs
    }

    /// [`shape_run`] の組版（方式を選ぶ道）。書き方は `hb-shape` のもの。
    fn run(&self, text: &str, rtl: bool, script: [u8; 4]) -> String {
        let input = ShapeInput {
            text,
            lang: "",
            features: &[],
            variations: &[],
            point_size: None,
            method: ShapeMethod::Auto,
            rtl: Some(rtl),
            script: Some(script),
            before: "",
            after: "",
        };
        let mut out = vec![];
        assert!(shape_run(&self.0, 0, &input, &mut |g| out.push(g)).unwrap());
        out.iter().map(|g| format!("{}={}+{}", g.glyph, g.cluster, g.advance[0])).collect::<Vec<_>>().join("|")
    }

    fn line(&self, text: &str, size: f64, features: &[([u8; 4], u32)]) -> String {
        let glyphs = self.shape(text, size, features);
        let one = |g: &ShapedGlyph| {
            assert_eq!(g.advance[1], 0);
            let at = if g.offset == [0, 0] { String::new() } else { format!("@{},{}", g.offset[0], g.offset[1]) };
            format!("{}={}+{}{at}", g.glyph, g.cluster, g.advance[0])
        };
        glyphs.iter().map(one).collect::<Vec<_>>().join(" ")
    }
}

/// `morx`（既定の旗）：序数・時刻の「:」のまわりの斜線つきの 0・合字・矢・消す字。
#[test]
fn substitution() {
    let f = font("AAT");
    let line = |t| f.line(t, 12.0, &[]);
    assert_eq!(line("1st 3rd"), "18=0+606 135=1+487 136=2+482 1=3+294 20=4+606 134=5+544 120=6+616");
    assert_eq!(line("0:0 x0"), "17=0+606 27=1+302 17=2+606 1=3+294 89=4+563 153=5+606");
    assert_eq!(line("affluent fi"), "66=0+595 114=1+980 86=4+652 70=5+598 79=6+652 85=7+395 1=8+294 115=9+636");
    assert_eq!(line("a->b ~x"), "66=0+595 109=1+534 31=2+606 67=3+649 1=4+294 89=6+563");
}

/// 求める feature（`feat` に載っている種類だけが効く）。
#[test]
fn requested_features() {
    let f = font("AAT");
    assert_eq!(
        f.line("Ham 19", 12.0, &[(*b"smcp", 1), (*b"onum", 1)]),
        "41=0+775 117=1+562 129=2+770 1=3+294 144=4+433 152=5+609"
    );
    assert_eq!(f.line("office", 12.0, &[(*b"liga", 0)]), "80=0+639 71=1+378 71=2+378 74=3+292 68=4+514 70=5+598");
    assert_eq!(f.line("office", 12.0, &[(*b"zero", 1)]), f.line("office", 12.0, &[]));
}

/// `kerx`（対・状態機械・`ankr` の点での結び）。
#[test]
fn positions() {
    let f = font("AAT");
    let line = |t| f.line(t, 12.0, &[]);
    assert_eq!(line("AVATA"), "34=0+635 55=1+559@-37,0 34=2+606@-37,0 53=3+530@-30,0 34=4+643@-30,0");
    assert_eq!(
        line("LVY Ke P,o"),
        "45=0+535 55=1+612@-22,0 58=2+600 1=3+294 44=4+642 70=5+587@-11,0 1=6+294 49=7+588 13=8+252@-50,0 80=9+639"
    );
    assert_eq!(line("T..,"), "53=0+590 15=1+212@-90,0 15=2+272@-30,0 13=3+302");
    assert_eq!(
        line("x\u{301}\u{302} c\u{327}"),
        "89=0+563 157=1+0@-54,-10 158=2+0@-301,210 1=3+294 68=4+514 159=5+0@-264,-10"
    );
    assert_eq!(
        f.line("AVA P,o", 12.0, &[(*b"kern", 0)]),
        "34=0+673 55=1+634 34=2+673 1=3+294 49=4+639 13=5+302 80=6+639"
    );
}

/// `trak`（`STAT` もある書体）：大きさで字の間が変わる。
#[test]
fn tracking_follows_the_size() {
    let f = font("AAT");
    assert_eq!(f.line("Ham", 6.0, &[]), "41=0+781 66=1+601 78=2+975");
    assert_eq!(f.line("Ham", 48.0, &[]), "41=0+721 66=1+541 78=2+915");
    let kern = font("AATKern");
    assert_eq!(kern.line("Ham", 6.0, &[]), kern.line("Ham", 48.0, &[]), "STAT のない書体の trak は使わない");
}

/// Apple の形の `kern`（形 0〜3 と、行から離れる動き）。
#[test]
fn apple_kern() {
    let f = font("AATKern");
    let line = |t| f.line(t, 12.0, &[]);
    assert_eq!(line("AVATAR"), "34=0+601 55=1+525@-37,0 34=2+572@-37,0 53=3+496@-30,0 34=4+609@-30,0 51=5+622");
    assert_eq!(line("Ty P. LT"), "53=0+556 90=1+510 1=2+260 49=3+554 15=4+218@-50,0 1=5+260 45=6+524 53=7+556");
    let raised =
        "89=0+529 63=1+572 19=2+572@0,300 1=3+260 90=4+510 63=5+572 18=6+572@0,300 17=7+572@0,300 91=8+470@0,300";
    assert_eq!(line("x^2 y^10z"), raised);
    assert_eq!(f.line("x^2 y^10z", 12.0, &[(*b"kern", 0)]), raised, "行から離れる動きは残る");
}

/// 並べ替えと挿入。
#[test]
fn rearrangement_and_insertion() {
    let f = font("AATLater");
    let line = |t| f.line(t, 12.0, &[]);
    assert_eq!(line("a=b"), "66=0+561 14=1+322 30=1+572 67=2+615");
    assert_eq!(line("kick"), "74=0+258 76=0+534 68=2+480 76=3+534");
    assert_eq!(line("skunk =k"), "84=0+479 76=1+534 86=2+618 79=3+618 76=4+534 1=5+260 14=6+322 30=6+572 76=7+534");
    assert_eq!(line("spy k"), "84=0+479 81=1+615 90=2+510 1=3+260 76=4+534");
}

/// 向きが文字の種類の本来の向きと逆の区切りは、`morx` の書体でも、字の並びを裏返して本来の向きで組む（「:」のまわりの規則は、裏返した並びで当たる）。
#[test]
fn turned_items() {
    let f = font("AAT");
    for (script, rtl, text, want) in [
        (b"Latn", false, "Hello", "41=0+775|70=1+598|77=2+292|77=3+292|80=4+639"),
        (b"Latn", true, "Hello", "80=4+639|77=3+292|77=2+292|70=1+598|41=0+775"),
        (b"Latn", true, "Ham \u{5d0}", "0=4+634|1=3+294|78=2+969|66=1+595|41=0+775"),
        (b"Latn", true, "10:30", "17=4+606|20=3+606|27=2+302|17=1+606|18=0+606"),
        (b"Hebr", false, "\u{5d0}\u{5d1}", "0=0+634|0=1+634"),
    ] {
        assert_eq!(f.run(text, rtl, *script), want, "{text}");
    }
}

/// 置き換えだけ・字の間だけが AAT の書体（位置と置き換えの残りは OpenType。H が合わせる）の、AAT の分。
#[test]
fn mixed_fonts() {
    let ids = |s: String| s.split(' ').map(|g| g.split('+').next().unwrap().to_owned()).collect::<Vec<_>>().join(" ");
    assert_eq!(ids(font("AATMixed").line("office 1st", 12.0, &[])), "80=0 115=1 68=4 70=5 1=6 18=7 141=8 142=9");
    assert_eq!(font("AATTrack").line("fi AV", 48.0, &[]), "71=0+324 74=1+238 1=2+240 34=3+619 55=4+580");
}
