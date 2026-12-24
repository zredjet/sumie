//! 層 1：幾何の型（architecture.md §6.1・ADR-30・ADR-38）。変形・点・矩形・パス（命令と座標の置き場）・弧・図形のパス・
//! 厳密な外接矩形。字句を知らない（パスのデータの読みは `values`）。
//!
//! - パスはユーザー単位の `f64` で持つ。命令は `MOVE`・`LINE`・`QUAD`・`CUBIC`・`ARC`・`CLOSE`（と `Z` のあとの暗黙の
//!   移動 `MOVE_IMPLICIT`）で、命令ごとに決まった数の座標を持つ（[`coords_of`]）。命令と座標は別の並びに詰める（木の幾何の置き場をそのまま使う。use で展開した節は同じ
//!   範囲を指す）
//! - 弧は 3 次曲線に分けず、中心と 2 × 2 の行列（x 軸の回転と半径を掛けたもの）・始めの角・回る角・終わりの点で持つ
//!   （SVG 1.1 付録 F.6.5 の式で中心の形に直す。半径が足りなければ F.6.6 のとおり広げる）。平坦化は角を均等に分けて点を
//!   求める（変形の下でもそのまま楕円の弧なので、どの倍率でも 3 次曲線の近似の誤差がない）。終わりの点は書いたとおりの点
//! - 図形は SVG 2 の同じ形のパス（rect は右上へ向かう角から時計回り、円と楕円は `(cx + rx, cy)` から時計回り）。角の弧は
//!   中心の形で直に作る（端点の形からの変換の丸めがない）
//! - 計算で有限でない値が出たら、その弧は線にする（数の大きさの上限を持たない。ADR-32）

#![allow(dead_code, reason = "試験と M3 の外接矩形（objectBoundingBox）から使う口がある")]

pub(crate) mod arclen;
pub(crate) mod box32;
pub(crate) mod flatten;
pub(crate) mod hairline;
pub(crate) mod measure;
pub(crate) mod sbox;
pub(crate) mod stroke;

use crate::error::Error;
use crate::math;
use crate::mem::{MVec, Plain};

/// 2 × 3 の変形の行列（`[a c e; b d f]`）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Transform {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) e: f64,
    pub(crate) f: f64,
}

impl Plain for Transform {}

impl Transform {
    pub(crate) const IDENTITY: Transform = Transform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// `self × o`（`o` を先に当てる）。
    pub(crate) fn then(&self, o: &Transform) -> Transform {
        Transform {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            e: self.a * o.e + self.c * o.f + self.e,
            f: self.b * o.e + self.d * o.f + self.f,
        }
    }

    pub(crate) fn finite(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.e, self.f].iter().all(|v| v.is_finite())
    }

    /// 点を写す。
    pub(crate) fn apply(&self, p: Point) -> Point {
        Point { x: self.a * p.x + self.c * p.y + self.e, y: self.b * p.x + self.d * p.y + self.f }
    }

    /// 向き（平行移動なし）を写す。
    pub(crate) fn apply_vec(&self, p: Point) -> Point {
        Point { x: self.a * p.x + self.c * p.y, y: self.b * p.x + self.d * p.y }
    }

    /// 行列式。
    pub(crate) fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// 逆の変形（逆にできないか有限でなければ None）。
    pub(crate) fn invert(&self) -> Option<Transform> {
        let det = self.det();
        if det == 0.0 || !det.is_finite() {
            return None;
        }
        let t = Transform {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            e: (self.c * self.f - self.d * self.e) / det,
            f: (self.b * self.e - self.a * self.f) / det,
        };
        if t.finite() { Some(t) } else { None }
    }

    /// 一様な倍率の `s` 倍（描く座標系 = ユーザー単位 × 倍率。FR-OUT-03）。
    pub(crate) fn scaled(&self, s: f64) -> Transform {
        Transform { a: self.a * s, b: self.b * s, c: self.c * s, d: self.d * s, e: self.e * s, f: self.f * s }
    }

    /// 線形の部分の最大の特異値（単位の向きを最も伸ばす倍率）。有限でなければ ∞。
    pub(crate) fn max_scale(&self) -> f64 {
        max_singular(self.a, self.c, self.b, self.d)
    }

    /// 列（x の向き・y の向きの単位の写し）の長さの大きい方。Chrome が線と破線の細かさを決める倍率（Chrome 159 の出力から。
    /// 回転では変わらず、縦横の倍率が違えば大きい方。ADR-262）。
    pub(crate) fn column_scale(&self) -> f64 {
        math::max(math::hypot(self.a, self.b), math::hypot(self.c, self.d))
    }
}

/// 変形の並びを Chrome の丸めで積む（照明の中身の箱の縁を画素まで合わせる。M4 の単位 E2d。ADR-215 (3)(イ)）：拡大と移動だけのうちは
/// 積と和を 1 つずつ f32 に丸め、回転・傾き（何もしない角度のものは除く）・行列を通ったら f64 のまま積む。奥行きのある関数を通ったら 4 × 4 の行列で積む（どれも
/// Chrome 159 の絵から）。変形の原点は、移動だけの並びには使わず、ほかは原点への移動から積み始める。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Chain {
    /// 原点を使わないもの・原点への移動から積んだもの
    plain: Steps,
    about: Steps,
    origin: [f64; 3],
    /// 移動のほかの関数を通ったか
    turned: bool,
    /// 奥行きのある関数を通ってからの行列（原点への移動から積んだもの）
    deep: Option<Matrix4>,
    /// 奥行きの書き方の関数を通ったか（[`Chain::raise`]）
    raised: bool,
}

#[derive(Debug, Clone, Copy)]
struct Steps {
    m: Transform,
    /// 回転・傾き・行列を通ったか（f64 で積む）
    full: bool,
}

impl Steps {
    fn translate(&mut self, x: f64, y: f64) {
        if self.full {
            self.m = self.m.then(&Transform { e: x, f: y, ..Transform::IDENTITY });
        } else {
            self.m.e = round32(round32(self.m.a * x) + self.m.e);
            self.m.f = round32(round32(self.m.d * y) + self.m.f);
        }
    }

    fn scale(&mut self, x: f64, y: f64) {
        if self.full {
            self.m = self.m.then(&Transform { a: x, d: y, ..Transform::IDENTITY });
        } else {
            self.m.a = round32(self.m.a * x);
            self.m.d = round32(self.m.d * y);
        }
    }

    fn other(&mut self, t: &Transform) {
        self.m = self.m.then(t);
        self.full = true;
    }
}

/// 最も近い f32 の値（f32 の外は無限：[`Chain::finish`] が確かめる）。
fn round32(v: f64) -> f64 {
    f64::from(v as f32)
}

impl Chain {
    /// 変形の原点 (`x`, `y`, `z`) で始める。
    pub(crate) fn new(x: f64, y: f64, z: f64) -> Chain {
        let origin = [round32(x), round32(y), round32(z)];
        let start = Steps { m: Transform::IDENTITY, full: false };
        let mut chain = Chain { plain: start, about: start, origin, turned: false, deep: None, raised: false };
        chain.about.translate(origin[0], origin[1]);
        if origin[2] != 0.0 {
            chain.deep = Some(Matrix4::translate(origin[0], origin[1], origin[2]));
        }
        chain
    }

    /// 移動（数は f32 の値で渡す）。
    pub(crate) fn translate(&mut self, x: f64, y: f64, z: f64) {
        if z != 0.0 || self.deep.is_some() {
            return self.push(&Matrix4::translate(x, y, z));
        }
        self.plain.translate(x, y);
        self.about.translate(x, y);
    }

    /// 拡大（数は f32 の値で渡す）。
    pub(crate) fn scale(&mut self, x: f64, y: f64, z: f64) {
        if z != 1.0 || self.deep.is_some() {
            return self.push(&Matrix4::scale(x, y, z));
        }
        self.plain.scale(x, y);
        self.about.scale(x, y);
        self.turned = true;
    }

    /// 回転・傾き。
    pub(crate) fn turn(&mut self, t: &Transform) {
        if *t == Transform::IDENTITY { self.still() } else { self.matrix(t) }
    }

    /// 何もしない角度の回転・傾きと `perspective(none)`：積み方は変えず、原点だけを使わせる。
    pub(crate) fn still(&mut self) {
        self.turned = true;
    }

    /// 奥行きの書き方の関数（`translateZ()`・`rotateX()`・`matrix3d()` など。`perspective()` は除く）を通った：何もしない値でも、Chrome は
    /// 要素の前後の図形を分けて描く。
    pub(crate) fn raise(&mut self) {
        self.raised = true;
    }

    /// [`Chain::raise`] を通ったか。
    pub(crate) fn raised(&self) -> bool {
        self.raised
    }

    /// 行列（何もしないものも、通ったら f64 で積む）。
    pub(crate) fn matrix(&mut self, t: &Transform) {
        if self.deep.is_some() {
            return self.push(&Matrix4::from_2d(t));
        }
        self.plain.other(t);
        self.about.other(t);
        self.turned = true;
    }

    /// 3 次元の行列（面の中の行列なら [`Chain::matrix`] と同じ）。
    pub(crate) fn solid(&mut self, t: &Matrix4) {
        if self.deep.is_none() && t.is_2d() {
            self.matrix(&t.flatten());
        } else {
            self.push(t);
        }
    }

    /// 4 × 4 の行列で積む。
    fn push(&mut self, t: &Matrix4) {
        let m = self.deep.unwrap_or(Matrix4::from_2d(&self.about.m));
        self.deep = Some(m.then(t));
    }

    /// 積み終えた行列（有限でなければ None）。
    pub(crate) fn finish(mut self) -> Option<Transform> {
        let [x, y, z] = self.origin;
        let t = if let Some(m) = self.deep {
            m.then(&Matrix4::translate(-x, -y, -z)).flatten()
        } else if self.turned {
            self.about.translate(-x, -y);
            self.about.m
        } else {
            self.plain.m
        };
        t.finite().then_some(t)
    }
}

/// 4 × 4 の行列（行の順。点は列ベクトル）。CSS の 3 次元の変形の関数を掛け合わせ、原点の移動まで含めてから 2 次元の 6 項を
/// 取る（Chrome と同じ。ADR-113 (1)・ADR-114 (8)）。成分は `get` で読む（添字で落ちない）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Matrix4 {
    pub(crate) m: [[f64; 4]; 4],
}

impl Matrix4 {
    pub(crate) const IDENTITY: Matrix4 =
        Matrix4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] };

    /// (i, j) の成分。
    pub(crate) fn at(&self, i: usize, j: usize) -> f64 {
        self.m.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0)
    }

    /// `self × o`（`o` を先に当てる）。和は k = 0〜3 の順に足す。
    pub(crate) fn then(&self, o: &Matrix4) -> Matrix4 {
        let m = core::array::from_fn(|i| {
            core::array::from_fn(|j| {
                let mut s = self.at(i, 0) * o.at(0, j);
                s += self.at(i, 1) * o.at(1, j);
                s += self.at(i, 2) * o.at(2, j);
                s += self.at(i, 3) * o.at(3, j);
                s
            })
        });
        Matrix4 { m }
    }

    /// 2 次元の変形を埋める。
    pub(crate) fn from_2d(t: &Transform) -> Matrix4 {
        Matrix4 { m: [[t.a, t.c, 0.0, t.e], [t.b, t.d, 0.0, t.f], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] }
    }

    /// 平行移動。
    pub(crate) fn translate(x: f64, y: f64, z: f64) -> Matrix4 {
        Matrix4 { m: [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z], [0.0, 0.0, 0.0, 1.0]] }
    }

    /// 倍率。
    pub(crate) fn scale(x: f64, y: f64, z: f64) -> Matrix4 {
        Matrix4 { m: [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0], [0.0, 0.0, 0.0, 1.0]] }
    }

    /// 遠近（CSS Transforms 2 の `perspective(d)`：w に −z/d を足す。d が 1 より小さければ 1）。
    pub(crate) fn perspective(d: f64) -> Matrix4 {
        let d = if d < 1.0 { 1.0 } else { d };
        let mut m = Matrix4::IDENTITY;
        if let Some(r) = m.m.get_mut(3)
            && let Some(v) = r.get_mut(2)
        {
            *v = -1.0 / d;
        }
        m
    }

    /// 軸 (x, y, z) のまわりに `deg` 度回す（CSS Transforms 2 の `rotate3d`。軸の長さが 0 なら回さない）。
    pub(crate) fn rotate(x: f64, y: f64, z: f64, deg: f64) -> Matrix4 {
        let len = (x * x + y * y + z * z).sqrt();
        if !(len > 0.0 && len.is_finite()) {
            return Matrix4::IDENTITY;
        }
        let (x, y, z) = (x / len, y / len, z / len);
        let half = deg * math::DEG_TO_RAD / 2.0;
        let (s, c) = (math::sin(half), math::cos(half));
        let sc = s * c;
        let sq = s * s;
        Matrix4 {
            m: [
                [1.0 - 2.0 * (y * y + z * z) * sq, 2.0 * (x * y * sq - z * sc), 2.0 * (x * z * sq + y * sc), 0.0],
                [2.0 * (x * y * sq + z * sc), 1.0 - 2.0 * (x * x + z * z) * sq, 2.0 * (y * z * sq - x * sc), 0.0],
                [2.0 * (x * z * sq - y * sc), 2.0 * (y * z * sq + x * sc), 1.0 - 2.0 * (x * x + y * y) * sq, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// 軸 (x, y, z) のまわりの、sin と cos が `sn`・`cs` の回転（座標軸のまわりなら、`cs` と 1 がそのまま対角に並ぶ。照明の中身の
    /// 箱の積み方。M4 の単位 E2d）。軸の長さが 0 なら回さない。
    pub(crate) fn spun(x: f64, y: f64, z: f64, sn: f64, cs: f64) -> Matrix4 {
        let len = (x * x + y * y + z * z).sqrt();
        if !(len > 0.0 && len.is_finite()) {
            return Matrix4::IDENTITY;
        }
        let (x, y, z) = (x / len, y / len, z / len);
        let k = 1.0 - cs;
        let diag = |v: f64| match v.abs() {
            0.0 => cs,
            1.0 => 1.0,
            _ => v * v * k + cs,
        };
        Matrix4 {
            m: [
                [diag(x), x * y * k - z * sn, x * z * k + y * sn, 0.0],
                [x * y * k + z * sn, diag(y), y * z * k - x * sn, 0.0],
                [x * z * k - y * sn, y * z * k + x * sn, diag(z), 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    /// 2 次元の 6 項（m00・m10・m01・m11・m03・m13）。w の行と z の列は捨てる。
    pub(crate) fn flatten(&self) -> Transform {
        Transform {
            a: self.at(0, 0),
            b: self.at(1, 0),
            c: self.at(0, 1),
            d: self.at(1, 1),
            e: self.at(0, 3),
            f: self.at(1, 3),
        }
    }

    /// 原点 (ox, oy, oz) のまわりに掛けた `T(o) × self × T(−o)`。
    pub(crate) fn about(&self, ox: f64, oy: f64, oz: f64) -> Matrix4 {
        Matrix4::translate(ox, oy, oz).then(self).then(&Matrix4::translate(-ox, -oy, -oz))
    }

    /// 2 次元の変形と同じか（z と w に効く成分がない）。
    pub(crate) fn is_2d(&self) -> bool {
        self.at(0, 2) == 0.0
            && self.at(1, 2) == 0.0
            && self.at(2, 0) == 0.0
            && self.at(2, 1) == 0.0
            && self.at(2, 2) == 1.0
            && self.at(2, 3) == 0.0
            && self.at(3, 0) == 0.0
            && self.at(3, 1) == 0.0
            && self.at(3, 2) == 0.0
            && self.at(3, 3) == 1.0
    }

    pub(crate) fn finite(&self) -> bool {
        self.m.iter().all(|r| r.iter().all(|v| v.is_finite()))
    }
}

/// 2 × 2 の行列 `[a b; c d]` の最大の特異値（`√((q + √(q² − 4Δ²)) / 2)`。q は成分の 2 乗の和、Δ は行列式）。有限で
/// なければ ∞。
pub(crate) fn max_singular(a: f64, b: f64, c: f64, d: f64) -> f64 {
    // 最大の成分の大きさで割ってから求める（2 乗があふれない。単位の 1 回目のレビュー）
    let m = math::max(math::max(a.abs(), b.abs()), math::max(c.abs(), d.abs()));
    if !m.is_finite() {
        return f64::INFINITY;
    }
    if m == 0.0 {
        return 0.0;
    }
    let (a, b, c, d) = (a / m, b / m, c / m, d / m);
    let q = a * a + b * b + c * c + d * d;
    let det = a * d - b * c;
    let disc = q * q - 4.0 * det * det;
    let v = (q + math::max(disc, 0.0).sqrt()) / 2.0;
    let s = math::max(v, 0.0).sqrt() * m;
    if s.is_finite() { s } else { f64::INFINITY }
}

/// 点（ユーザー単位か描く座標系）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

impl Plain for Point {}

impl Point {
    pub(crate) const fn new(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    pub(crate) fn finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// 軸に沿った矩形（`x0 ≤ x1`・`y0 ≤ y1`。空の矩形は [`Rect::EMPTY`]）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x0: f64,
    pub(crate) y0: f64,
    pub(crate) x1: f64,
    pub(crate) y1: f64,
}

impl Plain for Rect {}

impl Rect {
    /// 何も含まない矩形（点を足すと、その点だけの矩形になる）。
    pub(crate) const EMPTY: Rect =
        Rect { x0: f64::INFINITY, y0: f64::INFINITY, x1: f64::NEG_INFINITY, y1: f64::NEG_INFINITY };

    pub(crate) fn is_empty(&self) -> bool {
        !(self.x0 <= self.x1 && self.y0 <= self.y1)
    }

    /// 点を含むように広げる。
    pub(crate) fn add(&mut self, p: Point) {
        self.x0 = math::min(self.x0, p.x);
        self.y0 = math::min(self.y0, p.y);
        self.x1 = math::max(self.x1, p.x);
        self.y1 = math::max(self.y1, p.y);
    }

    /// 2 つを含む矩形。
    pub(crate) fn union(&self, o: &Rect) -> Rect {
        if o.is_empty() {
            return *self;
        }
        if self.is_empty() {
            return *o;
        }
        Rect {
            x0: math::min(self.x0, o.x0),
            y0: math::min(self.y0, o.y0),
            x1: math::max(self.x1, o.x1),
            y1: math::max(self.y1, o.y1),
        }
    }

    /// 四隅を写した矩形を含む矩形。
    pub(crate) fn transformed(&self, t: &Transform) -> Rect {
        if self.is_empty() {
            return Rect::EMPTY;
        }
        let mut r = Rect::EMPTY;
        for p in [
            Point::new(self.x0, self.y0),
            Point::new(self.x1, self.y0),
            Point::new(self.x1, self.y1),
            Point::new(self.x0, self.y1),
        ] {
            r.add(t.apply(p));
        }
        r
    }
}

/// パスの命令。
pub(crate) const MOVE: u8 = 0;
pub(crate) const LINE: u8 = 1;
pub(crate) const QUAD: u8 = 2;
pub(crate) const CUBIC: u8 = 3;
pub(crate) const ARC: u8 = 4;
pub(crate) const CLOSE: u8 = 5;
/// `Z` のあとに `M` 以外の命令が来たときに読む段が足す、部分パスの始めの点への暗黙の移動（描くときは [`MOVE`] と同じ。
/// marker の頂点にしない。明示の M と見分ける。C5 の 2 回目のレビュー）。
pub(crate) const MOVE_IMPLICIT: u8 = 6;

/// 命令が持つ座標（`f64`）の数。知らない命令は 0。
pub(crate) const fn coords_of(verb: u8) -> usize {
    match verb {
        MOVE | LINE | MOVE_IMPLICIT => 2,
        QUAD => 4,
        CUBIC => 6,
        ARC => 10,
        _ => 0,
    }
}

/// 楕円の弧（中心の形）。点は `c + M · (cos θ, sin θ)`（`M = [m0 m1; m2 m3]`）、θ は `theta1` から `theta1 + dtheta` まで。
/// 終わりの点は `end`（書いたとおりの点。計算した点でない）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArcSeg {
    pub(crate) c: Point,
    pub(crate) m: [f64; 4],
    pub(crate) theta1: f64,
    pub(crate) dtheta: f64,
    pub(crate) end: Point,
}

impl ArcSeg {
    /// 角 θ の点（中心からじかに求める。中心が遠いと桁が落ちるので、弧の上の点は [`ArcSeg::at_from`] で求める）。
    pub(crate) fn at(&self, theta: f64) -> Point {
        let (s, co) = (math::sin(theta), math::cos(theta));
        let [m0, m1, m2, m3] = self.m;
        Point::new(self.c.x + m0 * co + m1 * s, self.c.y + m2 * co + m3 * s)
    }

    /// 角 θ の点を、始めの点 `from`（角 `theta1` の点）からの差で求める（和積の形：`cos θ − cos θ1 = −2 sin((θ+θ1)/2)
    /// sin((θ−θ1)/2)`・`sin θ − sin θ1 = 2 cos((θ+θ1)/2) sin((θ−θ1)/2)`。半径が座標より桁違いに大きくても桁が落ちない。
    /// 単位 1 の 2 回目のレビュー）。
    pub(crate) fn at_from(&self, from: Point, theta: f64) -> Point {
        self.at_offset(from, theta - self.theta1)
    }

    /// [`ArcSeg::at_from`] を、始めの角からの差 `d` で（掃く角が θ1 の ulp より小さい弧でも、点が始めと終わりの間に並ぶ。
    /// 平坦化はこちらを使う。単位 4 の 2 回目のレビュー）。
    pub(crate) fn at_offset(&self, from: Point, d: f64) -> Point {
        let h = d / 2.0;
        let mid = self.theta1 + h;
        let sh = math::sin(h);
        let (dc, ds) = (-2.0 * math::sin(mid) * sh, 2.0 * math::cos(mid) * sh);
        let [m0, m1, m2, m3] = self.m;
        Point::new(from.x + (m0 * dc + m1 * ds), from.y + (m2 * dc + m3 * ds))
    }

    /// 変形した弧（楕円の弧は変形の下でも楕円の弧）。
    pub(crate) fn transformed(&self, t: &Transform) -> ArcSeg {
        let [m0, m1, m2, m3] = self.m;
        ArcSeg {
            c: t.apply(self.c),
            m: [t.a * m0 + t.c * m2, t.a * m1 + t.c * m3, t.b * m0 + t.d * m2, t.b * m1 + t.d * m3],
            theta1: self.theta1,
            dtheta: self.dtheta,
            end: t.apply(self.end),
        }
    }

    /// 楕円の最大の半径（行列の最大の特異値）。
    pub(crate) fn max_radius(&self) -> f64 {
        let [m0, m1, m2, m3] = self.m;
        max_singular(m0, m1, m2, m3)
    }

    fn to_coords(self) -> [f64; 10] {
        let [m0, m1, m2, m3] = self.m;
        [self.c.x, self.c.y, m0, m1, m2, m3, self.theta1, self.dtheta, self.end.x, self.end.y]
    }

    fn from_coords(c: &[f64]) -> ArcSeg {
        let g = |i: usize| c.get(i).copied().unwrap_or(0.0);
        ArcSeg {
            c: Point::new(g(0), g(1)),
            m: [g(2), g(3), g(4), g(5)],
            theta1: g(6),
            dtheta: g(7),
            end: Point::new(g(8), g(9)),
        }
    }
}

/// パスの区間（始めの点つき）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PathSeg {
    /// 部分パスの始まり
    Move(Point),
    Line(Point, Point),
    Quad(Point, Point, Point),
    Cubic(Point, Point, Point, Point),
    /// 始めの点と弧
    ArcTo(Point, ArcSeg),
    /// 今の点から部分パスの始めの点へ閉じる
    Close(Point, Point),
}

/// 置き場の中のパスを読む口（命令と座標の並び）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct PathRef<'a> {
    pub(crate) verbs: &'a [u8],
    pub(crate) coords: &'a [f64],
}

impl<'a> PathRef<'a> {
    pub(crate) const EMPTY: PathRef<'static> = PathRef { verbs: &[], coords: &[] };

    pub(crate) fn segments(&self) -> Segments<'a> {
        Segments { path: *self, verb: 0, coord: 0, cur: Point::new(0.0, 0.0), start: Point::new(0.0, 0.0) }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    /// `k` 番目の命令（[`PathRef::segments`] の `k` 番目の区間）が暗黙の移動か（[`MOVE_IMPLICIT`]）。
    pub(crate) fn implicit_move(&self, k: usize) -> bool {
        self.verbs.get(k) == Some(&MOVE_IMPLICIT)
    }
}

/// [`PathRef::segments`] の歩き。
pub(crate) struct Segments<'a> {
    path: PathRef<'a>,
    verb: usize,
    coord: usize,
    cur: Point,
    start: Point,
}

impl<'a> Segments<'a> {
    /// 今の所から先を読む別の歩き（この歩きは進めない）。
    pub(crate) fn ahead(&self) -> Segments<'a> {
        Segments { path: self.path, verb: self.verb, coord: self.coord, cur: self.cur, start: self.start }
    }
}

impl Iterator for Segments<'_> {
    type Item = PathSeg;

    fn next(&mut self) -> Option<PathSeg> {
        let &v = self.path.verbs.get(self.verb)?;
        self.verb = self.verb.saturating_add(1);
        let n = coords_of(v);
        let at = self.coord;
        self.coord = self.coord.saturating_add(n);
        let c = self.path.coords.get(at..self.coord).unwrap_or(&[]);
        let p =
            |i: usize| Point::new(c.get(i).copied().unwrap_or(0.0), c.get(i.saturating_add(1)).copied().unwrap_or(0.0));
        let from = self.cur;
        let seg = match v {
            MOVE | MOVE_IMPLICIT => {
                self.start = p(0);
                PathSeg::Move(p(0))
            }
            LINE => PathSeg::Line(from, p(0)),
            QUAD => PathSeg::Quad(from, p(0), p(2)),
            CUBIC => PathSeg::Cubic(from, p(0), p(2), p(4)),
            ARC => PathSeg::ArcTo(from, ArcSeg::from_coords(c)),
            _ => PathSeg::Close(from, self.start),
        };
        self.cur = match seg {
            PathSeg::Move(q) | PathSeg::Line(_, q) | PathSeg::Quad(_, _, q) | PathSeg::Cubic(_, _, _, q) => q,
            PathSeg::ArcTo(_, a) => a.end,
            PathSeg::Close(_, s) => s,
        };
        Some(seg)
    }
}

/// パスを置き場に書く口（命令と座標の並びの後ろに足す）。今の点と部分パスの始めの点を持つ。
pub(crate) struct PathWriter<'v, 'b> {
    pub(crate) verbs: &'v mut MVec<'b, u8>,
    pub(crate) coords: &'v mut MVec<'b, f64>,
    cur: Point,
    start: Point,
    /// 部分パスが始まっているか（MOVE を書いたか）
    open: bool,
    /// 書かずに読むだけか（CSS の `d` の値を確かめる。[`PathWriter::dry`]）
    dry: bool,
}

impl<'v, 'b> PathWriter<'v, 'b> {
    pub(crate) fn new(verbs: &'v mut MVec<'b, u8>, coords: &'v mut MVec<'b, f64>) -> PathWriter<'v, 'b> {
        PathWriter { verbs, coords, cur: Point::new(0.0, 0.0), start: Point::new(0.0, 0.0), open: false, dry: false }
    }

    /// 命令と座標を書かない口（読めるかだけを確かめる。`verbs`・`coords` は空のまま）。
    pub(crate) fn dry(verbs: &'v mut MVec<'b, u8>, coords: &'v mut MVec<'b, f64>) -> PathWriter<'v, 'b> {
        PathWriter { dry: true, ..PathWriter::new(verbs, coords) }
    }

    pub(crate) fn current(&self) -> Point {
        self.cur
    }

    pub(crate) fn subpath_start(&self) -> Point {
        self.start
    }

    fn put(&mut self, verb: u8, c: &[f64]) -> Result<(), Error> {
        if self.dry {
            return Ok(());
        }
        self.verbs.push(verb)?;
        self.coords.append_slice(c)
    }

    pub(crate) fn move_to(&mut self, p: Point) -> Result<(), Error> {
        self.put(MOVE, &[p.x, p.y])?;
        self.cur = p;
        self.start = p;
        self.open = true;
        Ok(())
    }

    /// `Z` のあとの暗黙の移動（部分パスの始めの点へ。[`MOVE_IMPLICIT`]）。
    pub(crate) fn move_implicit(&mut self) -> Result<(), Error> {
        let p = self.start;
        self.put(MOVE_IMPLICIT, &[p.x, p.y])?;
        self.cur = p;
        self.open = true;
        Ok(())
    }

    pub(crate) fn line_to(&mut self, p: Point) -> Result<(), Error> {
        self.put(LINE, &[p.x, p.y])?;
        self.cur = p;
        Ok(())
    }

    pub(crate) fn quad_to(&mut self, c: Point, p: Point) -> Result<(), Error> {
        self.put(QUAD, &[c.x, c.y, p.x, p.y])?;
        self.cur = p;
        Ok(())
    }

    pub(crate) fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) -> Result<(), Error> {
        self.put(CUBIC, &[c1.x, c1.y, c2.x, c2.y, p.x, p.y])?;
        self.cur = p;
        Ok(())
    }

    /// 中心の形の弧を足す。
    pub(crate) fn arc(&mut self, a: ArcSeg) -> Result<(), Error> {
        self.put(ARC, &a.to_coords())?;
        self.cur = a.end;
        Ok(())
    }

    /// 端点の形の弧（SVG のパスの `A`。`phi` は x 軸の回転の度）を足す。始めと終わりが同じなら長さ 0 の線、半径の片方が
    /// 0 か、計算が有限でなければ線にする（SVG 1.1 付録 F.6.2・F.6.5・F.6.6）。
    pub(crate) fn arc_to(
        &mut self,
        rx: f64,
        ry: f64,
        phi: f64,
        large: bool,
        sweep: bool,
        p: Point,
    ) -> Result<(), Error> {
        match endpoint_to_center(self.cur, rx, ry, phi, large, sweep, p) {
            ArcKind::Line => self.line_to(p),
            ArcKind::Curve(a) => self.arc(a),
        }
    }

    pub(crate) fn close(&mut self) -> Result<(), Error> {
        self.put(CLOSE, &[])?;
        self.cur = self.start;
        Ok(())
    }

    /// 部分パスが始まっているか。
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}

/// 端点の形の弧を直した結果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ArcKind {
    /// 線にする
    Line,
    Curve(ArcSeg),
}

/// SVG 1.1 付録 F.6.5（端点の形から中心の形へ）と F.6.6（半径を広げる）。始めと終わりが同じなら長さ 0 の線（resvg・Chrome と
/// 同じ。ADR-92 (2)）。半径で割った形（`xn = x1'/rx`・`yn = y1'/ry`・`s = |(xn, yn)|`）で求めるので、半径の 2 乗を作らない：
/// `s > 1` なら半径を `s` 倍に広げて中心は真ん中、そうでなければ `coef = ±√(1/s² − 1)`。有限でなければ線にする。
pub(crate) fn endpoint_to_center(
    p1: Point,
    rx: f64,
    ry: f64,
    phi_deg: f64,
    large: bool,
    sweep: bool,
    p2: Point,
) -> ArcKind {
    if p1 == p2 {
        return ArcKind::Line;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 {
        return ArcKind::Line;
    }
    let phi = math::rem_euclid(phi_deg, 360.0) * math::DEG_TO_RAD;
    let (sp, cp) = (math::sin(phi), math::cos(phi));
    // 中点の差を回した座標（F.6.5.1。差は半分にしてから）
    let dx = p1.x / 2.0 - p2.x / 2.0;
    let dy = p1.y / 2.0 - p2.y / 2.0;
    let x1 = cp * dx + sp * dy;
    let y1 = -sp * dx + cp * dy;
    let (mut xn, mut yn) = (x1 / rx, y1 / ry);
    let s = math::hypot(xn, yn);
    let mut coef = 0.0;
    if s > 1.0 {
        // 半径が足りない：広げて中心は真ん中（F.6.6.2）
        rx *= s;
        ry *= s;
        xn /= s;
        yn /= s;
    } else if s > 0.0 {
        coef = math::max(1.0 / (s * s) - 1.0, 0.0).sqrt();
        if large == sweep {
            coef = -coef;
        }
    }
    // 中心（F.6.5.2・F.6.5.3）
    let cx1 = coef * rx * yn;
    let cy1 = -coef * ry * xn;
    let cx = cp * cx1 - sp * cy1 + (p1.x / 2.0 + p2.x / 2.0);
    let cy = sp * cx1 + cp * cy1 + (p1.y / 2.0 + p2.y / 2.0);
    // 角（F.6.5.5・F.6.5.6。半径で割った形）
    let ux = xn - coef * yn;
    let uy = yn + coef * xn;
    let vx = -xn - coef * yn;
    let vy = -yn + coef * xn;
    let theta1 = math::atan2(uy, ux);
    let mut dtheta = math::atan2(ux * vy - uy * vx, ux * vx + uy * vy);
    let tau = 2.0 * core::f64::consts::PI;
    if !sweep && dtheta > 0.0 {
        dtheta -= tau;
    } else if sweep && dtheta < 0.0 {
        dtheta += tau;
    }
    let a = ArcSeg { c: Point::new(cx, cy), m: [cp * rx, -sp * ry, sp * rx, cp * ry], theta1, dtheta, end: p2 };
    let ok =
        a.c.finite() && a.m.iter().all(|v| v.is_finite()) && theta1.is_finite() && dtheta.is_finite() && dtheta != 0.0;
    if ok { ArcKind::Curve(a) } else { ArcKind::Line }
}

/// 中心 `c`・半径 `rx`・`ry`（軸に沿う）の、角 `from` から `to` まで（ラジアン。`to > from` で時計回り＝y が下向きの座標で
/// 正の向き）の弧。終わりの点は `end`。
fn axis_arc(c: Point, rx: f64, ry: f64, from: f64, to: f64, end: Point) -> ArcSeg {
    ArcSeg { c, m: [rx, 0.0, 0.0, ry], theta1: from, dtheta: to - from, end }
}

/// 4 分の 1 の角（ラジアン）。
const QUARTER: f64 = core::f64::consts::FRAC_PI_2;

/// `rect` の同じ形のパス（SVG 2 §10.2）。`rx`・`ry` は解いて半分に切り詰めたもの（0 なら角は直角）。大きさが 0 以下なら
/// 何も書かない（呼び手が描かないと決める）。
pub(crate) fn rect(
    w: &mut PathWriter<'_, '_>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rx: f64,
    ry: f64,
) -> Result<(), Error> {
    let (x1, y1) = (x + width, y + height);
    // 大きさが 0 以下か、足すとあふれるなら書かない（NaN・±∞ を値に入れない）
    if !(width > 0.0 && height > 0.0 && x1.is_finite() && y1.is_finite() && x.is_finite() && y.is_finite()) {
        return Ok(());
    }
    if rx <= 0.0 || ry <= 0.0 {
        w.move_to(Point::new(x, y))?;
        w.line_to(Point::new(x1, y))?;
        w.line_to(Point::new(x1, y1))?;
        w.line_to(Point::new(x, y1))?;
        return w.close();
    }
    // 丸みの境の x と y。半分まで丸めた矩形で、辺が丸めの誤差の分だけ逆に戻らないようにする（戻ると、始めの点で始まる
    // 破線の端が逆を向く。ADR-262）
    let (xa, ya) = (x + rx, y + ry);
    let (xb, yb) = (math::max(xa, x1 - rx), math::max(ya, y1 - ry));
    w.move_to(Point::new(xa, y))?;
    w.line_to(Point::new(xb, y))?;
    w.arc(axis_arc(Point::new(xb, ya), rx, ry, -QUARTER, 0.0, Point::new(x1, ya)))?;
    w.line_to(Point::new(x1, yb))?;
    w.arc(axis_arc(Point::new(xb, yb), rx, ry, 0.0, QUARTER, Point::new(xb, y1)))?;
    w.line_to(Point::new(xa, y1))?;
    w.arc(axis_arc(Point::new(xa, yb), rx, ry, QUARTER, 2.0 * QUARTER, Point::new(x, yb)))?;
    w.line_to(Point::new(x, ya))?;
    w.arc(axis_arc(Point::new(xa, ya), rx, ry, 2.0 * QUARTER, 3.0 * QUARTER, Point::new(xa, y)))?;
    w.close()
}

/// 角ごとの丸み（`radii` は横の半径 4 つと縦の半径 4 つ。左上・右上・右下・左下。CSS の border-radius の縮めは呼び手が
/// 済ませたもの）の矩形のパス（左上の丸みの終わりから時計回り。CSS の基本の形の `inset()` など。ADR-130）。大きさが 0 以下か
/// 有限でなければ何も書かない。半径のどちらかが 0 の角は直角。
pub(crate) fn round_rect(
    w: &mut PathWriter<'_, '_>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radii: [f64; 8],
) -> Result<(), Error> {
    let (x1, y1) = (x + width, y + height);
    if !(width > 0.0 && height > 0.0 && x1.is_finite() && y1.is_finite() && x.is_finite() && y.is_finite()) {
        return Ok(());
    }
    let [a, b, c, d, e, f, g, h] = radii;
    // 角ごとの (横, 縦)。どちらかが 0 以下なら直角
    let corner =
        |rx: f64, ry: f64| if rx > 0.0 && ry > 0.0 && rx.is_finite() && ry.is_finite() { (rx, ry) } else { (0.0, 0.0) };
    let (tl, tr, br, bl) = (corner(a, e), corner(b, f), corner(c, g), corner(d, h));
    w.move_to(Point::new(x + tl.0, y))?;
    w.line_to(Point::new(x1 - tr.0, y))?;
    if tr.0 > 0.0 {
        w.arc(axis_arc(Point::new(x1 - tr.0, y + tr.1), tr.0, tr.1, -QUARTER, 0.0, Point::new(x1, y + tr.1)))?;
    }
    w.line_to(Point::new(x1, y1 - br.1))?;
    if br.0 > 0.0 {
        w.arc(axis_arc(Point::new(x1 - br.0, y1 - br.1), br.0, br.1, 0.0, QUARTER, Point::new(x1 - br.0, y1)))?;
    }
    w.line_to(Point::new(x + bl.0, y1))?;
    if bl.0 > 0.0 {
        w.arc(axis_arc(Point::new(x + bl.0, y1 - bl.1), bl.0, bl.1, QUARTER, 2.0 * QUARTER, Point::new(x, y1 - bl.1)))?;
    }
    w.line_to(Point::new(x, y + tl.1))?;
    if tl.0 > 0.0 {
        w.arc(axis_arc(
            Point::new(x + tl.0, y + tl.1),
            tl.0,
            tl.1,
            2.0 * QUARTER,
            3.0 * QUARTER,
            Point::new(x + tl.0, y),
        ))?;
    }
    w.close()
}

/// `circle`・`ellipse` の同じ形のパス（SVG 2 §10.4・§10.5：`(cx + rx, cy)` から時計回りに 4 つの弧）。半径が 0 以下なら
/// 何も書かない。
pub(crate) fn ellipse(w: &mut PathWriter<'_, '_>, cx: f64, cy: f64, rx: f64, ry: f64) -> Result<(), Error> {
    let ext = [cx + rx, cx - rx, cy + ry, cy - ry];
    if !(rx > 0.0 && ry > 0.0 && ext.iter().all(|v| v.is_finite())) {
        return Ok(());
    }
    let c = Point::new(cx, cy);
    w.move_to(Point::new(cx + rx, cy))?;
    w.arc(axis_arc(c, rx, ry, 0.0, QUARTER, Point::new(cx, cy + ry)))?;
    w.arc(axis_arc(c, rx, ry, QUARTER, 2.0 * QUARTER, Point::new(cx - rx, cy)))?;
    w.arc(axis_arc(c, rx, ry, 2.0 * QUARTER, 3.0 * QUARTER, Point::new(cx, cy - ry)))?;
    w.arc(axis_arc(c, rx, ry, 3.0 * QUARTER, 4.0 * QUARTER, Point::new(cx + rx, cy)))?;
    w.close()
}

/// 区間の始めと終わりの接線の向き（長さ 0 の向きは使わない：3 次曲線は次の制御点へ。なければ None）。
pub(crate) fn seg_tangents(seg: &PathSeg) -> Option<(Point, Point)> {
    let d = |a: Point, b: Point| Point::new(b.x - a.x, b.y - a.y);
    let first_nonzero = |v: &[Point]| v.iter().copied().find(|p| p.x != 0.0 || p.y != 0.0);
    match *seg {
        PathSeg::Move(_) => None,
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => {
            let v = d(a, b);
            (v.x != 0.0 || v.y != 0.0).then_some((v, v))
        }
        PathSeg::Quad(a, b, e) => Some((first_nonzero(&[d(a, b), d(a, e)])?, first_nonzero(&[d(b, e), d(a, e)])?)),
        PathSeg::Cubic(a, b, c, e) => {
            Some((first_nonzero(&[d(a, b), d(a, c), d(a, e)])?, first_nonzero(&[d(c, e), d(b, e), d(a, e)])?))
        }
        PathSeg::ArcTo(_, arc) => {
            let [m0, m1, m2, m3] = arc.m;
            let sign = if arc.dtheta < 0.0 { -1.0 } else { 1.0 };
            let tan = |th: f64| {
                let (sn, cs) = (math::sin(th), math::cos(th));
                Point::new(sign * (-m0 * sn + m1 * cs), sign * (-m2 * sn + m3 * cs))
            };
            let (t0, t1) = (tan(arc.theta1), tan(arc.theta1 + arc.dtheta));
            let ok = |v: Point| v.x.is_finite() && v.y.is_finite() && (v.x != 0.0 || v.y != 0.0);
            (ok(t0) && ok(t1)).then_some((t0, t1))
        }
    }
}

/// 曲線が線として描くほど平らなら、その弦の向き（写し `t` のあと）。平らなのは、制御点の弦からの離れが、2 次は弦の長さの
/// √5e-6 倍（0.22%）、3 次は √1e-5 倍（0.32%）まで（写し `t` のあとの座標で。境は Chrome 159 の出力から。ADR-262）。こういう
/// 曲線の端は、接線でなく弦の向き。
pub(crate) fn line_like(seg: &PathSeg, t: &Transform) -> Option<Point> {
    let (a, e, controls, most) = match *seg {
        PathSeg::Quad(a, b, e) => (a, e, [b, b], 5e-6),
        PathSeg::Cubic(a, b, c, e) => (a, e, [b, c], 1e-5),
        _ => return None,
    };
    let u = t.apply_vec(Point::new(e.x - a.x, e.y - a.y));
    let len2 = u.x * u.x + u.y * u.y;
    let near = |c: Point| {
        let v = t.apply_vec(Point::new(c.x - a.x, c.y - a.y));
        let cross = v.x * u.y - v.y * u.x;
        cross * cross <= most * len2 * len2
    };
    controls.into_iter().all(near).then_some(u)
}

/// 2 つの向きが同じか（1 − cos θ ≤ 2⁻¹²、なす角がおよそ 1.27° 以下。曲線のつなぎ目の滑らかさ。Skia が継ぎ目を作らない
/// 「ほぼまっすぐ」と同じ。小数を丸めて書いた曲線のつなぎ目の 0.1〜1° のずれを滑らかとみなす。ADR-101）。
pub(crate) fn same_direction(u: Point, v: Point) -> bool {
    let dot = u.x * v.x + u.y * v.y;
    let lens = math::hypot(u.x, u.y) * math::hypot(v.x, v.y);
    dot > 0.0 && lens.is_finite() && lens > 0.0 && dot >= lens * (1.0 - 1.0 / 4096.0)
}

/// `line` の同じ形のパス。
pub(crate) fn line(w: &mut PathWriter<'_, '_>, p1: Point, p2: Point) -> Result<(), Error> {
    w.move_to(p1)?;
    w.line_to(p2)
}

/// 弧の外接矩形の丸めの余白の係数（2⁻⁴⁴）。
const ARC_PAD: f64 = 1.0 / 17_592_186_044_416.0;

/// 区間の厳密な外接矩形を `r` に足す（始めの点を含む。曲線は導関数の 0 の所、弧は軸に沿う向きの角）。
pub(crate) fn add_bounds(r: &mut Rect, seg: &PathSeg) {
    match *seg {
        PathSeg::Move(p) => r.add(p),
        PathSeg::Line(a, b) | PathSeg::Close(a, b) => {
            r.add(a);
            r.add(b);
        }
        PathSeg::Quad(p0, p1, p2) => {
            r.add(p0);
            r.add(p2);
            for t in [quad_extremum(p0.x, p1.x, p2.x), quad_extremum(p0.y, p1.y, p2.y)].into_iter().flatten() {
                r.add(quad_at(p0, p1, p2, t));
            }
        }
        PathSeg::Cubic(p0, p1, p2, p3) => {
            r.add(p0);
            r.add(p3);
            for axis in [(p0.x, p1.x, p2.x, p3.x), (p0.y, p1.y, p2.y, p3.y)] {
                for t in cubic_extrema(axis.0, axis.1, axis.2, axis.3).into_iter().flatten() {
                    r.add(cubic_at(p0, p1, p2, p3, t));
                }
            }
        }
        PathSeg::ArcTo(p, a) => {
            let mut ar = Rect::EMPTY;
            ar.add(p);
            ar.add(a.end);
            let [m0, m1, m2, m3] = a.m;
            // x = cx + m0 cos θ + m1 sin θ の極は θ = atan2(m1, m0)（と + π）。y も同じ
            for base in [math::atan2(m1, m0), math::atan2(m3, m2)] {
                for k in [0.0, core::f64::consts::PI] {
                    if let Some(th) = angle_in_sweep(base + k, a.theta1, a.dtheta) {
                        let q = a.at_from(p, th);
                        if q.finite() {
                            ar.add(q);
                        }
                    }
                }
            }
            // 角の丸め（±π/2 の近くで 10⁻¹⁶ ほど）は、掃く角がそれに近いほど細い弧で、平坦化の点の位置を動かす（細長い
            // 楕円の小さな弧で、点の動く量の 0.1% ほど）。その上限 Σ|m| × |Δθ| × 2⁻⁴⁴ が座標に比べて意味のある大きさの
            // ときだけ広げる（ふつうの弧の外接矩形と、中身で決まる大きさは変えない。ファズの path が見つけた）
            // 掃く角が極の角を見分けられないほど小さい（10⁻⁹ 未満）と、極を入れられないので、弦からの膨らみの上限
            // Σ|m| × Δθ² / 4 も足す（単位 4 の 2 回目のレビュー）
            let norm = m0.abs() + m1.abs() + m2.abs() + m3.abs();
            let dt = a.dtheta.abs();
            let bulge = if dt < 1e-9 { norm * dt * dt / 4.0 } else { 0.0 };
            let pad = norm * dt * ARC_PAD + bulge;
            let scale = 1.0 + math::max(math::max(ar.x0.abs(), ar.x1.abs()), math::max(ar.y0.abs(), ar.y1.abs()));
            if pad.is_finite() && pad > 1e-9 * scale && !ar.is_empty() {
                ar = Rect { x0: ar.x0 - pad, y0: ar.y0 - pad, x1: ar.x1 + pad, y1: ar.y1 + pad };
            }
            *r = r.union(&ar);
        }
    }
}

/// 角 `th` を、`from` から `from + sweep` の間に入る同じ向きの角に直す（入らなければ None。端は含めない）。
pub(crate) fn angle_in_sweep(th: f64, from: f64, sweep: f64) -> Option<f64> {
    let tau = 2.0 * core::f64::consts::PI;
    let (lo, hi) = if sweep >= 0.0 { (from, from + sweep) } else { (from + sweep, from) };
    // lo 以上の最小の同じ向きの角
    let k = ((lo - th) / tau).ceil();
    let cand = th + k * tau;
    (cand > lo && cand < hi).then_some(cand)
}

/// 2 次曲線の 1 つの軸の極の t（0 と 1 の間にあれば）。
pub(crate) fn quad_extremum(a: f64, b: f64, c: f64) -> Option<f64> {
    let den = a - 2.0 * b + c;
    if den == 0.0 {
        return None;
    }
    let t = (a - b) / den;
    (t > 0.0 && t < 1.0).then_some(t)
}

/// 3 次曲線の 1 つの軸の極の t（0 と 1 の間のもの、多くて 2 つ）。導関数 3[(b−a)(1−t)² + 2(c−b)(1−t)t + (d−c)t²] の根。
pub(crate) fn cubic_extrema(a: f64, b: f64, c: f64, d: f64) -> [Option<f64>; 2] {
    // 差の大きさの最大で割ってから解く（2 乗があふれない）
    let (p, q, r) = (b / 2.0 - a / 2.0, c / 2.0 - b / 2.0, d / 2.0 - c / 2.0);
    let m = math::max(math::max(p.abs(), q.abs()), r.abs());
    if !(m > 0.0 && m.is_finite()) {
        return [None, None];
    }
    let (p, q, r) = (p / m, q / m, r / m);
    // p − 2qt + ... を t の 2 次式に：(p − 2q + r) t² + 2(q − p) t + p
    let qa = p - 2.0 * q + r;
    let qb = 2.0 * (q - p);
    let qc = p;
    let inside = |t: f64| (t.is_finite() && t > 0.0 && t < 1.0).then_some(t);
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return [None, None];
    }
    // 桁の落ちない根の公式（`k = −(b + sign(b)√D) / 2`、根は `k / a` と `c / k`。ほぼ 2 次の 3 次曲線で a が小さくても
    // 極を落とさない。単位 1 の 3 回目のレビュー）
    let k = -(qb + if qb < 0.0 { -disc.sqrt() } else { disc.sqrt() }) / 2.0;
    if k == 0.0 {
        // b = 0 かつ D = 0（a c = 0）：根は 0（区間の外）
        return [None, None];
    }
    let r1 = if qa == 0.0 { None } else { inside(k / qa) };
    [r1, inside(qc / k)]
}

/// 2 次曲線の t の点。
pub(crate) fn quad_at(p0: Point, p1: Point, p2: Point, t: f64) -> Point {
    let u = 1.0 - t;
    let (a, b, c) = (u * u, 2.0 * u * t, t * t);
    Point::new(a * p0.x + b * p1.x + c * p2.x, a * p0.y + b * p1.y + c * p2.y)
}

/// 3 次曲線の t の点。
pub(crate) fn cubic_at(p0: Point, p1: Point, p2: Point, p3: Point, t: f64) -> Point {
    let u = 1.0 - t;
    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    Point::new(a * p0.x + b * p1.x + c * p2.x + d * p3.x, a * p0.y + b * p1.y + c * p2.y + d * p3.y)
}

/// パス全体の厳密な外接矩形（区間を変形 `t` で写してから求める）。
pub(crate) fn bounds(path: PathRef<'_>, t: &Transform) -> Rect {
    let mut r = Rect::EMPTY;
    for seg in path.segments() {
        add_bounds(&mut r, &transform_seg(&seg, t));
    }
    r
}

/// 区間を写す。
pub(crate) fn transform_seg(seg: &PathSeg, t: &Transform) -> PathSeg {
    match *seg {
        PathSeg::Move(p) => PathSeg::Move(t.apply(p)),
        PathSeg::Line(a, b) => PathSeg::Line(t.apply(a), t.apply(b)),
        PathSeg::Quad(a, b, c) => PathSeg::Quad(t.apply(a), t.apply(b), t.apply(c)),
        PathSeg::Cubic(a, b, c, d) => PathSeg::Cubic(t.apply(a), t.apply(b), t.apply(c), t.apply(d)),
        PathSeg::ArcTo(p, a) => PathSeg::ArcTo(t.apply(p), a.transformed(t)),
        PathSeg::Close(a, b) => PathSeg::Close(t.apply(a), t.apply(b)),
    }
}

#[cfg(test)]
mod tests;
