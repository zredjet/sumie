//! 組版の出力：L（位置）が読む、区切りごとの書体と字形の並び。木も計算した値も知らない。
//!
//! 字形の送りとずれは、書体の単位の整数（1 em は [`ShapedRun::em`]）のまま渡す。画面の px にして足すのは L（`text::layout`）で、送りを 1 つずつ
//! 丸めてから足す（architecture.md §7.2 の L。Chrome 159 の実測）。1 em の大きさも L が決める（`layout::RunLook::size`。文字の大きさに、
//! 画面への倍率・[`ShapedRun::scale`] の順に掛け、切り捨てたり四捨五入したりしたもの）。

use super::buffer::GlyphPos;
use super::input::TextRange;
use crate::font::{CoordsNo, FaceNo, GlyphId};
use crate::mem::{MVec, Plain};

/// 区切りの印（[`ShapedRun::marks`] のビット）。
pub(crate) mod marks {
    /// 太字を合成する（求めた太さが 500 を超え、当たった書体が太字でなく、`wght` の軸も届かず、`font-synthesis` が許すとき）。
    /// 量は L が決める
    pub(crate) const EMBOLDEN: u32 = 1 << 0;
    /// 斜体を合成する（斜体を求め、当たった書体が斜体でなく、軸でも傾かず、`font-synthesis` が許すとき）
    pub(crate) const SLANT: u32 = 1 << 1;
    /// 縮めた大文字で描く字（`ShapedRun::scale` に倍率が入っている）
    pub(crate) const SMALL: u32 = 1 << 2;
    /// 縦書きで立てる字（[`super::super::orient`]）の区切り。送りとずれは、下へ進む向きのもの
    pub(crate) const UPRIGHT: u32 = 1 << 4;
    /// 書体に縦書きの字形がなければ、立てずに寝かせる
    pub(crate) const NEEDS_FORM: u32 = 1 << 9;
    /// 警告：並べ替えの要る文字の種類（[`super::super::item::COMPLEX`]）の字がある（並べ替えずに描く）
    pub(crate) const WARN_COMPLEX: u32 = 1 << 5;
    /// 警告：カラーの絵文字がある（色の絵は描かない）
    pub(crate) const WARN_EMOJI: u32 = 1 << 6;
    /// つながる文字（アラビア・シリア・モンゴル・パスパ・ンコ・マンダ・ロヒンギャ）の区切り。字の間（`letter-spacing`）を入れるのは、
    /// 語の間（`word-spacing`）も入る空白の後ろだけ（Chrome 159 の実測。数字や記号の後ろにも入らない）。`10` ＋ U+202F ＋ `000` のような、U+202F と
    /// 数字だけの続きも、モンゴル文字の区切りになるので、ここに入る
    pub(crate) const CURSIVE: u32 = 1 << 7;
    /// 警告：組版の歩数か字形の数の頭打ちに当たり、当てはめを途中でやめた（字形はそこまでのもの）
    pub(crate) const CAPPED: u32 = 1 << 8;
}

/// 字形の旗（[`RunGlyph::flags`] のビット）。
pub(crate) mod glyph_flags {
    /// 書体が見つからなかった字（.notdef で描く。T が報告に載せる。もとの字は [`super::RunGlyph::source`]）
    pub(crate) const MISSING: u16 = 1 << 0;
    /// 描くものがない：見えない字（置き換えて見えるようになったものを除く）。輪郭を読まなくてよく、送りは 0。ふつうの空白には立てない
    pub(crate) const BLANK: u16 = 1 << 1;
    /// この字形の送りに [`super::ShapedRun::track`] を足す。足すどの字形にも立てる（区切りの最後の字形だけではない）ので、区切りの頭からの旗の数が、
    /// そこまでに足した回数になる
    pub(crate) const TRACKED: u16 = 1 << 2;
}

/// 区切り 1 つ。区切りの順は、もとの字の順（見た目の順に並べるのは、M6 の単位 Y）。右から左の区切りの字形は、もう見える順（左の字形が先）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShapedRun {
    /// もとの字（[`super::input::TextInput::chars`] の範囲）
    pub(crate) chars: TextRange,
    /// 字形（[`ShapedText::glyphs`] の範囲）。M6 で描く並びのほか、書体の `morx` が全部の字形を消した並びも、空になる
    pub(crate) glyphs: TextRange,
    pub(crate) face: FaceNo,
    /// 可変の座標（V が付けた番号。0 は既定の実体）
    pub(crate) coords: CoordsNo,
    /// 初めの字の値の組の番号（区切りの中の値の組は、番号が違っても中身が同じ）
    pub(crate) style: u32,
    /// [`marks`] のビット
    pub(crate) marks: u32,
    /// 字形の送りとずれの単位で測った 1 em。ふつうは書体の upem で、割り切れない幅の空白が入る区切りだけ、その決まった倍
    pub(crate) em: u32,
    /// 立て方
    pub(crate) stance: RunStance,
    pub(crate) pad: [u8; 3],
    /// 文字の大きさに掛ける倍率。縮めた大文字（[`marks::SMALL`]）の区切りでは 0.7 だけ、ほかの区切りでは `font-size-adjust` の倍率（合成の縮めた
    /// 大文字は `font-size-adjust` を見ない。Chrome 159 の実測）。丸めずに渡す（L が、大きさを 0.01 px に切り捨てる前に掛ける）
    pub(crate) scale: f64,
    /// [`glyph_flags::TRACKED`] の字形の送りに 1 つずつ足す、書体の `trak` の量（[`ShapedRun::em`] の単位。端数のまま）
    pub(crate) track: f64,
}

impl Plain for ShapedRun {}

/// 組んだ区切りの立て方（[`Stance::Mixed`](super::input::Stance::Mixed) は、ここではどちらかに決まっている）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "M6 の V1（縦書きの組版）が使う")]
pub(crate) enum RunStance {
    /// 横書き
    Flat = 0,
    /// 縦書きの中で立てた字
    Upright = 1,
    /// 縦書きの中で寝かせた字（横書きのまま組んで、並べるときに回す）
    Rotated = 2,
}

impl Plain for RunStance {}

/// 字形 1 つ。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunGlyph {
    /// 組版の表が書いたとおりの番号。壊れた書体では、書体の字形の数の外のことがある（輪郭はない）
    pub(crate) id: GlyphId,
    /// [`glyph_flags`] のビット
    pub(crate) flags: u16,
    /// まとまりの始めの字（[`super::input::TextInput::chars`] の番号）。同じ番号の続く字形が 1 つのまとまり（位置と回転を一緒に受け、
    /// `textLength` の配りと字の間の単位になる）。UAX #29 のまとまりとは少し違う（U+200C と、大文字に写した下付きのイオタ〔U+0345〕は自分の番号で始まるなど。
    /// `text::normalize::Normalizer::put_cluster`）。`textLength` はどの番号にも配る。`letter-spacing` は、番号の最初の字が BMP の
    /// Default_Ignorable か U+FFFC なら足さない（字形の幅は見ない。Chrome 159）。[`marks::CURSIVE`] の区切りでは、語の間も入る空白の
    /// 番号にだけ足す
    pub(crate) cluster: u32,
    /// 字形を作った字（同じく、もとの字の番号）。書体の境をまたぐ合字では、隣の並びの字のこともある
    pub(crate) source: u32,
    /// 送りとずれ（[`ShapedRun::em`] の単位）。壊れた書体（極端な差分）では i32 の端まで行くので、和は i64 か f64 で取る
    pub(crate) pos: GlyphPos,
    /// この字形の前までに、[`ShapedRun::track`] を足した回数（区切りの頭から、この字形より前の [`glyph_flags::TRACKED`] の数）。ほかの字形に付く字形
    /// （記号）では、付いた先の字形の前までの回数：`pos` のずれは書体の単位だけなので、間に足した分だけ相手から離れないように戻してある（先の字形に
    /// 付くこともある）。相手が隣の書体の側で、この並びになくても同じ：前の側なら頭の 0 で止め、後ろの側なら、相手の前までの隣の字形の分も数える
    /// ので、この並びの [`glyph_flags::TRACKED`] の数を超えうる。送りを 0 にして左へ戻した字形では、戻した 1 つだけ少ない
    pub(crate) tracks: u32,
}

impl Plain for RunGlyph {}

/// `text` 要素 1 つ分の出力。書体が 1 つもない集まりでは空（木の段は、その前に `TextWithoutFonts` で断る）。
pub(crate) struct ShapedText<'b> {
    pub(crate) runs: MVec<'b, ShapedRun>,
    pub(crate) glyphs: MVec<'b, RunGlyph>,
}
