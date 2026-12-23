//! `check-aat`：AAT の組版（M5 の単位 K。`text::aat`）の照らし。`fuzzing::aat_shape` を、手元の `hb-shape` と harfrust（どちらも出力だけを
//! 使い、コードは読まない）の両方と比べる。
//!
//! `check-aat [--fonts system|assets|none|<dir>] [--filter <書体のファイル名の一部>] [--texts N] [--sets N] [--random N] [--seed N] [--jobs N] [--out <file>]`
//!
//! - 書体：AAT の表を持つシステムの書体（`--fonts`。`assets` は、あとから落ちてくる書体の置き場 [`ASSETS`]）と、組み立て器の乱数の書体（`--random` 個。副表の形・旗・壊れた値の組み合わせ）
//! - 入力：決まった文と、書体が持つ字の乱数の並び（種つき）。前の段（正規化・記号と見えない字の扱い・字のまとまり・向き。単位 H）の
//!   かからない字だけ。既定の feature のほかに、カーニングなし・合字なし・小型の大文字と旧式の数字と、[`TAGS`] から乱数で選んだ
//!   `--sets` 個の組でも組む。書体に `ltag` があれば、その言語でも組む
//! - 見えない字の入力：書体の見えない字（Default_Ignorable。異体字の印を除く）を混ぜた並びも、字ごとのまとまりで組んだ hb-shape とだけ比べる
//!   （hb-shape は見えない字を空白の字形に替えるので、空白のない書体は除く）。乱数の書体では、絵文字・国旗・肌の色・半角の濁点と、`kerx` が
//!   あれば結合の記号も混ぜる
//! - 右から左の入力：右から左の字（ヘブライ文字・アラビア文字など）を持つ書体では、その字だけの並びと「字＋記号」の並びも、右から左に組んだ
//!   hb-shape とだけ比べる。Apple Color Emoji は、絵文字をヘブライ文字の区切りとして。乱数の書体では、ヘブライ文字に見えない字・絵文字などを混ぜた並び
//! - 向きが文字の種類の本来の向きと逆の入力：左から右の字を右から左に、右から左の字を左から右に組んだ hb-shape と比べる（`text::aat` の
//!   「使い方」の 0）。右から左の字を持つ書体と Apple Color Emoji では、ヘブライ文字の種類の「字のない区切り」（数字・国旗・約物・絵文字）も左から右に
//! - 記号の入力：結合の記号を持つ書体では、分解・合成・並べ替えのかからない「字＋記号」の並び（記号はときどき 2 つ以上続く）も、字ごとの
//!   まとまり（`--cluster-level=1`）で組んだ hb-shape とだけ比べる（`kerx` を当てない書体では、記号の位置は H の仕事なので、
//!   ほかの字形の位置だけ：[`drop_marks`]。書体の GDEF に記号の字形があれば、記号のない入力でも）
//! - `trak` だけの書体（SF など。`GSUB` がある）は、合字のない 1 字の並びで、大きさを変えて送りだけを見る
//! - 書体に OpenType の表もあるときは、AAT の表で組む分だけを比べる：置き換えは `morx` があるか、`GSUB` がないとき。位置は `kerx` があるか、
//!   `GPOS` がなく、`kern` が Apple の形か、ないとき
//! - 正は hb-shape（Chrome の組版。architecture.md §7.2 の K）。harfrust とだけ違うものは数を出す（どちらとも違うもの・hb-shape とだけ違うものは誤り）。
//!   ほかの単位の仕事による違いは、書体と種類ごとの [`KNOWN`] にあるものだけを許す。システムの書体の歩数切れと、集まりに入らない書体も
//!   誤り
//! - `kerx` があっても、`morx` がなく `GSUB` がある書体（ヒラギノ角ゴシック W8）は、OpenType の表で置き換えるので比べない（飛ばした数を出す）
//! - 途中でやめた（終わらない挿入）入力は比べられない。書体が 100 を超えるのに、その割合が [`STOPPED_MOST`] を超えたら
//!   誤り（少ない書体では数を出すだけ）。見えない字と右から左の入力を比べた数も出し、`--filter` で絞らず、書体が 30（右から左は 100）を
//!   超えるのに、1 つも比べていなければ誤り
//! - 乱数の書体は一時フォルダに書き、終われば消す。誤りの出たものは残して置き場を言う（途中で落としたときも残るので、手で消す）
//! - 歩数（1 つの区切りと、1 字あたり）とまとまりの長さの最大も出す（頭打ちの値を決めるため）
//!
//! `hb-shape` は UTF-8 のロケールで動かす（`LC_ALL=en_US.UTF-8`）。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use skrifa::raw::TableProvider as _;
use skrifa::{FontRef, GlyphId16, MetadataProvider as _, Tag};
use sumie::fuzzing::{
    AatInput, AatOutcome, Check, aat_bare, aat_hidden, aat_mark, aat_plain, aat_rtl, aat_shape, aat_tracking,
    aat_turns, font_face_info, unicode_describe, unicode_normalize,
};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::aat::{LANGS, OTHERS, RANDOM_GLYPHS, RTL, random, table_of};
use sumie_testkit::jsonl::Line;

use crate::inject::face_count;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};
use crate::shape_diff::{Engine, Face, Harfrust, HbShape, Input, Shaped, hb_shape};

/// 許す違い：書体のファイルと番号・種類・理由。違ってよいのは、GDEF の記号の字形の送りとずれだけ（[`marks_only`]）。
const KNOWN: &[(&str, &str, &str)] =
    &[("InaiMathi-MN.ttc#1", "送り", "結合の記号でない字の、記号の字形（GDEF）の送りを決めるのは H")];

/// 決まった文（書体が全部の字を持つときだけ使う）。
const SAMPLES: &[&str] = &[
    "AVATAR To Ty. We fly, office ffi fi ff",
    "\"Wo\" - 'Ta' 1/2 11:30 (r) ...",
    "fjord Qu LT f) L' Yo. P, ffl",
    "THE QUICK brown fox 0123456789",
];

/// どの書体でも試す feature の組。
const SETS: [Set; 4] = [&[], &[("kern", 0)], &[("liga", 0), ("clig", 0)], &[("smcp", 1), ("onum", 1)]];

/// AAT の設定に写る feature の名前（書体ごとに、ここから乱数で選んだ組でも組む）。
const TAGS: &str = "aalt afrc c2pc c2sc calt case clig cpsp cswh dlig expt frac fwid halt hist hkna hlig hngl hojo hwid ital jp04 jp78 jp83 jp90 liga lnum mgrk nlck onum ordn palt pcap pkna pnum pwid qwid rlig ruby sinf smcp smpl ss01 ss02 ss03 ss04 ss05 ss06 ss07 ss08 ss09 ss10 ss11 ss12 ss13 ss14 ss15 ss16 ss17 ss18 ss19 ss20 subs sups swsh titl tnam tnum trad twid unic valt vert vhal vkna vpal vrt2 vrtr zero";

/// 求める feature の組。
type Set = &'static [(&'static str, u32)];

/// 書体の表の、めずらしい所に当たる入力：書体のファイル・字・求める feature。当たった数を [`report`] が出す（ファイルか字がなければ減る）。
const CASES: &[(&str, &str, Set)] = &[
    // `kern` に、同じ対が 2 つずつある
    ("Hoefler Text.ttc", "w\u{fe60} y\u{fe60} v\u{fe60}", &[("smcp", 1)]),
    // `feat` の設定の並びが表の外
    ("Devanagari Sangam MN.ttc", "क्ष त्र ज्ञ श्र 123", &[("pnum", 1)]),
    ("Gujarati Sangam MN.ttc", "ક્ષ ત્ર જ્ઞ શ્ર 123", &[("pnum", 1)]),
    // `aalt` を 2 度・値が 16 ビットに入らない
    ("DevanagariMT.ttc", "क ख ग अ आ झ ण", &[("aalt", 1), ("aalt", 2)]),
    ("DevanagariMT.ttc", "क ख ग अ आ झ ण", &[("aalt", 1), ("aalt", 70_000)]),
    // 合字の部品の番号が、副表の外（後ろの副表の中身）を指す
    ("Thonburi.ttc", "\u{e2c}\u{e36}\u{e4c} \u{e2c}\u{e36}\u{e4d} \u{e2c}\u{e36}\u{e34}", &[]),
    // 「ำ」を、挿入の副表で 2 つに分ける
    ("Ayuthaya.ttf", AM, &[]),
    ("Krungthep.ttf", AM, &[]),
    ("Sathu.ttf", AM, &[]),
    ("Silom.ttf", AM, &[]),
];

/// タイ文字の「น้ำ กำ ปำ ทำ จำนำ」。
const AM: &str = "\u{e19}\u{e49}\u{e33} \u{e01}\u{e33} \u{e1b}\u{e33} \u{e17}\u{e33} \u{e08}\u{e33}\u{e19}\u{e33}";

/// 1 つの絵にまとまる絵文字の並び。
const FAMILIES: [&str; 5] = [
    "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
    "\u{1f467}\u{200d}\u{1f469}\u{200d}\u{1f468}",
    "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}",
    "\u{1f1ef}\u{1f1f5}",
    "\u{1f44d}\u{1f3fb}",
];

/// `trak` だけの書体で、字に付ける記号（分解も合成もしない組になる字は `n`）。
const MARK: char = '\u{308}';

/// `trak` に渡す大きさ。
const SIZE: f32 = 24.0;

/// `trak` だけの書体で見る大きさ（端数は、単精度でちょうど表せるもの）。
const SIZES: [f32; 16] = [1.0, 5.0, 6.5, 8.0, 9.0, 11.0, 12.0, 13.25, 17.0, 20.0, 23.0, 28.5, 40.0, 60.0, 96.0, 300.0];

/// macOS があとから落とす書体の置き場（この下の `*.asset/AssetData`）。Chrome も使う。
const ASSETS: &str = "/System/Library/AssetsV2";

/// 途中でやめて比べられない入力の割合の上限（%）。乱数の書体で約 0.1（挿した字形がまた挿す書体）。
const STOPPED_MOST: usize = 1;

/// harfrust が書体 1 つの入力を組み終えるのを待つ時間（ふつうは 1 秒もかからない）。
const RUST_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// 言語を言わない入力に渡す言語（hb-shape は、言わなければ動かす所のロケールを使う）。
const LANG: &str = "en-US";

#[derive(Default)]
struct Tally {
    faces: usize,
    inputs: usize,
    /// 見えない字の入力のうち、比べたもの
    hidden: usize,
    /// 右から左の入力のうち、比べたもの
    turned: usize,
    /// 向きが文字の種類の本来の向きと逆の入力のうち、比べたもの
    against: usize,
    /// 本来が右から左の文字の種類の、裏返さない「字のない区切り」（数字か国旗がある）のうち、比べたもの
    bare: usize,
    /// `kerx` があっても OpenType の表で置き換えるので、比べなかった書体
    skipped: usize,
    stopped: usize,
    /// そのうち、字形の数の頭打ちに当たったもの
    capped: usize,
    /// 途中でやめた入力の例と、その書体
    stopped_at: String,
    stopped_faces: BTreeSet<String>,
    /// harfrust とだけ違うもの（種類ごと）と、その書体
    rust_only: BTreeMap<&'static str, usize>,
    rust_faces: BTreeSet<String>,
    /// harfrust が落ちた書体の数と、組み終わらなかった書体
    rust_panics: usize,
    rust_stuck: BTreeSet<String>,
    /// `trak` の量の丸めだけが違うもの（[`rounding`]）
    rounding: usize,
    known: BTreeMap<String, usize>,
    /// 組んだ [`CASES`] の数
    cases: usize,
    bad: Vec<String>,
    /// 歩数・1 字あたりの歩数（×1000）・まとまりの字形の数の最大と、その書体と字
    most: [(u64, String); 3],
}

impl Tally {
    fn add(&mut self, other: Tally) {
        self.faces += other.faces;
        self.inputs += other.inputs;
        self.hidden += other.hidden;
        self.turned += other.turned;
        self.against += other.against;
        self.bare += other.bare;
        self.skipped += other.skipped;
        self.stopped += other.stopped;
        self.capped += other.capped;
        self.stopped_at.push_str(if self.stopped_at.is_empty() { &other.stopped_at } else { "" });
        self.stopped_faces.extend(other.stopped_faces);
        self.rust_faces.extend(other.rust_faces);
        self.rust_panics += other.rust_panics;
        self.rust_stuck.extend(other.rust_stuck);
        self.rounding += other.rounding;
        self.cases += other.cases;
        self.bad.extend(other.bad);
        for (k, n) in other.rust_only {
            *self.rust_only.entry(k).or_default() += n;
        }
        for (k, n) in other.known {
            *self.known.entry(k).or_default() += n;
        }
        for (a, b) in self.most.iter_mut().zip(other.most) {
            if b.0 > a.0 {
                *a = b;
            }
        }
    }
}

/// 書体 1 つと、その中で AAT の表で組む分。
struct Job<'a> {
    name: String,
    face: Face<'a>,
    /// 位置も AAT の表で決めるか（違えば、字形とまとまりだけを比べる）
    positions: bool,
    /// 記号か見えない字の入力か（字ごとのまとまりで、hb-shape とだけ比べる）
    marks: bool,
    /// 歩数切れを誤りにするか（システムの書体）
    whole: bool,
    /// 文字の種類の本来の向きが、右から左か（`marks` の入力だけ）
    rtl: bool,
    /// 本来の向きと逆の区切りとして組むか（`marks` の入力だけ。`text::aat` の「使い方」の 0）
    turned: bool,
    /// hb-shape が、記号の送りを 0 にして置き直す書体か（`kerx` のない書体。その分の違いは H の仕事：[`drop_marks`]）
    drops: bool,
    /// hb-shape に言う文字の種類（`marks` の入力だけ。言わなければ、字から決まる）
    script: Option<&'static str>,
}

/// 記号のある入力で hb-shape が送りを 0 にした字形は、位置を比べない（書体に記号の位置がなければ、hb-shape は字形の箱で置く。並べ替えと挿入で、
/// 記号の字形は、もとの字と違うまとまりにも入る）。見えない字の空白の字形 `blank` は、記号のあるまとまりでだけ除く（ほかでは、見えない字の送りが
/// 0 かを見る）。書体の GDEF（`classes`）に記号の字形があれば、送りが 0 の字形を全部除く：挿入で、どの字形も記号のクラスに替わりうる。ほかの字形の送りとずれは比べる：対のカーニングが記号を
/// 飛ばすかは、そこに出る。
fn drop_marks(got: &mut [Shaped], hb: &[Shaped], text: &str, blank: Option<u32>, classes: &[u8]) {
    let marks: Vec<bool> = text.chars().map(|c| aat_mark(c, false) || aat_mark(c, true)).collect();
    let starts: BTreeSet<usize> = hb.iter().map(|h| h.cluster as usize).collect();
    let marked = |from: usize| {
        let to = starts.range(from + 1..).next().copied().unwrap_or(marks.len());
        marks.get(from..to).is_some_and(|m| m.contains(&true))
    };
    let (named, any) = (classes.contains(&3), marks.contains(&true));
    let dropped =
        |h: &Shaped| h.advance[0] == 0 && (named || any && (Some(h.glyph) != blank || marked(h.cluster as usize)));
    for (g, h) in got.iter_mut().zip(hb).filter(|(_, h)| dropped(h)) {
        (g.advance, g.offset) = (h.advance, h.offset);
    }
}

/// 書体の GDEF の字形のクラス（字形の番号の順。なければ空）。
pub fn glyph_classes(font: &FontRef<'_>) -> Vec<u8> {
    let Some(Ok(classes)) = font.gdef().ok().and_then(|g| g.glyph_class_def()) else { return Vec::new() };
    let count = font.maxp().map_or(0, |m| m.num_glyphs());
    (0..count).map(|g| classes.get(GlyphId16::new(g)) as u8).collect()
}

/// 初めに違ったものの種類。
fn difference(a: &[Shaped], b: &[Shaped], positions: bool) -> Option<&'static str> {
    if a.iter().map(|g| g.glyph).ne(b.iter().map(|g| g.glyph)) {
        Some("字形")
    } else if a.iter().map(|g| g.cluster).ne(b.iter().map(|g| g.cluster)) {
        Some("まとまり")
    } else if !positions {
        None
    } else if a.iter().map(|g| g.advance).ne(b.iter().map(|g| g.advance)) {
        Some("送り")
    } else if a.iter().map(|g| g.offset).ne(b.iter().map(|g| g.offset)) {
        Some("ずれ")
    } else {
        None
    }
}

fn describe(s: &[Shaped]) -> String {
    let mut o = String::new();
    for g in s {
        let _ =
            write!(o, "{}={}+{},{}@{},{}|", g.glyph, g.cluster, g.advance[0], g.advance[1], g.offset[0], g.offset[1]);
    }
    o
}

/// 書体 1 つの入力の全部を、3 者で組んで比べる。
fn compare(job: &Job<'_>, inputs: &[Input], out: &mut Tally) -> Result<(), String> {
    let source = FontSource { key: FontKey([0; 32]), data: Arc::clone(job.face.bytes) as _ };
    let limits = FontLimits { faces: 256, work: u64::MAX, index_bytes: u64::MAX };
    let set = FontSet::new(&[source], &limits, &sumie::Never).map_err(|e| format!("{}：{e:?}", job.name))?;
    let index = job.face.index;
    let Some(no) = (0..set.faces().len()).find(|&k| font_face_info(&set, k).is_some_and(|i| i.index == index)) else {
        return Err(format!("{}：集まりに入らない書体", job.name));
    };
    let font = FontRef::from_index(job.face.bytes, index).map_err(|e| format!("{}：{e}", job.name))?;
    let classes = glyph_classes(&font);
    let own = |input: &Input| {
        let features: Vec<([u8; 4], u32)> =
            input.features.iter().map(|(t, v)| (t.as_bytes().try_into().unwrap_or(*b"    "), *v)).collect();
        let mut got = Vec::new();
        let r = aat_shape(
            &set,
            no,
            &AatInput {
                text: &input.text,
                features: &features,
                lang: &input.lang,
                classes: &classes,
                point_size: input.point_size.map(f64::from),
                rtl: job.rtl,
                turned: job.turned,
            },
            &sumie::Never,
            &mut |g| got.push(Shaped { glyph: g.glyph, cluster: g.cluster, advance: g.advance, offset: g.offset }),
        );
        (r, got)
    };
    let own: Vec<_> = inputs.iter().map(own).collect();
    let whole = |r: Result<Option<Vec<Vec<Shaped>>>, String>| {
        r.and_then(|v| v.ok_or_else(|| "組まない".to_owned())).map_err(|e| format!("{}：{e}", job.name))
    };
    // harfrust は、乱数の書体で落ちることも、終わらないこともある（自分の不具合。照らす相手がないだけなので、hb-shape と同じとみなして
    // 数える）。止める口がないので、別のスレッドで組み、待つ時間を決めておく（終わらないスレッドは、この道具が終わるまで残る）。途中で
    // やめた入力は比べないので渡さない
    let rust = |hb: &Vec<Vec<Shaped>>, out: &mut Tally| -> Result<Vec<Vec<Shaped>>, String> {
        let kept: Vec<Input> = inputs.iter().zip(&own).filter(|(_, o)| !o.0.stopped).map(|(i, _)| i.clone()).collect();
        let (file, bytes) = (job.face.file.to_path_buf(), Arc::clone(job.face.bytes));
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let face = Face { file: &file, index, bytes: &bytes };
            let one = || Harfrust.shape(&face, &kept);
            let _ = send.send(std::panic::catch_unwind(std::panic::AssertUnwindSafe(one)));
        });
        match receive.recv_timeout(RUST_WAIT) {
            Ok(Ok(kept)) => {
                let mut kept = whole(kept)?.into_iter();
                let one = |(o, hb): (&(AatOutcome, Vec<Shaped>), &Vec<Shaped>)| {
                    if o.0.stopped { None } else { kept.next() }.unwrap_or_else(|| hb.clone())
                };
                Ok(own.iter().zip(hb).map(one).collect())
            }
            Ok(Err(_)) => {
                out.rust_panics += 1;
                Ok(hb.clone())
            }
            Err(_) => {
                out.rust_stuck.insert(job.name.clone());
                Ok(hb.clone())
            }
        }
    };
    let (hb, rust) = if job.marks {
        let direction = if job.rtl != job.turned { "--direction=rtl" } else { "--direction=ltr" };
        let args: Vec<&str> = ["--cluster-level=1", direction].into_iter().chain(job.script).collect();
        let hb = hb_shape(&job.face, inputs, &args);
        let hb = hb.map_err(|e| format!("{}：{e}", job.name))?;
        (hb.clone(), hb)
    } else {
        let hb = whole(HbShape.shape(&job.face, inputs))?;
        let rust = rust(&hb, out)?;
        (hb, rust)
    };
    out.faces += usize::from(!job.marks);
    for (((input, hb), rust), (r, mut got)) in inputs.iter().zip(&hb).zip(&rust).zip(own) {
        out.inputs += 1;
        let point_size = input.point_size.map(f64::from);
        if job.drops && !r.stopped {
            drop_marks(&mut got, hb, &input.text, font.charmap().map(' ').map(|g| g.to_u32()), &classes);
        }
        let what = format!("{} {:?} {:?} {}", job.name, input.text, input.features, input.lang);
        if let Check::Violation(v) = r.check {
            out.bad.push(format!("検査：{v}：{what}"));
            continue;
        }
        // 途中までの組版は、比べる相手がない
        out.stopped += usize::from(r.stopped);
        if r.stopped {
            out.stopped_faces.insert(job.name.clone());
        }
        out.capped += usize::from(r.capped);
        if r.stopped && job.whole {
            out.bad.push(format!("歩数を使い切った：{what}"));
        }
        if r.stopped {
            out.stopped_at = if out.stopped_at.is_empty() { what } else { std::mem::take(&mut out.stopped_at) };
            continue;
        }
        out.hidden += usize::from(input.text.chars().any(aat_hidden));
        out.turned += usize::from(job.rtl);
        out.against += usize::from(job.turned);
        out.bare += usize::from(job.script.is_some() && job.rtl == job.turned && !aat_turns(&input.text));
        let run = got.chunk_by(|a, b| a.cluster == b.cluster).map(<[_]>::len).max().unwrap_or(0) as u64;
        let chars = input.text.chars().count().max(1) as u64;
        for (most, n) in out.most.iter_mut().zip([r.steps, r.steps * 1000 / chars, run]) {
            if n > most.0 {
                *most = (n, what.clone());
            }
        }
        match (difference(&got, hb, job.positions), difference(&got, rust, job.positions)) {
            (None, None) => {}
            (None, Some(kind)) => {
                *out.rust_only.entry(kind).or_default() += 1;
                out.rust_faces.insert(job.name.clone());
            }
            (Some(_), _) if !job.whole && at_half(aat_tracking(&set, no, point_size)) && rounding(&got, hb) => {
                out.rounding += 1;
            }
            (Some(kind), _) => {
                match KNOWN.iter().find(|k| k.0 == job.name && k.1 == kind && marks_only(&got, hb, &classes)) {
                    Some(k) => *out.known.entry(format!("{}・{kind}：{}", k.0, k.2)).or_default() += 1,
                    None => out.bad.push(
                        Line::new()
                            .str("face", job.name.as_str())
                            .str("kind", kind)
                            .str("text", input.text.as_str())
                            .str("features", format!("{:?} {} {:?}", input.features, input.lang, input.point_size))
                            .str("hb", describe(hb))
                            .str("harfrust", describe(rust))
                            .str("sumie", describe(&got))
                            .to_json(),
                    ),
                }
            }
        }
    }
    Ok(())
}

/// 送りの違いが、GDEF の記号の字形だけにあり、ほかは同じか。
fn marks_only(a: &[Shaped], b: &[Shaped], classes: &[u8]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            let mark = classes.get(a.glyph as usize) == Some(&3);
            (a.glyph, a.cluster) == (b.glyph, b.cluster) && (mark || (a.advance, a.offset) == (b.advance, b.offset))
        })
}

/// `trak` の量が、丸めの境目（.5）のすぐそばか。
fn at_half(by: Option<f64>) -> bool {
    by.is_some_and(|v| ((v - v.floor()) - 0.5).abs() < 1e-3)
}

/// `trak` の量がちょうど .5 の端で、hb-shape の単精度の計算だけが丸めの向きを変えたか：送りが、どの字形でも同じ 1 だけ違う（まとまりの
/// 2 つ目からの字形には足さないので、違わない）。Chrome は丸めないので、画素には出ない。
fn rounding(a: &[Shaped], b: &[Shaped]) -> bool {
    let by: BTreeSet<i32> = a.iter().zip(b).map(|(a, b)| a.advance[0] - b.advance[0]).filter(|&d| d != 0).collect();
    let same = |a: &Shaped, b: &Shaped| (a.glyph, a.cluster, a.offset) == (b.glyph, b.cluster, b.offset);
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| same(a, b))
        && matches!(by.first(), Some(1 | -1))
        && by.len() == 1
}

fn input(text: String, set: &[(&str, u32)], size: Option<f32>) -> Input {
    let features = set.iter().map(|(t, v)| ((*t).to_owned(), *v)).collect();
    Input { text, features, point_size: size, lang: LANG.to_owned(), ..Input::default() }
}

/// 乱数の feature の組。ときどき、初めのものを違う値でもう 1 度求める。
fn random_set<'t>(rng: &mut ChaCha, tags: &[&'t str]) -> Vec<(&'t str, u32)> {
    let value = |rng: &mut ChaCha, tag: &str| {
        if tag == "aalt" { rng.below(5) as u32 } else { u32::from(!rng.chance(1, 4)) }
    };
    let mut set = Vec::new();
    for _ in 0..rng.range(1, 3) {
        let tag = *rng.pick(tags).expect("空でない");
        set.push((tag, value(rng, tag)));
    }
    if rng.chance(1, 4) {
        let tag = set[0].0;
        set.push((tag, value(rng, tag)));
    }
    set
}

/// `GPOS` に、記号の位置の feature があるか。
fn places_marks(font: &FontRef<'_>) -> bool {
    let Some(list) = font.gpos().ok().and_then(|g| g.feature_list().ok()) else { return false };
    list.feature_records().iter().any(|r| [b"mark", b"mkmk"].iter().any(|t| r.feature_tag() == Tag::new(t)))
}

/// 字の、正準の結合のクラス。
fn combining_class(c: char) -> u8 {
    let (mut k, mut v) = (0, 0);
    unicode_describe(c, &mut |b| {
        if k == 1 {
            v = b[0];
        }
        k += 1;
    });
    v
}

/// HarfBuzz が並べ替えないと分かっている並びか。HarfBuzz は、正準の順でなく、クラスを自前の番号に写した順に並べる（例：テルグ文字の
/// U+0C4D・U+0C55 は入れ替わる。正規化は H）。写さないのは 200 からのクラス（チベット文字の U+0FC6 を除く。同じクラスの記号とも入れ替わる）で、
/// タイ文字の 103・107 どうしは、写しても順が変わらない。
fn keeps_order(text: &[char]) -> bool {
    let moved = |c: char| c == '\u{fc6}';
    let known = |c: char, class: u8| matches!(class, 103 | 107 | 200..) && !moved(c);
    text.windows(2).all(|w| {
        let (a, b) = (combining_class(w[0]), combining_class(w[1]));
        a == 0 || b == 0 || a == b && moved(w[0]) == moved(w[1]) || known(w[0], a) && known(w[1], b)
    })
}

/// 「字＋記号」の乱数の並び（記号のない書体なら空）。正規化で変わる並びは捨てる。
fn marked(rng: &mut ChaCha, chars: &[char], marks: &[char], count: u64) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..if marks.is_empty() { 0 } else { count } {
        // 記号の近くの字を選ぶ（同じ文字の種類になりやすい）
        let mark = *rng.pick(marks).expect("空でない");
        let at = chars.partition_point(|&c| c < mark);
        let near = &chars[at.saturating_sub(60)..(at + 60).min(chars.len())];
        let close: Vec<char> = marks.iter().copied().filter(|&m| u32::from(m).abs_diff(mark.into()) < 0x80).collect();
        let mut text: Vec<char> = Vec::new();
        for _ in 0..rng.range(1, 5) {
            text.extend(rng.pick(near));
            // 記号は、ときどき続けて 2 つ以上（ふつうは続かない組が、書体の表の外を読ませる）
            while !text.is_empty() && rng.chance(1, 2) {
                text.extend(rng.pick(&close));
            }
        }
        let same = |compose| {
            let mut v = Vec::new();
            unicode_normalize(&text, compose, &mut |c| v.push(c)).is_ok() && v == text
        };
        if !text.is_empty() && same(false) && same(true) && keeps_order(&text) {
            out.push(text.iter().collect());
        }
    }
    out
}

/// 見えない字を混ぜた乱数の並び（書体に見えない字か空白がなければ空）。
fn hidden(rng: &mut ChaCha, all: &[char], chars: &[char], count: u64) -> Vec<String> {
    // 異体字の印は、前の字の字形を選び直しうる（H の仕事）
    let variation = |c: char| matches!(u32::from(c), 0x180b..=0x180d | 0x180f | 0xfe00..=0xfe0f | 0xe0100..=0xe01ef);
    let pool: Vec<char> = all.iter().copied().filter(|&c| aat_hidden(c) && !variation(c)).collect();
    let none = pool.is_empty() || !all.contains(&' ');
    let one = |_| {
        let near = 60.min(chars.len());
        let from = (rng.below(chars.len() as u64) as usize).min(chars.len() - near);
        let mut text = String::new();
        for _ in 0..rng.range(2, 7) {
            text.extend(rng.pick(&chars[from..from + near]));
            while rng.chance(2, 5) {
                text.extend(rng.pick(&pool));
            }
        }
        text
    };
    (0..if none { 0 } else { count }).map(one).collect()
}

/// 右から左の字だけの乱数の並びと、「字＋記号」の並びと、見えない字を混ぜた並び（書体に字がなければ、どれも空）。
fn turned(rng: &mut ChaCha, all: &[char], count: u64) -> [Vec<String>; 3] {
    let chars: Vec<char> = all.iter().copied().filter(|&c| aat_rtl(c)).collect();
    let marks: Vec<char> = all.iter().copied().filter(|&c| aat_mark(c, true)).collect();
    if chars.is_empty() {
        return Default::default();
    }
    let near = 60.min(chars.len());
    let one = |rng: &mut ChaCha| {
        let from = (rng.below(chars.len() as u64) as usize).min(chars.len() - near);
        let mut text = String::new();
        for _ in 0..rng.range(2, 14) {
            text.extend(rng.pick(&chars[from..from + near]));
            // 空白・数字・鏡にしない約物も、向きが同じ区切りに入りうる
            let other = if rng.chance(1, 2) {
                ' '
            } else {
                char::from(*rng.pick(b"0123456789.,:;!?-*").expect("空でない"))
            };
            text.extend(Some(other).filter(|c| rng.chance(1, 5) && all.contains(c)));
        }
        text
    };
    let words = (0..count).map(|_| one(rng)).collect();
    // U+0640 は文字の種類が Common：それと記号だけの並びは、hb-shape が左から右の文とみなす
    let strong = |w: &String| w.chars().any(|c| c != '\u{640}' && aat_rtl(c));
    [words, marked(rng, &chars, &marks, count), hidden(rng, all, &chars, count)]
        .map(|w: Vec<String>| w.into_iter().filter(strong).collect())
}

/// ヘブライ文字の種類の、左から右に組む「字のない区切り」：裏返さないもの（数字か国旗がある）と、裏返すもの（約物・ほかの数字・絵文字だけ）。
fn bare(rng: &mut ChaCha, all: &[char], count: u64) -> [Vec<String>; 2] {
    let pool: Vec<char> = all.iter().copied().filter(|&c| aat_bare(c)).collect();
    let (rest, numbers): (Vec<char>, Vec<char>) = pool.iter().partition(|c| aat_turns(&c.to_string()));
    let mut words: Vec<String> = (0..count * 2)
        .map(|k| {
            let pick = |rng: &mut ChaCha| {
                let from = if k % 2 == 0 && rng.chance(2, 3) { &numbers } else { &rest };
                rng.pick(from).copied()
            };
            (0..rng.range(1, 8)).filter_map(|_| pick(rng)).collect()
        })
        .collect();
    words.retain(|w| !w.is_empty());
    let (turns, stays) = words.into_iter().partition(|w| aat_turns(w));
    [stays, turns]
}

/// [`bare`] の並びに言う文字の種類。
const HEBREW: Option<&str> = Some("--script=Hebr");

/// 左から右の文字の種類の並びで、右から左の区切りにしても、字が鏡にならず、字の並びの裏返しだけで組めるか（`text::aat` の「使い方」の 0）。
/// 古代ハンガリー・古代イタリア・ルーン・ティフィナグの文字は、向きが決まっていない。
fn reversible(text: &str) -> bool {
    let open = |c: char| matches!(u32::from(c), 0x16a0..=0x16ff | 0x2d30..=0x2d7f | 0x10300..=0x1032f);
    let plain = |c: char| c.is_alphanumeric() || aat_mark(c, false) || " .,:;!?-*".contains(c);
    text.chars().any(char::is_alphabetic) && text.chars().all(|c| plain(c) && !open(c))
}

/// ファイルの中の、AAT の表で置き換える書体の全部。
fn system(path: &Path, texts: u64, sets: u64, seed: u64, out: &mut Tally) -> Result<(), String> {
    let bytes = Arc::new(std::fs::read(path).map_err(|e| format!("{}：{e}", path.display()))?);
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    for index in 0..face_count(&bytes) {
        let name = format!("{file}#{index}");
        let font = FontRef::from_index(&bytes, index).map_err(|e| format!("{name}：{e}"))?;
        let has = |t: &[u8; 4]| font.table_data(Tag::new(t)).is_some();
        let kern = font.table_data(Tag::new(b"kern")).map(|d| d.as_ref().starts_with(&[0, 1, 0, 0]));
        let aat = has(b"morx") || has(b"kerx") || has(b"trak") || kern == Some(true);
        if !aat {
            continue;
        }
        let face = || Face { file: path, index, bytes: &bytes };
        if !has(b"morx") && has(b"GSUB") {
            out.skipped += usize::from(has(b"kerx"));
            // OpenType の表で組む書体：`trak` の量だけを、1 字の並びで見る（ほかの表は使わない字を選ぶ）
            let chars: Vec<char> = font.charmap().mappings().filter_map(|m| char::from_u32(m.0)).collect();
            let one = ['n', 'A', 'あ', '一'].into_iter().find(|c| chars.contains(c));
            if let Some(c) = one.filter(|_| has(b"trak") && has(b"STAT") && !has(b"kerx") && kern.is_none()) {
                let inputs: Vec<Input> = SIZES.iter().map(|&s| input(c.into(), &[], Some(s))).collect();
                let job = |marks| Job {
                    name: name.clone(),
                    face: face(),
                    positions: true,
                    marks,
                    whole: true,
                    rtl: false,
                    turned: false,
                    drops: false,
                    script: None,
                };
                compare(&job(false), &inputs, out)?;
                // 記号の字形には足さない（合成した字も、記号の位置の表もない組）
                if c == 'n' && chars.contains(&MARK) && !places_marks(&font) {
                    let word = format!("n{MARK}n");
                    let inputs: Vec<Input> = SIZES.iter().map(|&s| input(word.clone(), &[], Some(s))).collect();
                    compare(&job(true), &inputs, out)?;
                }
            }
            continue;
        }
        let positions = has(b"kerx") || (!has(b"GPOS") && kern != Some(false));
        let kerx = has(b"kerx");
        let job = |positions, marks| Job {
            name: name.clone(),
            face: face(),
            positions,
            marks,
            whole: true,
            rtl: false,
            turned: false,
            drops: !kerx,
            script: None,
        };
        let all: Vec<char> = font.charmap().mappings().filter_map(|m| char::from_u32(m.0)).collect();
        let feature_tags: Vec<&str> = TAGS.split(' ').collect();
        // 右から左の字だけの並びと、「字＋記号」・見えない字の並び
        let mut rng = ChaCha::from_u64(seed ^ u64::from(index) << 32 ^ 1 << 63);
        let [words, with_marks, with_hidden] = turned(&mut rng, &all, texts * 3);
        let kinds = [(words, positions), (with_marks, positions), (with_hidden, positions)];
        for (words, positions) in kinds.iter().filter(|w| !w.0.is_empty()) {
            let extra: Vec<_> = (0..sets).map(|_| random_set(&mut rng, &feature_tags)).collect();
            let every = SETS.iter().copied().chain(extra.iter().map(Vec::as_slice));
            let inputs: Vec<Input> =
                every.flat_map(|s| words.iter().map(|w| input(w.clone(), s, Some(SIZE)))).collect();
            compare(&Job { rtl: true, ..job(*positions, true) }, &inputs, out)?;
            compare(&Job { rtl: true, turned: true, ..job(*positions, true) }, &inputs[..words.len()], out)?;
        }
        // 本来が右から左の文字の種類の、字のない区切り（数字・国旗・約物・絵文字）を左から右に
        if file == "Apple Color Emoji.ttc" || kinds.iter().any(|w| !w.0.is_empty()) {
            let [stays, turns] = bare(&mut rng, &all, texts * 3);
            let inputs = |w: Vec<String>| w.into_iter().map(|w| input(w, &[], Some(SIZE))).collect::<Vec<_>>();
            compare(&Job { script: HEBREW, ..job(positions, true) }, &inputs(stays), out)?;
            compare(&Job { rtl: true, turned: true, script: HEBREW, ..job(positions, true) }, &inputs(turns), out)?;
        }
        // 絵文字を右から左に：右から左の並びで、消した字形を GPOS の前に取り除く書体は、これだけ
        if file == "Apple Color Emoji.ttc" {
            let pool: Vec<char> = all.iter().copied().filter(|&c| u32::from(c) >= 0x1f300).collect();
            let one = |rng: &mut ChaCha| {
                let mut text = String::new();
                for _ in 0..rng.range(1, 8) {
                    text.extend(rng.pick(&pool));
                    text.extend(rng.chance(1, 2).then_some('\u{200d}'));
                }
                text.extend(FAMILIES.iter().filter(|_| rng.chance(1, 3)).copied());
                text
            };
            let words: Vec<Input> = (0..texts * 3).map(|_| input(one(&mut rng), &[], Some(SIZE))).collect();
            compare(&Job { rtl: true, script: HEBREW, ..job(positions, true) }, &words, out)?;
            compare(&Job { turned: true, ..job(positions, true) }, &words, out)?;
        }
        let chars: Vec<char> = all.iter().copied().filter(|&c| aat_plain(c)).collect();
        let marks: Vec<char> = all.iter().copied().filter(|&c| aat_mark(c, false)).collect();
        if chars.is_empty() {
            continue;
        }
        let ascii: Vec<char> = chars.iter().copied().filter(char::is_ascii).collect();
        let held = |t: &&&str| t.chars().all(|c| chars.contains(&c));
        let mut words: Vec<String> = SAMPLES.iter().filter(held).map(|t| (*t).to_owned()).collect();
        let mut rng = ChaCha::from_u64(seed ^ u64::from(index) << 32);
        for k in 0..texts {
            // 半分は ASCII、残りは、近くの字の並び（文字の種類をあまり混ぜない）
            let near = 90.min(chars.len());
            let from = (rng.below(chars.len() as u64) as usize).min(chars.len() - near);
            let pool = if k % 2 == 0 && ascii.len() > 20 { &ascii[..] } else { &chars[from..from + near] };
            words.push((0..rng.range(2, 14)).filter_map(|_| rng.pick(pool)).collect());
        }
        let mut inputs: Vec<Input> =
            SETS.iter().flat_map(|s| words.iter().map(|w| input(w.clone(), s, Some(SIZE)))).collect();
        // 同じ組はまとめて 1 度の起動で組むので、組の数を絞り、決まった文と乱数の並びのいくつかに当てる
        for _ in 0..sets {
            let set = random_set(&mut rng, &feature_tags);
            inputs.extend(words.iter().take(16).map(|w| input(w.clone(), &set, Some(SIZE))));
        }
        // めずらしい所に当たる入力。記号があれば、記号の入力といっしょに
        let cases = CASES.iter().filter(|c| file == c.0 && c.1.chars().all(|c| all.contains(&c)));
        let (with_marks, plain): (Vec<_>, Vec<_>) = cases
            .map(|c| input(c.1.to_owned(), c.2, Some(SIZE)))
            .partition(|i| i.text.chars().any(|c| aat_mark(c, false)));
        out.cases += with_marks.len() + plain.len();
        inputs.extend(plain);
        // `ltag` の言語（と、その地域つき）
        let tags = font.table_data(Tag::new(b"ltag")).map(|d| languages(d.as_ref())).unwrap_or_default();
        for lang in tags.iter().flat_map(|t| [t.clone(), format!("{t}-XX")]) {
            inputs.extend(words.iter().map(|w| Input { lang: lang.clone(), ..input(w.clone(), &[], Some(SIZE)) }));
        }
        compare(&job(positions, false), &inputs, out)?;
        // 記号の入力は、カーニングなし・合字なしなどと、乱数の組でも
        let words = marked(&mut rng, &chars, &marks, texts * 3);
        let extra: Vec<_> =
            (0..if words.is_empty() { 0 } else { sets }).map(|_| random_set(&mut rng, &feature_tags)).collect();
        let every = SETS.iter().copied().chain(extra.iter().map(Vec::as_slice));
        let mut marked: Vec<Input> =
            every.flat_map(|s| words.iter().map(|w| input(w.clone(), s, Some(SIZE)))).collect();
        marked.extend(with_marks);
        if !marked.is_empty() {
            compare(&job(positions, true), &marked, out)?;
        }
        // 右から左に（字は、鏡にしない、向きの決まった文字の種類のものだけ）
        let against: Vec<Input> = inputs.iter().chain(&marked).filter(|i| reversible(&i.text)).cloned().collect();
        if !against.is_empty() {
            compare(&Job { turned: true, ..job(positions, true) }, &against, out)?;
        }
        let words = hidden(&mut rng, &all, &chars, texts * 2);
        let hidden: Vec<Input> =
            SETS[..2].iter().flat_map(|s| words.iter().map(|w| input(w.clone(), s, Some(SIZE)))).collect();
        if !hidden.is_empty() {
            compare(&job(positions, true), &hidden, out)?;
        }
    }
    Ok(())
}

/// `ltag` の札。
fn languages(d: &[u8]) -> Vec<String> {
    let at = |k: usize| Some(usize::from(u16::from_be_bytes(*d.get(k..)?.first_chunk()?)));
    let count = at(10).unwrap_or(0);
    let tag = |k: usize| Some(String::from_utf8_lossy(d.get(at(12 + 4 * k)?..)?.get(..at(14 + 4 * k)?)?).into_owned());
    (0..count).filter_map(tag).collect()
}

/// 乱数の書体 1 つ。
fn made(seed: u64, dir: &Path, out: &mut Tally) -> Result<(), String> {
    let mut rng = ChaCha::from_u64(seed);
    let bytes = Arc::new(random(&mut rng));
    let word_char = |rng: &mut ChaCha| char::from(b'A' + rng.below(u64::from(RANDOM_GLYPHS) - 1) as u8);
    let mut word = || (0..rng.range(1, 14)).map(|_| word_char(&mut rng)).collect();
    let mut words: Vec<String> = (0..4).map(|_| word()).collect();
    // 並べ替えの範囲の頭打ち（64）をまたぐ、長い並び
    words.push((0..rng.range(60, 90)).map(|_| word_char(&mut rng)).collect());
    // 大きさは整数（端数だと、hb-shape の単精度の計算と、ちょうど .5 の境目で違いうる）
    let size = Some(rng.range(3, 100) as f32);
    let mut inputs: Vec<Input> =
        SETS[..2].iter().flat_map(|s| words.iter().map(|w| input(w.clone(), s, size))).collect();
    let tags: Vec<&str> = TAGS.split(' ').collect();
    for _ in 0..3 {
        let lang = rng.pick(&LANGS[1..]).expect("空でない").replace('_', "-");
        let set = if rng.chance(1, 4) { Vec::new() } else { random_set(&mut rng, &tags) };
        inputs.extend(words.iter().map(|w| Input { lang: lang.clone(), ..input(w.clone(), &set, size) }));
    }
    // 見えない字・記号・前の字に続く字を混ぜた並び。U+3164 はハングルの字なので、頭に置くと組み方が変わる
    let drops = table_of(&bytes, b"kerx").is_none();
    let some = random_set(&mut rng, &tags);
    let mut word = |rtl: bool| {
        let mut text = String::new();
        // 右から左では、頭に右から左の字を置く（ない並びは、`--direction=rtl` でも、裏返した字を左から右に組む）
        let turn = |c: char| char::from_u32(u32::from(RTL) + u32::from(c) - u32::from('A')).expect("ヘブライ文字");
        let own = |rng: &mut ChaCha| if rtl { turn(word_char(rng)) } else { word_char(rng) };
        text.extend(rtl.then(|| own(&mut rng)));
        for _ in 0..rng.range(1, 12) {
            let c = if rng.chance(1, 2) { rng.pick(&OTHERS).map_or('A', |c| c.0) } else { own(&mut rng) };
            let letter = rtl || text.contains(|c: char| c.is_ascii_uppercase());
            if letter || c != '\u{3164}' {
                text.push(c);
            }
        }
        text
    };
    let mut mixed = |rtl: bool| -> Vec<Input> {
        let words: Vec<String> = (0..6).map(|_| word(rtl)).filter(|w| !w.is_empty()).collect();
        let sets = SETS[..2].iter().copied().chain([some.as_slice()]);
        sets.flat_map(|s| words.iter().map(|w| input(w.clone(), s, size))).collect()
    };
    let (mixed, turned) = (mixed(false), mixed(true));
    // 字のない区切りと、ときどき字（A〜W か、半角の濁点）のあるもの
    let bare = |k: u64| -> String {
        let own = k.is_multiple_of(4).then(|| word_char(&mut rng));
        let other = |rng: &mut ChaCha| rng.pick(&OTHERS).map(|c| c.0).filter(|&c| c != '\u{3164}');
        (0..rng.range(1, 8)).filter_map(|_| other(&mut rng)).chain(own).collect()
    };
    let words: Vec<Input> = (0..8).map(bare).filter(|w| !w.is_empty()).map(|w| input(w, &[], size)).collect();
    let (turns, stays): (Vec<Input>, Vec<Input>) = words.into_iter().partition(|i| aat_turns(&i.text));
    let file = dir.join(format!("{seed}.ttf"));
    std::fs::write(&file, &bytes[..]).map_err(|e| format!("{}：{e}", file.display()))?;
    let mut one = |marks: bool, (rtl, turned, script): (bool, bool, Option<&'static str>), inputs: &[Input]| {
        let face = Face { file: &file, index: 0, bytes: &bytes };
        let name = format!(
            "乱数の書体 {seed}{}",
            match (rtl, turned) {
                (false, false) if script.is_some() => "（字のない区切り）",
                (false, false) => "",
                (true, false) => "（右から左）",
                (false, true) => "（逆に右から左）",
                (true, true) => "（逆に左から右）",
            }
        );
        compare(&Job { name, face, positions: true, marks, whole: false, rtl, turned, drops, script }, inputs, out)
    };
    let r = one(false, (false, false, None), &inputs)
        .and_then(|()| one(true, (false, false, None), &mixed))
        .and_then(|()| one(true, (true, false, None), &turned))
        .and_then(|()| one(true, (false, true, None), &mixed))
        .and_then(|()| one(true, (true, true, None), &turned))
        .and_then(|()| one(true, (false, false, HEBREW), &stays))
        .and_then(|()| one(true, (true, true, HEBREW), &turns));
    // 誤りの出た書体は残す（[`run`] が置き場を言う）
    if r.is_ok() && out.bad.is_empty() {
        let _ = std::fs::remove_file(&file);
    }
    r
}

/// [`ASSETS`] の下の、書体のフォルダ。
fn assets() -> Vec<PathBuf> {
    let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let fonts = |d: &PathBuf| d.to_string_lossy().contains("MobileAsset_Font");
    let mut all: Vec<PathBuf> = list(Path::new(ASSETS))
        .iter()
        .filter(|d| fonts(d))
        .flat_map(|d| list(d))
        .map(|d| d.join("AssetData"))
        .collect();
    all.sort();
    all
}

/// 仕事を分けて回し、結果を仕事の順に足す。
fn in_parallel(n: usize, threads: usize, one: impl Fn(usize, &mut Tally) -> Result<(), String> + Sync) -> Tally {
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= n {
                        break;
                    }
                    let mut t = Tally::default();
                    if let Err(e) = one(k, &mut t) {
                        t.bad.push(format!("読めない：{e}"));
                    }
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, t));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut all = Tally::default();
    results.into_iter().for_each(|(_, t)| all.add(t));
    all
}

fn report(what: &str, whole: bool, t: &mut Tally) {
    // 途中でやめた入力は比べられない。書体が少ないと、割合も書体しだいなので見ない
    if t.faces > 100 && t.stopped * 100 > t.inputs * STOPPED_MOST {
        t.bad.push(format!("途中でやめた入力が多すぎる：{what}：{} のうち {}", t.inputs, t.stopped));
    }
    // あとから落ちる書体（36）には、右から左の字を持つものがない
    if whole && t.faces > 30 && (t.hidden == 0 || t.against == 0 || t.faces > 100 && (t.turned == 0 || t.bare == 0)) {
        t.bad.push(format!(
            "見えない字か、右から左か、本来と逆の向きか、字のない区切りの入力を、1 つも比べていない：{what}"
        ));
    }
    println!(
        "{what}：書体 {}・入力 {}（見えない字 {}、右から左 {}、本来と逆の向き {}、裏返さない字のない区切り {}）・途中でやめた {}（書体 {}、字形の数 {}。例 {}）・harfrust とだけ違う {:?}（書体 {}、落ちた書体 {}、終わらない書体 {:?}）・丸めの端 {}・決まった例 {}・誤り {}",
        t.faces,
        t.inputs,
        t.hidden,
        t.turned,
        t.against,
        t.bare,
        t.stopped,
        t.stopped_faces.len(),
        t.capped,
        if t.stopped_at.is_empty() { "なし" } else { &t.stopped_at },
        t.rust_only,
        t.rust_faces.len(),
        t.rust_panics,
        t.rust_stuck,
        t.rounding,
        t.cases,
        t.bad.len()
    );
    for (k, n) in &t.known {
        println!("  許す違い {n} 件：{k}");
    }
    for (name, (n, at)) in ["歩数", "1 字あたりの歩数（×1000）", "1 つのまとまりの字形"].iter().zip(&t.most)
    {
        println!("  {name}の最大 {n}：{at}");
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, check_args, num_arg};
    check_args(args, &["--fonts", "--filter", "--texts", "--sets", "--random", "--seed", "--jobs", "--out"], &[], 0)?;
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    if !locale.is_some_and(|v| v.to_ascii_uppercase().contains("UTF-8")) {
        return Err("hb-shape は UTF-8 のロケールが要る（LC_ALL=en_US.UTF-8 を付けて流す）".into());
    }
    let dirs: Vec<PathBuf> = match arg(args, "--fonts").unwrap_or("system") {
        "system" => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        "assets" => assets(),
        "none" => Vec::new(),
        d if Path::new(d).is_dir() => vec![PathBuf::from(d)],
        d => return Err(format!("--fonts は system・assets・none かフォルダ（{d} がない）")),
    };
    let seed = num_arg::<u64>(args, "--seed", 5)?;
    let threads = num_arg::<usize>(args, "--jobs", 6)?.max(1);
    let texts = num_arg::<u64>(args, "--texts", 12)?;
    let sets = num_arg::<u64>(args, "--sets", 8)?;
    let count = num_arg::<usize>(args, "--random", 1000)?;
    let filter = arg(args, "--filter").unwrap_or("");
    let files: Vec<PathBuf> = font_files(&dirs).into_iter().filter(|f| f.to_string_lossy().contains(filter)).collect();
    if files.is_empty() && arg(args, "--fonts") != Some("none") {
        return Err("書体が 1 つもない（--fonts・--filter を確かめる。乱数の書体だけなら --fonts none）".into());
    }
    let mut bad = Vec::new();
    let mut inputs = 0;
    if !files.is_empty() {
        let one = |k: usize, t: &mut Tally| system(&files[k], texts, sets, seed + k as u64 * 1000, t);
        let mut t = in_parallel(files.len(), threads, one);
        report("書体のファイル", filter.is_empty(), &mut t);
        if t.cases == 0 && filter.is_empty() && arg(args, "--fonts").unwrap_or("system") == "system" {
            t.bad.push("決まった例（`CASES`）を、1 つも組んでいない".into());
        }
        if t.skipped > 0 {
            println!("  `kerx` があっても OpenType の表で置き換えるので、比べない書体 {}", t.skipped);
        }
        inputs += t.inputs;
        bad.extend(t.bad);
    }
    if count > 0 {
        let dir = std::env::temp_dir().join(format!("sumie-check-aat-{}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("{}：{e}", dir.display()))?;
        let mut t = in_parallel(count, threads, |k, t| made(seed.wrapping_mul(1 << 20) + k as u64, &dir, t));
        // 誤りの出た書体が残っていれば、消えない
        if std::fs::remove_dir(&dir).is_err() {
            println!("誤りの出た書体：{}", dir.display());
        }
        report("乱数の書体", true, &mut t);
        inputs += t.inputs;
        bad.extend(t.bad);
    }
    for b in bad.iter().take(10) {
        println!("{}", b.chars().take(300).collect::<String>());
    }
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, bad.iter().map(|b| format!("{b}\n")).collect::<String>())
            .map_err(|e| format!("{out}：{e}"))?;
    }
    if inputs == 0 {
        return Err("組んだ入力が 1 つもない（--fonts・--filter を確かめる）".into());
    }
    if bad.is_empty() { Ok(()) } else { Err(format!("誤り {}", bad.len())) }
}
