//! `shape-diff`：組版の照らし（m5-plan.md §5.3・A4）。書体・字の並び・feature・軸・大きさを与え、2 つの組版の、字形の番号・
//! まとまり・送り・ずれを全部比べる。軸は [`Input`] に口があるだけで、`run` の入力は渡さない（可変の書体は、既定の座標で照らす）。
//!
//! `shape-diff [--fonts system|<dir>] [--filter <書体名の一部>] [--random N] [--seed N] [--against hb|sumie] [--method auto|ot|aat]
//! [--jobs N] [--out <file>] [--text <文>] [--texts <file>] [--size <px>] [--base harfrust|hb] [--all-faces]
//! [--direction auto|ltr|rtl|ttb] [--against-direction <向き>] [--items]`（`--text` は、その文だけを組んで両方の並びを出す。`--texts` は、入力を
//! 作らずに、ファイルの 1 行を 1 つの文として組む。`--size` は `trak` に渡す大きさ。`--all-faces` は、相手が扱わない書体も誤りにする）
//!
//! - 正は harfrust（resvg の下の依存と同じ版。出力だけを使い、コードは読まない）。`--base hb` なら手元の `hb-shape`：harfrust は本家の
//!   HarfBuzz より古い動きを残している所がある（ハングルの `calt` を切るなど）ので、違いが出たら両方と Chrome を見る。
//! - 向き：`--direction` で、どの入力も右から左（`rtl`）・縦（`ttb`）で組む（なければ、文字の種類から決まる向き）。字形は、どの
//!   相手も目に見える順（右から左なら、文の終わりの字が先）で返す。`--against sumie` では、`--method ot` の右から左と、縦は
//!   誤りになる（黙って左から右に組まない）。左から右に書く文字に右から左を頼むと、本家も harfrust も字の並びを
//!   裏返して左から右に組むだけなので、`rtl` には右から左に書く字の並びも足す（[`extra_ranges`]）。`--against-direction` は相手だけの
//!   向き：わざと違えて、この照らしが向きの違いを見つけることを確かめるのに使う。正と相手が同じ組版で向きも同じなら、誤りにする（何も
//!   確かめていないのに「違い 0」になる）。
//! - `rtl` で見える所（どの道も `--base hb`）
//!   - `rtla`（ティフナグ）と、シリア文字だけのつなぎの形（`fin2`・`fin3`・`med2`）が必ず当たる文は、`--method auto --direction rtl` だけ。アラビア文字のつなぎの形と、
//!     右から左の `kerx`（ヘブライの記号）は、`--method auto` なら向きを渡さなくても見える。
//!   - `rtlm`：持つシステムの書体は `.SFNS-Regular`（√ だけ。`--method ot` でも見える）と NotoSansOldItalic だけで、どちらにも当たる字を `rtl` に足す
//!     （[`RTL_MORE`]・[`RTL_SAMPLES`]）。
//!   - `ltra`・`ltrm` の切り忘れ：右から左で効いてしまうと形が変わるシステムの書体は、NotoSansOldHungarian（`ltrm`）だけ。これも [`RTL_MORE`]。
//!   - 右から左に書く、ほかの文字（サマリア・古ハンガリー・メンデなど。字を持つシステムの書体は、ほとんどが 1 つずつ）は、`rtl` だけに足す（[`RTL_MORE`]）。
//!   - 結合の記号の順と、長いつなぎの鎖は、`--method auto` の「字ごとに記号の付く並び」（[`CURSIVE`]・[`item_texts`]）と、規則ごとの決まった文
//!     （[`MARK_ORDERS`]）。どの向きでも入る（左から右に書くモンゴル文字とパスパ文字は、`rtl` では、裏返す区切りとして断る数に入る）。乱数の並びは書体ごとに違うが、既定の `--random 4` では薄い（つなぎの `isol` やヘブライ文字の入れ替えは、書体によっては
//!     1 度も当たらない）ので、照らしの記録には 30 以上で流す。ヘブライ文字の合成済みの字は、`GPOS` の `mark` が当たらない書体だけの道で、手元では
//!     Arial Unicode だけが通る（`morx` がなく、`GPOS` にヘブライ文字の組がない）。
//!   - 終わりに、[`CURSIVE`] と [`RTL_MORE`] の文字ごとに、比べた書体と入力の数を、`morx` のない書体とある書体に分けて出す（[`script_line`]）。つなぎの形も記号の
//!     位置も、`morx` のある書体ではその表が決めるので、OpenType の組版を確かめたことにならない。`morx` のない書体の入力が 0 の文字は、名前を並べる
//!     （つなぎに関わらない字〔[`ALONE`]〕だけの入力は数えない。モンゴル文字とパスパ文字は、sumie と比べるなら、左から右の分だけ）：
//!     ソグド・ウイグル（古）・ホラズムの文字などは、システムと Office の書体では LastResort だけが持ち、組み立てた書体で見るしかない。
//!   - `--method ot` で見えるのは鏡の字まで：足した字の並びは裏返しても変わらない書体がほとんどなので、GSUB・GPOS を読む順の誤りは `ot-diff`
//!     で見る。
//!   - `--method aat` で見えるのは `morx` まで（右から左の字と `kerx` の両方を持つシステムの書体は Arial Hebrew だけで、方式を決めた入力には
//!     記号がない）。
//! - `--items`（`--method auto` だけ）：文の途中を切り出した区切りとして、前後の字と文字の種類を渡した入力も足す（[`cut_items`]）。区切りの境を越える
//!   つなぎと、約物・数字だけの区切り（向きが文字の種類と逆のとき、裏返すかが分かれる）は、これがないと見えない。前後の字が違うごとに `hb-shape`
//!   を起こすので、時間がかかる。
//! - 字の並びを裏返して組む区切り（向きが、文字の種類の本来の向きと逆のもの）は、sumie がまだ組まないので、比べずに数だけ出す。
//! - 右から左と縦は `--base hb` を正にする（harfrust だけ違うもの。どちらが Chrome と同じかは見ていない）
//!   - 右から左：インドの文字の記号の並ぶ順（NotoSans の Kannada・Tirhuta・Malayalam、Tamil・Grantha Sangam MN。もともと左から右に書く文字）と、
//!     SF・New York の一部（数字用など）の送り。ヘブライの記号の横のずれ（Arial Hebrew・Raanana・New Peninim MT など）は、向きを渡さなくても違う。
//!   - 縦：縦の送りの表（`vmtx`）のない書体の送りを、harfrust は 1 em、`hb-shape` は「上 ＋ 下」にする（`tests/fonts/resvg/` では Yellowtail と
//!     CFF-and-SBIX）。縦に置く結合の記号の横のずれも違う（ヘブライ・キリルの文字。M PLUS 1p・NotoMono）。
//! - 相手は 3 つ。`--against harfrust`：正と同じもの（上の確かめ用）。`--against hb`：手元の `hb-shape`（この道具の組み立て方＝書体の番号・文字の種類・言語・feature・まとまりの数え方が
//!   合っているかの確かめ）。`--against sumie`：sumie の `fuzzing::shape_run`。
//! - `--method ot`・`aat`（`--against sumie` だけ）：組版の方式を決めて照らす。使わない方の表を隠した書体（[`hide_tables`]）を両方に
//!   渡し、入力は正規化も並べ替えもかからない字（[`PLAIN`]。結合の記号・見えない字・右から左の字を除く）だけにする。`ot` と
//!   `auto` には、正規化で形の変わらない「字＋結合の記号」の並び（[`marked_texts`]）も足す。GPOS のない書体では、記号（送りが 0 の字形）のずれだけは比べず、`aat` で
//!   `kerx` のない書体では、GDEF の記号の字形の送りとずれを比べない（どちらも、記号を形の大きさから置くのは組む本体。`auto` が比べる）。
//! - 入力：書体の cmap にある字の乱数の並び（種つき。文字の種類ごと）と、言語ごとの短い文（書体が全部の字を持つものだけ）。
//!   それぞれ、既定の feature と、カーニングなし・合字なしで組む。
//! - 書体の写しを一時フォルダに作る（終われば消す）。途中で落とすと残るので、手で消す。
//! - 出力：入力ごとの違いを JSON の行で `--out` に書き、書体と種類ごとの数を出す。違いがあれば終わりの状態は 1。正が音節で組む文字に補う点線の丸（U+25CC。
//!   sumie は補わない：既知の差）を除けば同じ違いは、種類「点線の丸だけ」に分ける（丸と同じまとまりの字形のずれだけは見ない。文に U+25CC があれば、分けない）。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use harfrust::{Feature, FontRef, Language, ShapeOptions, ShaperData, ShaperInstance, Tag, UnicodeBuffer, Variation};
use skrifa::MetadataProvider as _;
use skrifa::string::StringId;
use sumie::fuzzing::{
    AatInput, Check, ShapeInput, ShapeMethod, ShapedGlyph, aat_shape, font_face_info, shape_run, unicode_normalize,
};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::jsonl::Line;

use crate::check_aat::glyph_classes;
use crate::inject::face_count;
use crate::json::Json;
use crate::oracle::{SYSTEM_FONT_DIRS, font_files};

/// 組んだ字形 1 つ（書体の単位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shaped {
    pub glyph: u32,
    /// まとまりの始めの字（符号位置の番号）
    pub cluster: u32,
    pub advance: [i32; 2],
    pub offset: [i32; 2],
}

/// 組む向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// 文字の種類から決める（HarfBuzz の推し量り）
    #[default]
    Auto,
    Ltr,
    Rtl,
    /// 上から下（縦書き）
    Ttb,
}

impl Direction {
    /// `--<name>` の値。
    pub fn parse(name: &str, value: &str) -> Result<Self, String> {
        Ok(match value {
            "auto" => Self::Auto,
            "ltr" => Self::Ltr,
            "rtl" => Self::Rtl,
            "ttb" => Self::Ttb,
            o => return Err(format!("{name} は auto・ltr・rtl・ttb（{o} は知らない）")),
        })
    }

    pub fn harfrust(self) -> Option<harfrust::Direction> {
        match self {
            Self::Auto => None,
            Self::Ltr => Some(harfrust::Direction::LeftToRight),
            Self::Rtl => Some(harfrust::Direction::RightToLeft),
            Self::Ttb => Some(harfrust::Direction::TopToBottom),
        }
    }

    /// `hb-shape` の引数。
    pub fn hb(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Ltr => Some("--direction=ltr"),
            Self::Rtl => Some("--direction=rtl"),
            Self::Ttb => Some("--direction=ttb"),
        }
    }
}

/// 組む入力。
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub text: String,
    /// 区切りの前と後ろの字（つなぎの形が見る。字形は出ない）
    pub before: String,
    pub after: String,
    /// 文字の種類の札（ISO 15924。空なら字から推し量る）
    pub script: String,
    /// BCP 47（空なら渡さない）
    pub lang: String,
    pub features: Vec<(String, u32)>,
    pub variations: Vec<(String, f32)>,
    /// `trak` に渡す大きさ
    pub point_size: Option<f32>,
    pub direction: Direction,
}

/// 書体 1 つ。
pub struct Face<'a> {
    pub file: &'a Path,
    pub index: u32,
    pub bytes: &'a Arc<Vec<u8>>,
}

/// 組版の相手。
pub trait Engine: Sync {
    /// 入力ごとの字形の並び。この相手が扱わない書体なら `None`（理由は相手ごと）。
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String>;
}

fn tag_bytes(s: &str) -> [u8; 4] {
    let mut t = [b' '; 4];
    for (d, b) in t.iter_mut().zip(s.bytes()) {
        *d = b;
    }
    t
}

fn tag(s: &str) -> Tag {
    Tag::new(&tag_bytes(s))
}

/// harfrust（正）。
pub struct Harfrust;

impl Engine for Harfrust {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String> {
        let font = FontRef::from_index(face.bytes, face.index).map_err(|e| format!("書体を読めない：{e}"))?;
        let data = ShaperData::new(&font);
        let one = |input: &Input| {
            let vars = input.variations.iter().map(|(t, v)| Variation { tag: tag(t), value: *v });
            let instance = ShaperInstance::from_variations(&font, vars);
            let shaper = data.shaper(&font).instance(Some(&instance)).build();
            let mut buffer = UnicodeBuffer::new();
            for (i, c) in input.text.chars().enumerate() {
                buffer.add(c, i as u32);
            }
            if let Ok(l) = input.lang.parse::<Language>() {
                buffer.set_language(l);
            }
            if let Some(s) =
                harfrust::Script::from_iso15924_tag(tag(&input.script)).filter(|_| !input.script.is_empty())
            {
                buffer.set_script(s);
            }
            buffer.set_pre_context(&input.before);
            buffer.set_post_context(&input.after);
            buffer.guess_segment_properties();
            if let Some(d) = input.direction.harfrust() {
                buffer.set_direction(d);
            }
            let features: Vec<Feature> = input.features.iter().map(|(t, v)| Feature::new(tag(t), *v, ..)).collect();
            let out = shaper.shape(buffer, ShapeOptions::new().features(&features).point_size(input.point_size));
            out.glyph_infos()
                .iter()
                .zip(out.glyph_positions())
                .map(|(g, p)| Shaped {
                    glyph: g.glyph_id,
                    cluster: g.cluster,
                    advance: [p.x_advance, p.y_advance],
                    offset: [p.x_offset, p.y_offset],
                })
                .collect()
        };
        Ok(Some(inputs.iter().map(one).collect()))
    }
}

/// 手元の `hb-shape`（道具の確かめ）。同じ feature・軸の入力をまとめて、1 度の起動で組む。
pub struct HbShape;

impl Engine for HbShape {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String> {
        hb_shape(face, inputs, &[]).map(Some)
    }
}

/// 入力の、文のほかの全部を渡す `hb-shape` の引数。同じ引数の入力は、1 度の起動で組む。
fn hb_args(p: &Input) -> Vec<String> {
    let mut args: Vec<String> = p.direction.hb().into_iter().map(String::from).collect();
    if !p.lang.is_empty() {
        args.push(format!("--language={}", p.lang));
    }
    if !p.script.is_empty() {
        args.push(format!("--script={}", p.script));
    }
    // 番号で渡す（字のままだと、ロケールが UTF-8 でないときに断られる）
    for (name, value) in [("before", &p.before), ("after", &p.after)] {
        if !value.is_empty() {
            let list: Vec<String> = value.chars().map(|c| format!("{:X}", u32::from(c))).collect();
            args.push(format!("--unicodes-{name}={}", list.join(",")));
        }
    }
    if !p.features.is_empty() {
        let f: Vec<String> = p.features.iter().map(|(t, v)| format!("{t}={v}")).collect();
        args.push(format!("--features={}", f.join(",")));
    }
    if !p.variations.is_empty() {
        let v: Vec<String> = p.variations.iter().map(|(t, v)| format!("{t}={v}")).collect();
        args.push(format!("--variations={}", v.join(",")));
    }
    args.extend(p.point_size.map(|s| format!("--font-ptem={s}")));
    args
}

/// `hb-shape` で組む。`extra` は足す引数。
pub fn hb_shape(face: &Face<'_>, inputs: &[Input], extra: &[&str]) -> Result<Vec<Vec<Shaped>>, String> {
    let mut groups: BTreeMap<Vec<String>, Vec<usize>> = BTreeMap::new();
    for (i, p) in inputs.iter().enumerate() {
        groups.entry(hb_args(p)).or_default().push(i);
    }
    let mut out = vec![Vec::new(); inputs.len()];
    for (own, ids) in groups {
        let mut c = Command::new("hb-shape");
        c.args(["--output-format=json", "--no-glyph-names", "--text-file=-"]).args(extra);
        c.arg(format!("--face-index={}", face.index)).args(own);
        let mut child = c
            .arg(face.file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("hb-shape：{e}"))?;
        // 1 行が 1 つの入力（入力に改行はない）
        let text: String = ids.iter().map(|i| format!("{}\n", inputs[*i].text)).collect();
        let mut stdin = child.stdin.take().ok_or("hb-shape の入力がない")?;
        let writer = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, text.as_bytes()));
        let got = child.wait_with_output().map_err(|e| format!("hb-shape：{e}"))?;
        writer.join().map_err(|_| "hb-shape に書けない")?.map_err(|e| format!("hb-shape：{e}"))?;
        if !got.status.success() {
            return Err(format!("hb-shape が失敗した：{}（{}）", face.file.display(), got.status));
        }
        let got = String::from_utf8_lossy(&got.stdout).into_owned();
        let lines: Vec<&str> = got.lines().collect();
        if lines.len() != ids.len() {
            return Err(format!("hb-shape の行の数が違う（{} と {}）", lines.len(), ids.len()));
        }
        for (i, l) in ids.iter().zip(lines) {
            let n = |g: &Json, k: &str| g.get(k).and_then(Json::num).unwrap_or(0.0);
            // 字形が 1 つも残らないと、空の行になる
            if l.is_empty() {
                continue;
            }
            out[*i] = Json::parse(l)?
                .arr()
                .iter()
                .map(|g| Shaped {
                    glyph: n(g, "g") as u32,
                    cluster: n(g, "cl") as u32,
                    advance: [n(g, "ax") as i32, n(g, "ay") as i32],
                    offset: [n(g, "dx") as i32, n(g, "dy") as i32],
                })
                .collect();
        }
    }
    Ok(out)
}

/// sumie がまだ組まない文（字の並びを裏返して組む区切り）の印。比べずに数える。
const LATER: Shaped = Shaped { glyph: u32::MAX, cluster: 0, advance: [0; 2], offset: [0; 2] };

const ITEMS_REFUSED: &str = "sumie は、方式を決めた照らしでは、前後の字と文字の種類を受け取らない";

/// sumie の組版（`fuzzing::shape_run`）。方式を選べる。登録で飛ばす書体は扱わない。
pub struct Sumie {
    pub method: ShapeMethod,
}

impl Sumie {
    /// 組める向きか（組めない向きは、黙って左から右に組まずに誤りにする）。`GSUB`・`GPOS` だけの照らし（`ot`）の右から左は、`ot-diff` で見る。
    fn takes(&self, direction: Direction) -> Result<(), String> {
        match direction {
            Direction::Auto | Direction::Ltr => Ok(()),
            Direction::Rtl if self.method != ShapeMethod::OpenType => Ok(()),
            _ => Err(format!("sumie は、方式 {:?} で向き {direction:?} をまだ受け取らない", self.method)),
        }
    }
}

impl Engine for Sumie {
    fn shape(&self, face: &Face<'_>, inputs: &[Input]) -> Result<Option<Vec<Vec<Shaped>>>, String> {
        let source = FontSource { key: FontKey([0; 32]), data: Arc::clone(face.bytes) as _ };
        let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("集まり：{e:?}"))?;
        let Some(no) = (0..set.faces().len()).find(|&k| font_face_info(&set, k).is_some_and(|i| i.index == face.index))
        else {
            return Ok(None);
        };
        let font = FontRef::from_index(face.bytes, face.index).map_err(|e| format!("書体：{e}"))?;
        let map = font.charmap();
        let has = |c: char| map.map(c).is_some();
        let one = |input: &Input| {
            self.takes(input.direction)?;
            let auto = self.method == ShapeMethod::Auto;
            if !(auto || input.before.is_empty() && input.after.is_empty() && input.script.is_empty()) {
                return Err(ITEMS_REFUSED.into());
            }
            let rtl = input.direction == Direction::Rtl;
            let features: Vec<([u8; 4], u32)> = input.features.iter().map(|(t, v)| (tag_bytes(t), *v)).collect();
            let variations: Vec<([u8; 4], f32)> = input.variations.iter().map(|(t, v)| (tag_bytes(t), *v)).collect();
            let (text, lang) = (input.text.as_str(), input.lang.as_str());
            let mut out = Vec::new();
            let mut push = |g: ShapedGlyph| {
                out.push(Shaped { glyph: g.glyph, cluster: g.cluster, advance: g.advance, offset: g.offset });
            };
            let shaped = if rtl && !auto {
                // 左から右に書く文字は、字の並びを裏返して、本来の向きで組む
                let mut own = RTL_PLAIN.iter().chain(RTL_JOINED).copied().chain(RTL_MORE.iter().map(|r| r.1));
                let native = own.any(|(lo, hi)| text.chars().any(|c| (lo..=hi).contains(&(c as u32))));
                let point_size = input.point_size.map(f64::from);
                let (features, classes) = (&features[..], &[][..]);
                let text = &text.chars().map(|c| mirrored(c, has)).collect::<String>();
                let input = AatInput { text, features, lang, classes, point_size, rtl: native, turned: !native };
                Ok(aat_shape(&set, no, &input, &sumie::Never, &mut push).check == Check::Ok)
            } else {
                let (features, variations, point_size) = (&features[..], &variations[..], input.point_size);
                let input = ShapeInput {
                    text,
                    lang,
                    features,
                    variations,
                    point_size,
                    method: self.method,
                    rtl: (input.direction != Direction::Auto).then_some(rtl),
                    script: Some(input.script.as_str()).filter(|s| !s.is_empty()).map(tag_bytes),
                    before: &input.before,
                    after: &input.after,
                };
                shape_run(&set, no, &input, &mut push)
            };
            match shaped {
                Ok(true) => Ok(out),
                // 字の並びを裏返して組む区切り
                Err(sumie::Error::Unsupported(sumie::Unsupported {
                    feature: sumie::Feature::NotYet(sumie::Later::Direction),
                    ..
                })) if self.method == ShapeMethod::Auto => Ok(vec![LATER]),
                Ok(false) => Err(format!("sumie は、方式 {:?} をまだ組めないか、組版の頭打ちに当たった", self.method)),
                Err(e) => Err(format!("sumie の組版：{e:?}")),
            }
        };
        inputs.iter().map(one).collect::<Result<_, _>>().map(Some)
    }
}

/// 鏡の字の多い範囲（矢印・数学・囲みの字）。AAT の右から左の入力から外す：[`mirrored`] が替えるのは括弧だけなので。
const MIRRORS: &[(u32, u32)] = &[(0x2190, 0x23ff), (0x2460, 0x27bf)];

/// 右から左に組むときの鏡の字（書体にあれば）。AAT の口は替えないので、渡す前に替える（替えるのは単位 H）。[`PLAIN`] の、[`MIRRORS`] のほかの字の分だけ。
fn mirrored(c: char, has: impl Fn(char) -> bool) -> char {
    let pairs = [
        "()", "<>", "[]", "{}", "«»", "‹›", "⁅⁆", "⁽⁾", "₍₎", "〈〉", "《》", "「」", "『』", "【】", "〔〕", "〖〗",
        "〘〙", "〚〛",
    ];
    let other = pairs.iter().find_map(|p| {
        let mut p = p.chars();
        let (a, b) = (p.next()?, p.next()?);
        if c == a { Some(b) } else { (c == b).then_some(a) }
    });
    other.filter(|&o| has(o)).unwrap_or(c)
}

/// `method` で使わない組版の表を隠した書体（隠す表がなければそのまま）。表の一覧の名前の終わりの 1 文字を次の文字に変えるだけ：一覧の
/// 名前の順が崩れない（隣の名前が、ちょうど次の名前のときだけ同じ名前が並ぶが、そんな表はない）。`kern` は形で見分ける。
fn hide_tables(file: &Arc<Vec<u8>>, index: u32, method: ShapeMethod) -> Arc<Vec<u8>> {
    let number = |at: usize, n: usize| {
        file.get(at..at + n).map_or(0, |b| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b)))
    };
    let head = if file.starts_with(b"ttcf") { number(12 + 4 * index as usize, 4) } else { 0 };
    let mut rows = Vec::new();
    for row in (0..number(head + 4, 2)).map(|k| head + 12 + 16 * k) {
        // Apple の `kern` の版は 32 ビットの 1.0、OpenType の `kern` は 16 ビットの 0
        let apple = number(number(row + 8, 4), 2) != 0;
        let hide = match (method, file.get(row..row + 4).unwrap_or(&[])) {
            (ShapeMethod::OpenType, b"morx" | b"mort" | b"kerx" | b"trak") => true,
            (ShapeMethod::OpenType, b"kern") => apple,
            (ShapeMethod::Aat, b"GSUB" | b"GPOS") => true,
            (ShapeMethod::Aat, b"kern") => !apple,
            _ => false,
        };
        if hide {
            rows.push(row);
        }
    }
    if rows.is_empty() {
        return Arc::clone(file);
    }
    let mut copy = Vec::clone(file);
    for row in rows {
        copy[row + 3] += 1;
    }
    Arc::new(copy)
}

/// 違いの種類（初めに違ったものだけ。字形が違えば、あとは比べても意味がない）。
pub fn difference(a: &[Shaped], b: &[Shaped]) -> Option<&'static str> {
    let ne = |f: fn(&Shaped) -> [i64; 2]| a.iter().map(f).ne(b.iter().map(f));
    if ne(|g| [i64::from(g.glyph), 0]) {
        Some("字形")
    } else if ne(|g| [i64::from(g.cluster), 0]) {
        Some("まとまり")
    } else if ne(|g| g.advance.map(i64::from)) {
        Some("送り")
    } else if ne(|g| g.offset.map(i64::from)) {
        Some("ずれ")
    } else {
        None
    }
}

/// 言語ごとの短い文（書体が全部の字を持つときだけ使う）。
const SAMPLES: &[(&str, &str)] = &[
    ("en", "AVATAR Tofu office fi ffl We To. 1/2 0123"),
    ("de", "Größe Übermaß „Zitat“"),
    ("tr", "fi Iğdır ışık İstanbul"),
    ("ro", "ştiinţă știință"),
    ("vi", "Tiếng Việt Nguyễn"),
    ("el", "Ελληνικά Ὅμηρος ΑΥΤΟ"),
    ("ru", "Съешь ещё этих булок"),
    ("sr", "Србија бгдпт"),
    ("ja", "漢字かなカナ「直骨」、。辻葛"),
    ("zh-Hans", "汉字直骨「角」，。"),
    ("ko", "한글 직골 漢字"),
    ("ar", "السلام عليكم ١٢٣"),
    ("he", "שָׁלוֹם עולם"),
    ("hi", "हिन्दी क्षत्रिय"),
    ("th", "ภาษาไทย ที่นี่"),
    ("", "e\u{301}\u{323} a\u{30a} x\u{332}y q\u{308}"),
];

/// 乱数の並びを作る字の範囲（1 つの並びの中で文字の種類を混ぜない。混ぜると、区切り方の違いを組版の違いと取り違える）。
const RANGES: &[(u32, u32)] = &[
    (0x21, 0x7e),
    (0xa1, 0x24f),
    (0x370, 0x3ff),
    (0x400, 0x52f),
    (0x590, 0x5ff),
    (0x600, 0x6ff),
    (0x900, 0x97f),
    (0xe00, 0xe7f),
    (0x1e00, 0x1eff),
    (0x3041, 0x30ff),
    (0x4e00, 0x9fff),
    (0xac00, 0xd7a3),
];

/// 正規化も並べ替えもかからない字の範囲（方式を決めて照らすとき。合成済みの字は入れ、結合の記号・見えない字・右から左の字・組み方の
/// 特別な文字の種類は入れない）。文字の種類ごとに分ける。
const PLAIN: &[(u32, u32)] = &[
    (0x21, 0x7e),
    (0xae, 0x24f),
    (0x250, 0x2ff),
    (0x388, 0x3ff),
    (0x400, 0x482),
    (0x48a, 0x52f),
    (0x531, 0x556),
    (0x561, 0x587),
    (0x10d0, 0x10fa),
    (0x13a0, 0x13f5),
    (0x1e00, 0x1eff),
    (0x1f00, 0x1ffe),
    (0x2010, 0x2027),
    (0x2030, 0x205e),
    (0x2070, 0x209c),
    (0x20a0, 0x20c0),
    (0x2100, 0x218b),
    (0x2190, 0x23ff),
    (0x2460, 0x27bf),
    (0x3041, 0x3096),
    (0x309b, 0x30ff),
    (0x4e00, 0x9fff),
    (0xac00, 0xd7a3),
];

/// 右から左に書く字の範囲（方式を決めて `rtl` で照らすとき、[`PLAIN`] に足す。結合の記号のない所だけ）：ヘブライ・ターナ。
const RTL_PLAIN: &[(u32, u32)] = &[(0x5d0, 0x5ea), (0x780, 0x7a5)];

/// つながる字（アラビア文字）の範囲。`morx` のある書体にだけ足す：つなぎの形は書体の表が決めるので、方式の照らしだけで比べられる。macOS の
/// 書体のヘブライ・ターナの `morx`・`kerx` には向きで結果の変わるものがなく、この字がないと、表を逆に読む組版でも違いが出ない。
/// `morx` のない書体では、組む側がつなぎの形を決めるので、方式の照らしには入れない。
const RTL_JOINED: &[(u32, u32)] = &[(0x621, 0x63a), (0x641, 0x64a), (0x671, 0x6d3)];

/// 方式を決めない `rtl` で [`RANGES`] に足す、文字の種類の札と範囲：[`RANGES`] にない、右から左に書く文字の全部（[`CURSIVE`] にあるものは、字ごとに
/// 記号の付く並びで足すので、ここには、`Syrc` と `Nkoo` だけ）と、右から左にも書くティフナグ（`rtla` を持つただ 1 つのシステムの書体が
/// NotoSansTifinagh）・古イタリア文字（`rtlm`）・ルーン文字。古ハンガリー文字は `ltrm` を持つ。ふつうの向きの入力には足さない（乱数の並びが変わらないように）。
const RTL_MORE: &[(&str, (u32, u32))] = &[
    ("Syrc", (0x710, 0x72f)),
    ("Nkoo", (0x7ca, 0x7ea)),
    ("Tfng", (0x2d30, 0x2d67)),
    ("Ital", (0x10300, 0x10323)),
    ("Samr", (0x800, 0x82d)),
    ("Cprt", (0x10800, 0x1083f)),
    ("Armi", (0x10840, 0x10855)),
    ("Palm", (0x10860, 0x10876)),
    ("Nbat", (0x10880, 0x1089e)),
    ("Hatr", (0x108e0, 0x108f5)),
    ("Phnx", (0x10900, 0x10915)),
    ("Lydi", (0x10920, 0x10939)),
    ("Sidt", (0x10940, 0x10959)),
    ("Mero", (0x10980, 0x1099f)),
    ("Merc", (0x109a0, 0x109b7)),
    ("Khar", (0x10a00, 0x10a3f)),
    ("Sarb", (0x10a60, 0x10a7c)),
    ("Narb", (0x10a80, 0x10a9c)),
    ("Avst", (0x10b00, 0x10b35)),
    ("Prti", (0x10b40, 0x10b55)),
    ("Phli", (0x10b60, 0x10b72)),
    ("Orkh", (0x10c00, 0x10c48)),
    ("Hung", (0x10c80, 0x10cf2)),
    ("Gara", (0x10d4a, 0x10d85)),
    ("Yezi", (0x10e80, 0x10eb1)),
    ("Sogo", (0x10f00, 0x10f27)),
    ("Elym", (0x10fe0, 0x10ff6)),
    ("Mend", (0x1e800, 0x1e8d6)),
    ("Runr", (0x16a0, 0x16ea)),
];

/// [`RTL_MORE`] のうち、どちらの向きの区切りでも、その向きのまま組む文字。`ltr` にも足す。
const EITHER_WAY: [&str; 4] = ["Tfng", "Ital", "Hung", "Runr"];

/// 続けて書く文字と、右から左に書いて記号の多い 2 つ（ヘブライ・ターナ）：札・字・結合の記号の範囲。
struct Cursive {
    script: &'static str,
    letters: &'static [(u32, u32)],
    marks: &'static [(u32, u32)],
}

const fn cursive(script: &'static str, letters: &'static [(u32, u32)], marks: &'static [(u32, u32)]) -> Cursive {
    Cursive { script, letters, marks }
}

/// 字ごとに記号の付く並びを作る文字（[`item_texts`]）。`Sogd`・`Ougr`・`Chrs` のほかは、システムの Noto Sans に 1 書体ずつある。
const CURSIVE: &[Cursive] = &[
    cursive(
        "Arab",
        // 表示形（U+FB50〜FEFF）は、つなぎを当てないので入れない
        &[
            (0x621, 0x63a),
            (0x641, 0x64a),
            (0x671, 0x6d3),
            (0x750, 0x77f),
            (0x870, 0x887),
            (0x889, 0x88e),
            (0x8a0, 0x8c8),
        ],
        &[
            (0x610, 0x61a),
            (0x64b, 0x65f),
            (0x670, 0x670),
            (0x6d6, 0x6dc),
            (0x6df, 0x6e4),
            (0x6e7, 0x6e8),
            (0x6ea, 0x6ed),
            (0x8ca, 0x8ff),
        ],
    ),
    cursive(
        "Hebr",
        &[(0x5d0, 0x5ea), (0x5ef, 0x5f2)],
        &[(0x591, 0x5bd), (0x5bf, 0x5bf), (0x5c1, 0x5c2), (0x5c4, 0x5c5), (0x5c7, 0x5c7)],
    ),
    cursive(
        "Syrc",
        &[(0x710, 0x710), (0x712, 0x72f), (0x74d, 0x74f), (0x860, 0x86a)],
        &[(0x711, 0x711), (0x730, 0x74a)],
    ),
    cursive("Thaa", &[(0x780, 0x7a5)], &[(0x7a6, 0x7b0)]),
    cursive("Nkoo", &[(0x7ca, 0x7ea)], &[(0x7eb, 0x7f3)]),
    cursive("Mand", &[(0x840, 0x858)], &[(0x859, 0x85b)]),
    cursive("Mani", &[(0x10ac0, 0x10ac7), (0x10ac9, 0x10ae4)], &[(0x10ae5, 0x10ae6)]),
    cursive("Phlp", &[(0x10b80, 0x10b91)], &[]),
    cursive("Rohg", &[(0x10d00, 0x10d23)], &[(0x10d24, 0x10d27)]),
    cursive("Sogd", &[(0x10f30, 0x10f45)], &[(0x10f46, 0x10f50)]),
    cursive("Ougr", &[(0x10f70, 0x10f81)], &[(0x10f82, 0x10f85)]),
    cursive("Chrs", &[(0x10fb0, 0x10fcb)], &[]),
    cursive("Adlm", &[(0x1e900, 0x1e943)], &[(0x1e944, 0x1e94a)]),
    // 記号の代わりに、異体字セレクタ
    cursive("Mong", &[(0x1820, 0x1878)], &[(0x180b, 0x180d), (0x180f, 0x180f)]),
    cursive("Phag", &[(0xa840, 0xa873)], &[]),
];

/// [`CURSIVE`] の字のうち、前とも後ろともつながらないもの（Joining_Type が U）。この字だけの入力では、つなぎを確かめたことにならない。
const ALONE: &[u32] = &[
    0x621, 0x674, 0x8ad, 0x861, 0x866, 0x10ac6, 0x10acb, 0x10acc, 0x10ae2, 0x10ae3, 0x10f45, 0x10fb1, 0x10fb7, 0x10fc0,
    0x10fc5, 0x10fc6, 0x10fc7, 0x10fc8, 0xa873,
];

/// 記号の順の規則ごとの、決まった文（どの向きでも、いつも足す。乱数の並びでは、当たらない書体がある）。
const MARK_ORDERS: &[&str] = &[
    // ヘブライ文字：クラスの置き換え（カマツ・ダゲシュ・シンの点）と、入れ替え（カマツかパタハ・シュワーかヒリク・メテグか下の記号）
    "\u{5e9}\u{5b8}\u{5bc}\u{5c1}",
    "\u{5e9}\u{5b8}\u{5b0}\u{5bd}",
    "\u{5dc}\u{5b7}\u{5b4}\u{5bd}\u{5dd}",
    "\u{5dc}\u{5b8}\u{5b4}\u{596}\u{5dd}",
    // アラビア文字：シャッダを母音の前へ、上のハムザをその前へ、下のハムザを先頭へ
    "\u{628}\u{64e}\u{651}",
    "\u{628}\u{64e}\u{651}\u{654}",
    "\u{628}\u{650}\u{654}\u{655}",
    // U+034F が並べ替えを止める・止めない
    "\u{628}\u{64e}\u{34f}\u{651}",
    "\u{628}\u{651}\u{34f}\u{64e}",
    "\u{5e9}\u{5b8}\u{34f}\u{5bc}",
];

/// 文の途中の区切り（`--items` で足す）：文字の種類・前の字・区切り・後ろの字。向きが文字の種類と逆のとき、`hb-shape` は並びを裏返して組むが、右から左の
/// 種類で、字がなく十進の数字か国旗のある区切りだけは裏返さない：裏返す誤りは、数字の対の詰めが順で変わる書体だけで見える（システムと Office の
/// 877 書体のうち 10 で、どれも `morx`。アラビアの数字で 79 のうち 14 で、どれも OpenType の、SF などの数字用。`kern` の表は、右から左でも見える順に
/// 読まれるので、誤っても同じになる）。国旗は、手元の書体ではどちらでも同じ絵になるので、組み立てた書体で見る。
///
/// 終わりの 4 つは、区切りの外を 5 字まで見る境：間の記号が 4 個ならつながり、5 個ならつながらない。
const ITEMS: &[(&str, &str, &str, &str)] = &[
    ("Hebr", "\u{5d0}", "174", ""),
    ("Hebr", "\u{5d0}", "174\u{5d1}", ""),
    ("Hebr", "\u{5d0}", ".\u{2019}", ""),
    ("Hebr", "", "(1)", "\u{5d0}"),
    ("Arab", "\u{628}", " \u{661}\u{662}", "\u{628}"),
    ("Arab", "\u{628}", "\u{640}\u{640}", "\u{628}"),
    ("Latn", "a", "(b)", ""),
    ("Latn", "a", "12", "b"),
    ("Zyyy", "\u{5d0}", "(12)!", ""),
    ("Arab", "\u{628}\u{64e}\u{64e}\u{64e}\u{64e}", "\u{628}", ""),
    ("Arab", "\u{628}\u{64e}\u{64e}\u{64e}\u{64e}\u{64e}", "\u{628}", ""),
    ("Arab", "", "\u{628}", "\u{64e}\u{64e}\u{64e}\u{64e}\u{628}"),
    ("Arab", "", "\u{628}", "\u{64e}\u{64e}\u{64e}\u{64e}\u{64e}\u{628}"),
];

/// `rtl` で [`SAMPLES`] に足す文：シリア文字の `init`・`medi`・`fina`・`med2`・`fin2`・`fin3` と、ティフナグの `rtla` が、どれも 1 度は当たる
/// （乱数の並びだけでは、当たる並びが出ないことがある。本家で 1 つずつ切って、形が変わることを確かめた）。次の 1 つは、右から左の字と
/// 並ぶ括弧（範囲ごとの並びでは、括弧が右から左の字と混ざらない）で、方式を決めた照らしにも入る。終わりは、`.SFNS-Regular` の `rtlm`。
const RTL_SAMPLES: &[(&str, &str)] = &[
    ("syr", "\u{717}\u{710} \u{715}\u{710} \u{712}\u{717}\u{710} \u{717}\u{710}\u{712} \u{715}\u{710}\u{712}"),
    ("syr", "\u{721}\u{720}\u{71f}\u{710} \u{715}\u{72a}\u{710} \u{712}\u{710}\u{72a}\u{710}\u{712}"),
    ("", "\u{2d5c}\u{2d49}\u{2d3c}\u{2d49}\u{2d4f}\u{2d30}\u{2d56}"),
    ("he", "(\u{5d0}\u{5d1}\u{5d2}) [\u{5d3}] <\u{5d4}>"),
    ("", "\u{221a}(\u{221a}"),
];

/// 書体が 2 字以上持つ [`CURSIVE`] の文字ごとに、記号が 0〜3 個ずつ付いた字の並び `count` 個（札つき）。ときどき、つなぐ字・切る字・並べ替えを
/// 止める字も挟む。
fn item_texts(map: &skrifa::charmap::Charmap<'_>, count: usize, rng: &mut ChaCha) -> Vec<(&'static str, Vec<char>)> {
    let has = |list: &[(u32, u32)]| -> Vec<char> {
        let all = list.iter().flat_map(|r| r.0..=r.1).filter_map(char::from_u32);
        all.filter(|&c| map.map(c).is_some()).collect()
    };
    let mut out = Vec::new();
    for c in CURSIVE {
        let (letters, marks) = (has(c.letters), has(c.marks));
        if letters.len() < 2 {
            continue;
        }
        for _ in 0..count {
            let mut text = Vec::new();
            for _ in 0..rng.range(1, 6) {
                text.extend(rng.pick(&letters));
                for _ in 0..*rng.pick(&[0, 0, 1, 2, 2, 3]).expect("空でない") {
                    text.extend(rng.pick(&marks));
                    if rng.chance(1, 16) {
                        text.push('\u{34f}');
                    }
                }
                if rng.chance(1, 12) {
                    text.extend(rng.pick(&['\u{200d}', '\u{200c}']));
                }
            }
            out.push((c.script, text));
        }
    }
    out
}

/// `--items` の入力：[`item_texts`] の並びを 2 か所で切った真ん中と、[`ITEMS`]。
fn cut_items(map: &skrifa::charmap::Charmap<'_>, count: usize, rng: &mut ChaCha) -> Vec<Input> {
    let texts = item_texts(map, count, rng);
    let mut out: Vec<Input> = Vec::new();
    for (script, text) in texts.into_iter().filter(|(_, t)| t.len() > 1) {
        let from = rng.below(text.len() as u64) as usize;
        let to = rng.range(from as u64 + 1, text.len() as u64) as usize;
        let part = |r: &[char]| r.iter().collect::<String>();
        out.push(Input {
            text: part(&text[from..to]),
            before: part(&text[..from]),
            after: part(&text[to..]),
            script: script.into(),
            ..Input::default()
        });
    }
    for (script, before, text, after) in ITEMS.iter().filter(|i| i.2.chars().all(|c| map.map(c).is_some())) {
        let [script, before, text, after] = [script, before, text, after].map(|s| s.to_string());
        out.push(Input { text, before, after, script, ..Input::default() });
    }
    out
}

/// 向きを決めたときに、[`RANGES`]・[`PLAIN`] に足す範囲。
fn extra_ranges(method: ShapeMethod, direction: Direction, morx: bool) -> Vec<(u32, u32)> {
    match (direction, method) {
        (Direction::Rtl, ShapeMethod::Auto) => RTL_MORE.iter().map(|r| r.1).collect(),
        (Direction::Ltr, ShapeMethod::Auto) => {
            RTL_MORE.iter().filter(|r| EITHER_WAY.contains(&r.0)).map(|r| r.1).collect()
        }
        (Direction::Rtl, _) => [RTL_PLAIN, if morx { RTL_JOINED } else { &[] }].concat(),
        _ => Vec::new(),
    }
}

fn is_plain(c: char) -> bool {
    c == ' ' || (0x3001..=0x3029).contains(&(c as u32)) || PLAIN.iter().any(|r| (r.0..=r.1).contains(&(c as u32)))
}

/// 字に結合の記号（U+0300〜036F）が 1〜3 個ずつ付く並び。正規化で形が変わらないもの（分解しても合成しても同じ）だけを選ぶ。
fn marked_texts(map: &skrifa::charmap::Charmap<'_>, count: usize, rng: &mut ChaCha) -> Vec<String> {
    let has = |list: &[(u32, u32)]| -> Vec<char> {
        let all = list.iter().flat_map(|r| r.0..=r.1).filter_map(char::from_u32);
        all.filter(|&c| c != '\u{34f}' && map.map(c).is_some()).collect()
    };
    let bases = has(&[(0x41, 0x5a), (0x61, 0x7a), (0x250, 0x2a8), (0x3b1, 0x3c9), (0x430, 0x44f)]);
    let marks = has(&[(0x300, 0x36f)]);
    if bases.is_empty() || marks.is_empty() {
        return Vec::new();
    }
    let same = |c: &[char]| {
        [false, true].iter().all(|&compose| {
            let mut out = Vec::new();
            unicode_normalize(c, compose, &mut |c| out.push(c)).is_ok() && out == c
        })
    };
    let mut out = Vec::new();
    for _ in 0..count {
        let mut text = Vec::new();
        for _ in 0..200 {
            let mut one = vec![*rng.pick(&bases).expect("空でない")];
            for _ in 0..rng.range(1, 3) {
                one.push(*rng.pick(&marks).expect("空でない"));
            }
            if same(&one) {
                text.extend(one);
                if text.len() > 6 {
                    break;
                }
            }
        }
        if !text.is_empty() {
            out.push(text.into_iter().collect());
        }
    }
    out
}

/// 書体の名前の表の印（FNV-1a）。
fn name_hash(font: &FontRef<'_>) -> u64 {
    let name = font.table_data(Tag::new(b"name"));
    let bytes = name.as_ref().map_or(&[][..], |d| d.as_bytes());
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// 終わりの行で数える文字：[`CURSIVE`] と [`RTL_MORE`] の札と、字の範囲。
fn counted_scripts() -> Vec<(&'static str, &'static [(u32, u32)])> {
    let cursive = CURSIVE.iter().map(|c| (c.script, c.letters));
    let more = RTL_MORE.iter().filter(|m| CURSIVE.iter().all(|c| c.script != m.0));
    cursive.chain(more.map(|m| (m.0, std::slice::from_ref(&m.1)))).collect()
}

/// 1 書体で、相手と比べた入力の数：全部と、[`counted_scripts`] の文字ごと。比べた入力だけを足す（相手が断った入力は足さない）。
#[derive(Debug, Clone)]
struct Counted {
    /// 組版を `morx` が決める書体か
    morx: bool,
    inputs: usize,
    scripts: Vec<usize>,
}

impl Counted {
    fn new(morx: bool) -> Self {
        Self { morx, inputs: 0, scripts: vec![0; counted_scripts().len()] }
    }

    fn add(&mut self, input: &Input) {
        self.inputs += 1;
        for (n, (_, letters)) in self.scripts.iter_mut().zip(counted_scripts()) {
            let within = |c: char| {
                let c = u32::from(c);
                letters.iter().any(|r| (r.0..=r.1).contains(&c)) && !ALONE.contains(&c)
            };
            *n += usize::from(input.text.chars().any(within));
        }
    }
}

/// 文字ごとの「書体・入力」の数の行：`morx` のない書体と、ある書体。`morx` のない書体の入力が 0 の文字は、名前を並べる。
fn script_line(faces: &[Counted]) -> String {
    let of = |k: usize, morx: bool| {
        let all = faces.iter().filter(move |f| f.morx == morx).filter_map(move |f| f.scripts.get(k));
        all.filter(|&&n| n > 0).fold((0usize, 0usize), |(faces, inputs), n| (faces + 1, inputs + n))
    };
    let (mut seen, mut none) = ([Vec::new(), Vec::new()], Vec::new());
    for (k, (script, _)) in counted_scripts().into_iter().enumerate() {
        for (list, morx) in seen.iter_mut().zip([false, true]) {
            match of(k, morx) {
                (0, _) if !morx => none.push(script),
                (0, _) => {}
                (faces, inputs) => list.push(format!("{script} {faces}・{inputs}")),
            }
        }
    }
    let join = |list: &[String]| if list.is_empty() { "なし".into() } else { list.join("、") };
    let none = if none.is_empty() { "なし".into() } else { none.join("・") };
    format!(
        "続けて書く文字と右から左の文字（書体・入力）：morx のない書体 {}。morx の書体 {}。morx のない書体の入力が 0 で、OpenType の組版を確かめていない文字：{none}",
        join(&seen[0]),
        join(&seen[1])
    )
}

/// 書体 1 つの入力：文と乱数の並び（`ot` と `auto` なら記号の付く並びも）のそれぞれに、既定・カーニングなし・合字なしを当てる。
fn inputs_for(
    font: &FontRef<'_>,
    random: usize,
    seed: u64,
    method: ShapeMethod,
    direction: Direction,
    items: bool,
) -> Vec<Input> {
    let map = font.charmap();
    let (plain, marked) = (method != ShapeMethod::Auto, method != ShapeMethod::Aat);
    let extra = extra_ranges(method, direction, font.table_data(Tag::new(b"morx")).is_some());
    let fits = |c: char| !plain || is_plain(c) || extra.iter().any(|r| (r.0..=r.1).contains(&(c as u32)));
    let more = if direction == Direction::Rtl { RTL_SAMPLES } else { &[] };
    let mut texts: Vec<(String, String)> = SAMPLES
        .iter()
        .chain(more)
        .filter(|(_, t)| t.chars().all(|c| map.map(c).is_some() && fits(c)))
        .map(|(l, t)| (l.to_string(), t.to_string()))
        .collect();
    let mut rng = ChaCha::from_u64(seed);
    let mirrors: &[_] = if (method, direction) == (ShapeMethod::Aat, Direction::Rtl) { MIRRORS } else { &[] };
    let ranges = if plain { PLAIN } else { RANGES }.iter().filter(|r| !mirrors.contains(r));
    for (lo, hi) in ranges.chain(&extra) {
        let has: Vec<char> = (*lo..=*hi).filter_map(char::from_u32).filter(|c| map.map(*c).is_some()).collect();
        if has.len() < 2 {
            continue;
        }
        // 範囲の字を順に全部（1 字だけの分類の誤りは、乱数の並びでは当たりにくい。漢字とハングルは除く）
        if plain && *hi < 0x3000 {
            texts.extend(has.chunks(40).map(|c| (String::new(), c.iter().collect())));
        }
        for _ in 0..random {
            let n = rng.range(2, 12);
            texts.push((String::new(), (0..n).filter_map(|_| rng.pick(&has)).collect()));
        }
        // 方式を決めて照らすときは、長い並びも 1 つ（歩数の持ち分は、長いほど決まった分の余裕がなくなる）。同じ字の続きに当たる
        // 規則があるので、ときどき 2 つ続ける
        if plain {
            let one = |rng: &mut ChaCha| rng.pick(&has).map(|&c| [c].repeat(if rng.chance(1, 4) { 2 } else { 1 }));
            texts.push((String::new(), (0..160).filter_map(|_| one(&mut rng)).flatten().collect()));
        }
    }
    if marked {
        texts.extend(marked_texts(&map, 4 * random, &mut rng).into_iter().map(|t| (String::new(), t)));
    }
    // 字の揃いの同じ書体にも違う並びを渡す（ここまでの並びは、前の記録と変わらないように、種だけで決める）
    let mut rng = ChaCha::from_u64(seed ^ name_hash(font));
    if !plain {
        let all = item_texts(&map, 4 * random, &mut rng);
        texts.extend(all.into_iter().map(|(_, t)| (String::new(), t.into_iter().collect())));
        let held = MARK_ORDERS.iter().filter(|t| t.chars().all(|c| c == '\u{34f}' || map.map(c).is_some()));
        texts.extend(held.map(|t| (String::new(), t.to_string())));
        // 長いつなぎの鎖（ナスタアリークの書体では、結びの高さが積み上がる）
        if map.map('\u{628}').is_some() {
            texts.push(("ur".into(), "\u{628}".repeat(200)));
        }
        // 並べ替えの長さの上限（32 個）を超えて続く記号
        if ['\u{628}', '\u{64e}', '\u{651}'].iter().all(|&c| map.map(c).is_some()) {
            texts.push((String::new(), format!("\u{628}{}\u{628}", "\u{64e}\u{651}".repeat(17))));
        }
    }
    let cut = if items && !plain { cut_items(&map, 4 * random, &mut rng) } else { Vec::new() };
    let off = |t: &[&str]| t.iter().map(|t| (t.to_string(), 0)).collect::<Vec<_>>();
    let sets = [Vec::new(), off(&["kern"]), off(&["liga", "clig"])];
    texts
        .iter()
        .flat_map(|(lang, text)| {
            sets.iter().map(|f| Input {
                text: text.clone(),
                lang: lang.clone(),
                features: f.clone(),
                ..Input::default()
            })
        })
        .chain(cut)
        .collect()
}

pub fn describe(s: &[Shaped]) -> String {
    let mut o = String::new();
    for g in s {
        let _ = write!(o, "{}={}+{}", g.glyph, g.cluster, g.advance[0]);
        if g.advance[1] != 0 {
            let _ = write!(o, ",{}", g.advance[1]);
        }
        if g.offset != [0, 0] {
            let _ = write!(o, "@{},{}", g.offset[0], g.offset[1]);
        }
        o.push('|');
    }
    o
}

struct Job {
    file: PathBuf,
    index: u32,
    /// 通しの番号（写しのファイルの名前）
    no: usize,
}

/// 1 書体の結果。
struct Done {
    name: String,
    /// 比べた入力の数と断った数（`--filter` で外した書体と相手が扱わない書体は None）
    compared: Option<(Counted, usize)>,
    /// 違い（種類と行）
    bad: Vec<(&'static str, String)>,
    /// 画面に出す行
    notes: Vec<String>,
}

/// 照らしの組み立て。
struct Plan<'a> {
    filter: Option<&'a str>,
    random: usize,
    seed: u64,
    method: ShapeMethod,
    /// 正（harfrust か、手元の `hb-shape`）と相手
    base: Box<dyn Engine>,
    other: Box<dyn Engine>,
    /// 正の `hb-shape` に、表を隠した写しのファイルを渡すか
    hb_reads_copy: bool,
    /// 入力を作らずに、この文だけを組んで両方を出す
    text: Option<&'a str>,
    /// 正と相手の向き（ふだんは同じ）
    directions: [Direction; 2],
    /// 入力を作らずに、このファイルの行ごとの文を組む
    lines: Option<&'a [String]>,
    /// `trak` に渡す大きさ
    size: Option<f32>,
    /// 前後の字と文字の種類を渡した区切りも組む
    items: bool,
}

fn one(job: &Job, plan: &Plan<'_>) -> Result<Done, String> {
    let at = format!("{}#{}", job.file.display(), job.index);
    let bytes = Arc::new(std::fs::read(&job.file).map_err(|e| format!("{at}：{e}"))?);
    let bytes = hide_tables(&bytes, job.index, plan.method);
    let font = FontRef::from_index(&bytes, job.index).map_err(|e| format!("{at}：{e}"))?;
    let name = font
        .localized_strings(StringId::POSTSCRIPT_NAME)
        .english_or_first()
        .map_or_else(|| at.clone(), |s| s.chars().collect::<String>());
    if plan.filter.is_some_and(|f| !name.contains(f)) {
        return Ok(Done { name, compared: None, bad: Vec::new(), notes: Vec::new() });
    }
    // `hb-shape` にはファイルで渡すので、使わない方の表を隠したときは、その写しを書く
    let hidden = std::env::temp_dir().join(format!("sumie-shape-diff-{}-{}.font", std::process::id(), job.no));
    let copied = plan.hb_reads_copy;
    if copied {
        std::fs::write(&hidden, bytes.as_slice()).map_err(|e| format!("{at}：{e}"))?;
    }
    let done = compare(
        name,
        &at,
        &font,
        &Face { file: if copied { &hidden } else { &job.file }, index: job.index, bytes: &bytes },
        plan,
    );
    if copied {
        std::fs::remove_file(&hidden).map_err(|e| format!("{at}：{e}"))?;
    }
    done
}

/// 正が点線の丸を補った分のほかは同じ、という違いの種類。
const CIRCLE_ONLY: &str = "点線の丸だけ";
const CIRCLE: char = '\u{25cc}';

/// 正の並び `a` から字形 `extra` を抜けば、`b` と同じか。ずれだけは、`extra` と同じまとまりの字形（丸に付く記号と、
/// 丸より前の基と記号）では見ない。
fn adds_only(a: &[Shaped], b: &[Shaped], extra: u32) -> bool {
    let of = |g: &Shaped| {
        let on = a.iter().any(|x| x.glyph == extra && x.cluster == g.cluster);
        (g.glyph, g.cluster, g.advance, if on { [0, 0] } else { g.offset })
    };
    a.len() > b.len() && a.iter().filter(|g| g.glyph != extra).map(of).eq(b.iter().map(of))
}

fn compare(name: String, at: &str, font: &FontRef<'_>, face: &Face<'_>, plan: &Plan<'_>) -> Result<Done, String> {
    // 記号の位置は GPOS が決める。なければ、本家は形の大きさから置く（組む本体の仕事なので、`ot` では送りまでを比べる）
    let unplaced = plan.method == ShapeMethod::OpenType && font.table_data(Tag::new(b"GPOS")).is_none();
    // AAT の方式で `kerx` がなければ、本家は GDEF の記号の字形（ArialMT の U+02DE など）の送りを 0 にして、形の大きさから置く（H が作る）
    let aat = plan.method == ShapeMethod::Aat && font.table_data(Tag::new(b"kerx")).is_none();
    let classes = if aat { glyph_classes(font) } else { Vec::new() };
    let seen = |all: &[Shaped]| -> Vec<Shaped> {
        let one = |g: &Shaped| match classes.get(g.glyph as usize) {
            Some(3) => Shaped { advance: [0, 0], offset: [0, 0], ..*g },
            _ if unplaced && g.advance == [0, 0] => Shaped { offset: [0, 0], ..*g },
            _ => *g,
        };
        all.iter().map(one).collect()
    };
    let line = |t: &str| Input { text: t.into(), ..Input::default() };
    let mut inputs = match (plan.text, plan.lines) {
        (Some(t), _) => vec![line(t)],
        (None, Some(all)) => all.iter().map(|t| line(t)).collect(),
        (None, None) => inputs_for(font, plan.random, plan.seed, plan.method, plan.directions[0], plan.items),
    };
    inputs.iter_mut().for_each(|i| i.point_size = plan.size);
    let shaped = |e: &dyn Engine, direction: Direction| {
        let inputs: Vec<Input> = inputs.iter().map(|i| Input { direction, ..i.clone() }).collect();
        e.shape(face, &inputs).map_err(|e| format!("{at}：{e}"))
    };
    let [own, against] = plan.directions;
    let (Some(a), Some(b)) = (shaped(plan.base.as_ref(), own)?, shaped(plan.other.as_ref(), against)?) else {
        let notes = vec![format!("{name}（{at}）：相手が扱わない書体")];
        return Ok(Done { name, compared: None, bad: Vec::new(), notes });
    };
    let mut notes = Vec::new();
    if plan.text.is_some() {
        for (a, b) in a.iter().zip(&b) {
            notes.push(format!("{name}\n  正   {}\n  相手 {}", describe(a), describe(b)));
        }
    }
    let mut bad = Vec::new();
    let mut counted = Counted::new(font.table_data(Tag::new(b"morx")).is_some());
    let circle = font.charmap().map(CIRCLE);
    let later = b.iter().filter(|b| b.as_slice() == [LATER]).count();
    for ((input, a), b) in inputs.iter().zip(&a).zip(&b).filter(|(_, b)| b.as_slice() != [LATER]) {
        counted.add(input);
        if let Some(kind) = difference(&seen(a), &seen(b)) {
            // 文にもとからある丸は、補ったものと見分けられない
            let circle = circle.filter(|_| !input.text.contains(CIRCLE));
            let kind = if circle.is_some_and(|c| adds_only(a, b, c.to_u32())) { CIRCLE_ONLY } else { kind };
            let features: Vec<String> = input.features.iter().map(|(t, v)| format!("{t}={v}")).collect();
            let line = Line::new()
                .str("face", name.as_str())
                .str("directions", format!("{own:?}・{against:?}"))
                .str("kind", kind)
                .str("text", input.text.as_str())
                .str("before", input.before.as_str())
                .str("after", input.after.as_str())
                .str("script", input.script.as_str())
                .str("lang", input.lang.as_str())
                .str("features", features.join(","))
                .str("base", describe(a))
                .str("other", describe(b));
            bad.push((kind, line.to_json()));
        }
    }
    if later > 0 {
        let all = inputs.len();
        notes.push(format!("{name}：{later} / {all} は、字の並びを裏返して組む区切りなので、まだ組まない"));
    }
    Ok(Done { name, compared: Some((counted, later)), bad, notes })
}

pub fn run(args: &[String]) -> Result<(), String> {
    run_to(args, &mut |line| println!("{line}"))
}

/// [`run`] の、結果の行を `say` に渡すもの。
fn run_to(args: &[String], say: &mut dyn FnMut(&str)) -> Result<(), String> {
    use crate::corpus::{arg, num_arg};
    crate::corpus::check_args(
        args,
        &[
            "--fonts",
            "--filter",
            "--random",
            "--seed",
            "--against",
            "--method",
            "--out",
            "--jobs",
            "--text",
            "--texts",
            "--size",
            "--base",
            "--direction",
            "--against-direction",
        ],
        &["--all-faces", "--items"],
        0,
    )?;
    let dirs: Vec<PathBuf> = match arg(args, "--fonts").unwrap_or("system") {
        "system" => SYSTEM_FONT_DIRS.iter().map(PathBuf::from).collect(),
        d if Path::new(d).is_dir() => vec![PathBuf::from(d)],
        d => return Err(format!("--fonts は system かフォルダ（{d} がない）")),
    };
    let method = match arg(args, "--method").unwrap_or("auto") {
        "auto" => ShapeMethod::Auto,
        "ot" => ShapeMethod::OpenType,
        "aat" => ShapeMethod::Aat,
        o => return Err(format!("--method は auto・ot・aat（{o} は知らない）")),
    };
    let names = [arg(args, "--base").unwrap_or("harfrust"), arg(args, "--against").unwrap_or("hb")];
    let other: Box<dyn Engine> = match names[1] {
        "hb" if method == ShapeMethod::Auto => Box::new(HbShape),
        "hb" => return Err("--method は --against sumie と合わせて使う".into()),
        "harfrust" if method == ShapeMethod::Auto => Box::new(Harfrust),
        "harfrust" => return Err("--method は --against sumie と合わせて使う".into()),
        "sumie" => Box::new(Sumie { method }),
        o => return Err(format!("--against は harfrust・hb・sumie（{o} は知らない）")),
    };
    let direction = Direction::parse("--direction", arg(args, "--direction").unwrap_or("auto"))?;
    let directions = match arg(args, "--against-direction") {
        Some(d) => [direction, Direction::parse("--against-direction", d)?],
        None => [direction; 2],
    };
    if arg(args, "--against") == Some("sumie") {
        Sumie { method }.takes(directions[1])?;
    }
    let items = args.iter().any(|a| a == "--items");
    if items && method != ShapeMethod::Auto {
        return Err("--items は、方式を決めない照らしだけ".into());
    }
    let base: Box<dyn Engine> = match names[0] {
        "harfrust" => Box::new(Harfrust),
        "hb" => Box::new(HbShape),
        o => return Err(format!("--base は harfrust・hb（{o} は知らない）")),
    };
    if names[0] == names[1] && directions[0] == directions[1] && arg(args, "--text").is_none() {
        return Err(format!(
            "正と相手がどちらも {} で、向きも同じ：--against か --against-direction を変える",
            names[0]
        ));
    }
    if arg(args, "--text").is_some() && arg(args, "--texts").is_some() {
        return Err("--text と --texts は、どちらか 1 つ".into());
    }
    if items && ["--text", "--texts"].iter().any(|a| arg(args, a).is_some()) {
        return Err("--items は、入力を作る照らしだけ（決めた文と一緒に使えない）".into());
    }
    let lines = match arg(args, "--texts") {
        Some(p) => {
            let all = std::fs::read_to_string(p).map_err(|e| format!("{p}：{e}"))?;
            Some(all.lines().map(String::from).collect::<Vec<_>>())
        }
        None => None,
    };
    let plan = Plan {
        hb_reads_copy: method != ShapeMethod::Auto && arg(args, "--base") == Some("hb"),
        base,
        filter: arg(args, "--filter"),
        random: num_arg::<usize>(args, "--random", 4)?,
        seed: num_arg::<u64>(args, "--seed", 5)?,
        method,
        other,
        text: arg(args, "--text"),
        directions,
        lines: lines.as_deref(),
        size: arg(args, "--size").map(|s| s.parse().map_err(|_| format!("--size は数（{s}）"))).transpose()?,
        items,
    };
    let mut jobs = Vec::new();
    for file in font_files(&dirs) {
        let bytes = std::fs::read(&file).map_err(|e| format!("{}：{e}", file.display()))?;
        let from = jobs.len();
        jobs.extend((0..face_count(&bytes)).map(|index| Job { file: file.clone(), index, no: from + index as usize }));
    }
    let threads = num_arg::<usize>(args, "--jobs", 6)?.max(1);
    let (next, results) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some((k, job)) =
                    Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, jobs.get(k)?)))
                {
                    let r = one(job, &plan);
                    results.lock().unwrap_or_else(|e| e.into_inner()).push((k, r));
                }
            });
        }
    });
    let mut results: Vec<(usize, Result<Done, String>)> = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|(k, _)| *k);
    let mut lines = String::new();
    let (mut faces, mut empty, mut inputs, mut failed) = (0usize, 0usize, 0usize, 0usize);
    let (mut left_out, mut refused, mut all_refused) = (0usize, 0usize, 0usize);
    let mut counts = Vec::new();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, r) in results {
        let Done { name, compared, bad, notes } = match r {
            Ok(done) => done,
            Err(e) => {
                failed += 1;
                say(&format!("読めない：{e}"));
                continue;
            }
        };
        notes.iter().for_each(|n| say(n));
        match compared {
            None => left_out += usize::from(plan.filter.is_none_or(|f| name.contains(f))),
            Some((counted, later)) => {
                let n = counted.inputs;
                counts.push(counted);
                faces += usize::from(n > 0);
                empty += usize::from(n + later == 0);
                all_refused += usize::from(n == 0 && later > 0);
                refused += later;
                inputs += n;
                if !bad.is_empty() {
                    say(&format!("{name}：{} / {n} が違う", bad.len()));
                }
                for (kind, line) in bad {
                    *kinds.entry(kind).or_default() += 1;
                    lines.push_str(&line);
                    lines.push('\n');
                }
            }
        }
    }
    let wrong: usize = kinds.values().sum();
    let shown = match (plan.text, plan.lines) {
        (None, None) => {
            format!("--random {}・--seed {}・--items {}", plan.random, plan.seed, if items { "あり" } else { "なし" })
        }
        _ => "決めた文だけ".into(),
    };
    say(&format!(
        "正 {}（{:?}）・相手 {}（{:?}）・方式 {method:?}・{shown}・書体 {faces}・入力 {inputs}・違い {wrong} {kinds:?}・読めない書体 {failed}・入力を作れない書体（見る範囲の字が 2 つない）{empty}・相手が扱わない書体 {left_out}・裏返して組むので断った入力 {refused}（全部を断った書体 {all_refused}）",
        names[0], directions[0], names[1], directions[1]
    ));
    if method == ShapeMethod::Auto {
        say(&script_line(&counts));
    }
    if let Some(out) = arg(args, "--out") {
        std::fs::write(out, lines).map_err(|e| format!("{out}：{e}"))?;
    }
    if left_out > 0 && args.iter().any(|a| a == "--all-faces") {
        return Err(format!("相手が扱わない書体が {left_out} ある"));
    }
    if inputs == 0 {
        return Err("組んだ入力が 1 つもない（--fonts・--filter を確かめる）".into());
    }
    if wrong + failed > 0 { Err(format!("違い {wrong}・読めない書体 {failed}")) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_are_named_in_order() {
        let g = Shaped { glyph: 1, cluster: 0, advance: [10, 0], offset: [0, 0] };
        assert_eq!(difference(&[g], &[g]), None);
        assert_eq!(difference(&[g], &[g, g]), Some("字形"));
        assert_eq!(difference(&[g], &[Shaped { glyph: 2, cluster: 3, ..g }]), Some("字形"));
        assert_eq!(difference(&[g], &[Shaped { cluster: 3, advance: [0, 0], ..g }]), Some("まとまり"));
        assert_eq!(difference(&[g], &[Shaped { advance: [10, 1], ..g }]), Some("送り"));
        assert_eq!(difference(&[g], &[Shaped { offset: [0, -1], ..g }]), Some("ずれ"));
        let circle = Shaped { glyph: 7, ..g };
        assert!(adds_only(&[circle, g, circle], &[Shaped { offset: [3, 0], ..g }], 7));
        for b in [vec![], vec![g, g], vec![Shaped { cluster: 1, ..g }], vec![Shaped { advance: [9, 0], ..g }]] {
            assert!(!adds_only(&[circle, g], &b, 7), "{b:?}");
        }
        assert!(!adds_only(&[g], &[g], 7) && !adds_only(&[circle, g], &[circle, g], 7));
        // 丸と別のまとまりの字がずれれば、丸だけの違いでない
        let far = Shaped { cluster: 1, ..g };
        assert!(adds_only(&[circle, g, far], &[g, far], 7));
        assert!(!adds_only(&[circle, g, far], &[g, Shaped { offset: [3, 0], ..far }], 7));
        assert_eq!(describe(&[g, Shaped { offset: [2, -1], ..g }]), "1=0+10|1=0+10@2,-1|");
        assert_eq!(describe(&[Shaped { advance: [0, -1000], ..g }]), "1=0+0,-1000|");
    }

    /// 使わない方の表だけが見えなくなり、残りの表は harfrust が引ける。
    #[test]
    fn hides_the_tables_of_the_other_method() {
        use harfrust::FontRef;
        use sumie_testkit::font_gen::{FontBuilder, collection};
        let kern = |apple: bool| if apple { vec![0, 1, 0, 0, 0, 0, 0, 0] } else { vec![0, 0, 0, 0] };
        let font = |apple| {
            [b"GDEF", b"GPOS", b"GSUB", b"kerx", b"morx", b"trak"]
                .iter()
                .fold(FontBuilder::new(1000, &[(500, 0)]), |f, t| f.table(t, vec![0; 8]))
                .table(b"kern", kern(apple))
        };
        let file = Arc::new(collection(&[font(false), font(true)]));
        let seen = |f: &[u8], i: u32| {
            let f = FontRef::from_index(f, i).unwrap();
            let has = |t: &&[u8; 4]| f.table_data(Tag::new(t)).is_some();
            [b"GDEF", b"GPOS", b"GSUB", b"kern", b"kerx", b"morx", b"trak", b"hmtx", b"maxp"]
                .iter()
                .filter(|t| has(t))
                .map(|t| String::from_utf8_lossy(*t).into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let all = "GDEF GPOS GSUB kern kerx morx trak hmtx maxp";
        assert_eq!(seen(&hide_tables(&file, 0, ShapeMethod::Auto), 0), all);
        let ot = hide_tables(&file, 0, ShapeMethod::OpenType);
        assert_eq!((seen(&ot, 0).as_str(), seen(&ot, 1).as_str()), ("GDEF GPOS GSUB kern hmtx maxp", all));
        assert_eq!(seen(&hide_tables(&file, 1, ShapeMethod::OpenType), 1), "GDEF GPOS GSUB hmtx maxp");
        assert_eq!(seen(&hide_tables(&file, 0, ShapeMethod::Aat), 0), "GDEF kerx morx trak hmtx maxp");
        assert_eq!(seen(&hide_tables(&file, 1, ShapeMethod::Aat), 1), "GDEF kern kerx morx trak hmtx maxp");
    }

    /// 方式を決めた照らしの入力には、正規化・並べ替えのかかる字がない。
    #[test]
    fn plain_text_has_no_marks() {
        for c in [
            '\u{301}', '\u{ad}', '\u{34f}', '\u{483}', '\u{5d0}', '\u{627}', '\u{915}', '\u{e33}', '\u{200d}',
            '\u{2028}',
        ] {
            assert!(!is_plain(c), "{c:?}");
        }
        assert!("Größe Ὅμηρος Съешь 漢字かなカナ「直」、。한글".chars().all(is_plain));
    }

    /// 記号を足す並びは、分解しても合成しても変わらない。
    #[test]
    fn marked_text_is_already_normal() {
        let file = std::fs::read(TEST_FONTS.to_string() + "/NotoSans-Regular.ttf").unwrap();
        let font = FontRef::from_index(&file, 0).unwrap();
        let texts = marked_texts(&font.charmap(), 50, &mut ChaCha::from_u64(1));
        assert_eq!(texts.len(), 50);
        for t in texts {
            let c: Vec<char> = t.chars().collect();
            for compose in [false, true] {
                let mut out = Vec::new();
                unicode_normalize(&c, compose, &mut |c| out.push(c)).unwrap();
                assert_eq!(out, c);
            }
            assert!(!is_plain(*c.get(1).unwrap()));
        }
    }

    const TEST_FONTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/resvg");

    /// 試験用の書体を OpenType の表だけで組むと、harfrust と全部同じ（システムの書体は手元だけで `shape-diff` を回す）。
    #[test]
    fn open_type_matches_harfrust_on_the_test_fonts() {
        let args = [
            "--fonts",
            TEST_FONTS,
            "--against",
            "sumie",
            "--method",
            "ot",
            "--random",
            "2",
            "--jobs",
            "4",
            "--all-faces",
        ];
        run(&args.map(String::from)).unwrap();
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// AAT の試験の書体を右から左に組んでも、harfrust と全部同じ（左から右に書く文字なので、裏返して組む道）。方式を決めなければ、
    /// どれも断った入力になる。向きを違えると見つかり、受け取らない組（OpenType だけの右から左と、縦）は誤り。
    #[test]
    fn right_to_left_aat_matches_harfrust_on_the_test_fonts() {
        let aat = format!("{TEST_FONTS}/../aat");
        let base = ["--fonts", &aat, "--against", "sumie", "--random", "2", "--jobs", "4", "--method"];
        let with = |more: &[&str]| run(&args(&[&base[..], more].concat()));
        with(&["aat", "--direction", "rtl"]).unwrap();
        assert!(with(&["auto", "--direction", "rtl"]).unwrap_err().contains("組んだ入力が 1 つもない"));
        assert!(with(&["aat", "--direction", "rtl", "--against-direction", "ltr"]).unwrap_err().contains("違い"));
        for (method, direction) in [("ot", "rtl"), ("auto", "ttb"), ("aat", "ttb")] {
            assert!(with(&[method, "--direction", direction]).unwrap_err().contains("受け取らない"));
        }
    }

    /// AAT の方式の右から左でも、[`RTL_MORE`] の文字（メンデ文字など）は、本来の向きなので裏返さない（字を持つ `morx` の書体を組み立てる）。
    #[test]
    fn right_to_left_aat_keeps_the_order_of_other_scripts() {
        use sumie_testkit::font_gen::aat::{self, Chain};
        let text = "\u{1e800}\u{1e801}\u{1e802}";
        let one = aat::lookup(6, &[(2, 1)], 2, 6);
        let chain = Chain { default: 1, subtables: vec![(aat::BOTH | 4, 1, one)], ..Chain::default() };
        let font = sumie_testkit::font_gen::item::char_font("Mende", "Regular", 400, text);
        let bytes = Arc::new(font.table(b"morx", aat::morx(&[chain])).build());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        let input = Input { text: text.into(), direction: Direction::Rtl, ..Input::default() };
        let of = |e: &dyn Engine| e.shape(&face, std::slice::from_ref(&input)).unwrap().unwrap().remove(0);
        let ours = of(&Sumie { method: ShapeMethod::Aat });
        assert_eq!(ours.iter().map(|g| (g.glyph, g.cluster)).collect::<Vec<_>>(), [(3, 2), (1, 1), (1, 0)]);
        assert_eq!(ours, of(&Harfrust));
    }

    /// 方式を書体から選んでも（`auto`）、AAT の表を持つ自作の書体の全部と、OpenType の書体 1 つで、harfrust と同じ。
    #[test]
    fn chosen_methods_match_harfrust_on_the_test_fonts() {
        const AAT_FONTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fonts/aat");
        for (fonts, filter) in [(AAT_FONTS, "SumieTestAAT"), (TEST_FONTS, "NotoSans-Regular")] {
            let base = ["--fonts", fonts, "--filter", filter, "--base", "harfrust", "--against", "sumie"];
            run(&args(&[&base[..], &["--method", "auto", "--random", "3", "--size", "13", "--jobs", "4"]].concat()))
                .unwrap();
        }
    }

    /// 向きが同じなら違いがなく、相手だけ向きを替えると、どの組でも違いが出る（向きの口が、組む所まで届いている）。同じ組版どうしを
    /// 同じ向きで比べられるのは、文を渡したときだけ。
    #[test]
    fn a_wrong_direction_is_found() {
        let all = ["ltr", "rtl", "ttb"];
        for own in all {
            for against in all {
                let base =
                    ["--fonts", TEST_FONTS, "--filter", "NotoSans-Regular", "--random", "1", "--against", "harfrust"];
                let text: &[&str] = if own == against { &["--text", "Hamlet AVATAR"] } else { &[] };
                let r = run(&args(&[&base[..], &["--direction", own, "--against-direction", against], text].concat()));
                assert_eq!(r.is_ok(), own == against, "{own} {against}：{r:?}");
            }
        }
    }

    /// 右から左は、目に見える順（終わりの字が先）に並び、縦は、横の送りがなく下へ進む。
    #[test]
    fn directions_change_the_order_and_the_advance() {
        let bytes = Arc::new(std::fs::read(TEST_FONTS.to_string() + "/NotoSans-Regular.ttf").unwrap());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        let shape = |direction| {
            let input = Input { text: "Hamlet".into(), direction, ..Input::default() };
            Harfrust.shape(&face, &[input]).unwrap().unwrap().remove(0)
        };
        let clusters = |s: &[Shaped]| s.iter().map(|g| g.cluster).collect::<Vec<_>>();
        let (ltr, rtl, ttb) = (shape(Direction::Ltr), shape(Direction::Rtl), shape(Direction::Ttb));
        assert_eq!(shape(Direction::Auto), ltr);
        assert_eq!(clusters(&ltr), [0, 1, 2, 3, 4, 5]);
        assert_eq!(clusters(&rtl), [5, 4, 3, 2, 1, 0]);
        assert_eq!(clusters(&ttb), clusters(&ltr));
        assert!(ltr.iter().chain(&rtl).all(|g| g.advance[0] > 0 && g.advance[1] == 0));
        assert!(ttb.iter().all(|g| g.advance[0] == 0 && g.advance[1] < 0), "{ttb:?}");
    }

    /// `hb-shape` に渡す向きの引数（手元に `hb-shape` がなくても確かめられる分）。
    #[test]
    fn directions_have_the_names_of_hb_shape() {
        let names = [Direction::Auto, Direction::Ltr, Direction::Rtl, Direction::Ttb].map(Direction::hb);
        assert_eq!(names, [None, Some("--direction=ltr"), Some("--direction=rtl"), Some("--direction=ttb")]);
    }

    /// `rtl` の入力には、右から左に書く字の並びも入る（左から右の字だけでは、裏返して左から右に組む道しか通らない）。つながる字は、
    /// 方式を決めないときと、`morx` のある書体だけ。
    #[test]
    fn right_to_left_inputs_have_right_to_left_letters() {
        use ShapeMethod::{Aat, Auto, OpenType};
        let read = |file: &str| std::fs::read(format!("{TEST_FONTS}/{file}")).unwrap();
        let count = |bytes: &[u8], letters: core::ops::RangeInclusive<char>, method, direction| {
            let font = FontRef::from_index(bytes, 0).unwrap();
            let all = |i: &Input| i.text.chars().all(|c| letters.contains(&c));
            inputs_for(&font, 2, 1, method, direction, false).iter().filter(|i| all(i)).count()
        };
        let (mplus, amiri) = (read("MPLUS1p-Regular.ttf"), read("Amiri-Regular.ttf"));
        // `name` を `morx` と呼び替えたもの（表の並びは崩れない。中身は読まない）
        let mut morx = amiri.clone();
        let at = morx.windows(4).position(|w| w == b"name").unwrap();
        morx[at..at + 4].copy_from_slice(b"morx");
        let hebrew = |method, direction| count(&mplus, '\u{5d0}'..='\u{5ea}', method, direction);
        let arabic = |bytes: &[u8], method, direction| count(bytes, '\u{621}'..='\u{6d3}', method, direction);
        for method in [OpenType, Aat] {
            for direction in [Direction::Auto, Direction::Ltr, Direction::Ttb] {
                assert_eq!((hebrew(method, direction), arabic(&morx, method, direction)), (0, 0));
            }
            assert!(hebrew(method, Direction::Rtl) >= 9);
            assert_eq!(arabic(&amiri, method, Direction::Rtl), 0);
            assert!(arabic(&morx, method, Direction::Rtl) >= 27);
        }
        // 右から左の字と並ぶ括弧
        let mixed = |method, direction| {
            let font = FontRef::from_index(&mplus, 0).unwrap();
            let one = |i: &Input| i.text.contains('(') && i.text.contains('\u{5d0}');
            inputs_for(&font, 0, 1, method, direction, false).iter().filter(|i| one(i)).count()
        };
        for method in [Auto, OpenType, Aat] {
            assert_eq!((mixed(method, Direction::Auto), mixed(method, Direction::Rtl)), (0, 3));
        }
        // 方式を決めないときは、ふつうの向きの入力はそのままで、`rtl` にだけ足す
        assert_eq!(extra_ranges(Auto, Direction::Auto, true), []);
        assert_eq!(extra_ranges(Auto, Direction::Rtl, true), RTL_MORE.iter().map(|r| r.1).collect::<Vec<_>>());
    }

    /// 字ごとに記号の付く並びは、書体の持つ文字の種類ごとに同じ数で、どの並びにも字がある。
    #[test]
    fn item_texts_have_letters_and_marks() {
        let bytes = std::fs::read(format!("{TEST_FONTS}/Amiri-Regular.ttf")).unwrap();
        let font = FontRef::from_index(&bytes, 0).unwrap();
        let texts = item_texts(&font.charmap(), 40, &mut ChaCha::from_u64(1));
        assert_eq!((texts.len(), texts.iter().filter(|t| t.0 == "Arab").count()), (40, 40));
        let within = |c: char, list: &[(u32, u32)]| list.iter().any(|r| (r.0..=r.1).contains(&u32::from(c)));
        let [arab, ..] = CURSIVE else { panic!() };
        let count = |f: &dyn Fn(char) -> bool| texts.iter().filter(|t| t.1.iter().any(|&c| f(c))).count();
        assert_eq!(count(&|c| within(c, arab.letters)), 40);
        assert!(count(&|c| within(c, arab.marks)) > 25);
        // 記号が 2 つ以上続く並び（順が効く）
        assert!(texts.iter().filter(|t| t.1.windows(2).any(|w| w.iter().all(|&c| within(c, arab.marks)))).count() > 20);
        assert!(count(&|c| c == '\u{34f}') > 0 && count(&|c| matches!(c, '\u{200c}' | '\u{200d}')) > 0);
        // どの文字の種類も、字と記号が重ならない
        for c in CURSIVE {
            let all = || c.letters.iter().flat_map(|r| r.0..=r.1).filter_map(char::from_u32);
            assert!(all().all(|x| !within(x, c.marks)), "{}", c.script);
            assert!(all().count() > 15);
        }
        // 方式を決めない入力には、いつも入る（ふつうの向きでも）。長いつなぎの鎖も
        for direction in [Direction::Auto, Direction::Ltr, Direction::Rtl] {
            let inputs = inputs_for(&font, 1, 1, ShapeMethod::Auto, direction, false);
            assert!(inputs.iter().any(|i| i.text == "\u{628}".repeat(200)));
            assert!(inputs.iter().all(|i| i.before.is_empty() && i.after.is_empty() && i.script.is_empty()));
            let more = inputs_for(&font, 1, 1, ShapeMethod::Auto, direction, true);
            assert!(more.len() > inputs.len() && more.iter().all(|i| !i.text.is_empty()));
            let (own, cut) = more.split_at(inputs.len());
            assert!(
                own.iter()
                    .zip(&inputs)
                    .all(|(a, b)| (&a.text, &a.lang, &a.features) == (&b.text, &b.lang, &b.features))
            );
            assert!(cut.iter().all(|i| !i.script.is_empty()));
            assert!(cut.iter().any(|i| i.script == "Arab" && i.text == " \u{661}\u{662}"));
        }
    }

    /// 照らしの入力が、気づかないうちに減らないように、文字の種類・記号・決まった文の数を留める。
    #[test]
    fn the_added_inputs_do_not_shrink() {
        let scripts: Vec<&str> = CURSIVE.iter().map(|c| c.script).collect();
        let want = "Arab Hebr Syrc Thaa Nkoo Mand Mani Phlp Rohg Sogd Ougr Chrs Adlm Mong Phag";
        assert_eq!(scripts.join(" "), want);
        let bare: Vec<&str> = CURSIVE.iter().filter(|c| c.marks.is_empty()).map(|c| c.script).collect();
        assert_eq!(bare, ["Phlp", "Chrs", "Phag"]);
        let of = |script: &str| ITEMS.iter().filter(|i| i.0 == script).count();
        assert_eq!((of("Hebr"), of("Arab"), of("Latn"), of("Zyyy"), ITEMS.len()), (4, 6, 2, 1, 13));
        // 区切りの外の境：間の記号は、前と後ろのどちらも 4 個と 5 個
        let marks = |t: &str| t.chars().filter(|&c| c == '\u{64e}').count();
        let around: Vec<_> = ITEMS.iter().map(|i| (marks(i.1), marks(i.3))).filter(|&n| n != (0, 0)).collect();
        assert_eq!(around, [(4, 0), (5, 0), (0, 4), (0, 5)]);
        let hebrew = MARK_ORDERS.iter().filter(|t| t.starts_with(['\u{5dc}', '\u{5e9}'])).count();
        assert_eq!((hebrew, MARK_ORDERS.len()), (5, 10));

        let bytes = std::fs::read(format!("{TEST_FONTS}/Amiri-Regular.ttf")).unwrap();
        let font = FontRef::from_index(&bytes, 0).unwrap();
        for direction in [Direction::Auto, Direction::Ltr, Direction::Rtl] {
            let inputs = inputs_for(&font, 4, 1, ShapeMethod::Auto, direction, true);
            let has = |t: &str| inputs.iter().any(|i| i.text == t);
            assert!(MARK_ORDERS.iter().filter(|t| t.starts_with('\u{628}')).all(|t| has(t)));
            assert!(has(&format!("\u{628}{}\u{628}", "\u{64e}\u{651}".repeat(17))));
            // 途中を切り出した区切り（決まった行のほか）には、前だけ・後ろだけ・両方に字のあるものがある
            let fixed = |i: &Input| ITEMS.iter().any(|f| (f.1, f.2, f.3) == (&*i.before, &*i.text, &*i.after));
            let cut: Vec<_> = inputs.iter().filter(|i| i.script == "Arab" && !fixed(i)).collect();
            let sides = |b: bool, a: bool| cut.iter().any(|i| (i.before.is_empty(), i.after.is_empty()) == (!b, !a));
            assert!(sides(true, false) && sides(false, true) && sides(true, true), "{direction:?}");
        }
        // `rtlm`・`rtla`・`ltrm` の当たる字
        let more = |script: &str| RTL_MORE.iter().any(|r| r.0 == script);
        assert!(more("Ital") && more("Tfng") && more("Hung") && RTL_MORE.len() == 29);
        assert!(RTL_SAMPLES.iter().any(|s| s.1.contains('\u{221a}')));
    }

    /// 字の揃いが同じでも、書体が違えば乱数の並びは違い、終わりの行は、入力のない文字を名指しする。
    #[test]
    fn every_face_has_its_own_texts_and_empty_scripts_are_named() {
        let bytes = std::fs::read(format!("{TEST_FONTS}/Amiri-Regular.ttf")).unwrap();
        // 名前の表の終わりの 1 バイトだけ違う書体
        let mut other = bytes.clone();
        let at = other.windows(4).position(|w| w == b"name").unwrap();
        let word = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let last = word(&bytes, at + 8) + word(&bytes, at + 12) - 1;
        other[last] ^= 1;
        let texts = |bytes: &[u8]| {
            let font = FontRef::from_index(bytes, 0).unwrap();
            inputs_for(&font, 4, 1, ShapeMethod::Auto, Direction::Auto, false)
        };
        let (a, b) = (texts(&bytes), texts(&other));
        let same = a.iter().zip(&b).filter(|(a, b)| a.text == b.text).count();
        assert!(a.len() == b.len() && same > a.len() / 3 && same < a.len(), "{same} / {}", a.len());

        let counted = |inputs: &[Input], morx| {
            let mut c = Counted::new(morx);
            inputs.iter().for_each(|i| c.add(i));
            c
        };
        let one = counted(&a, false);
        assert_eq!(one.inputs, a.len());
        assert!(one.scripts[0] > 48 && one.scripts[1..].iter().all(|&n| n == 0), "{:?}", one.scripts);
        // `morx` の書体は分けて数え、確かめた文字に入れない
        let line = script_line(&[one.clone(), counted(&a, true), one.clone(), Counted::new(false)]);
        let n = one.scripts[0];
        assert!(line.contains(&format!("morx のない書体 Arab 2・{}。morx の書体 Arab 1・{n}。", 2 * n)), "{line}");
        let names = |from: usize| counted_scripts()[from..].iter().map(|s| s.0).collect::<Vec<_>>().join("・");
        assert!(line.ends_with(&format!("確かめていない文字：{}", names(1))), "{line}");
        assert!(script_line(&[counted(&a, true)]).ends_with(&format!("確かめていない文字：{}", names(0))));
        let all = Counted { scripts: vec![1; counted_scripts().len()], ..one };
        assert!(script_line(&[all]).ends_with("：なし"));
    }

    /// 結果の行に、照らしの条件と、文字ごとの数が出る。
    #[test]
    fn the_last_lines_tell_what_was_compared() {
        let mut lines = Vec::new();
        let list = ["--fonts", TEST_FONTS, "--filter", "Amiri-Regular", "--random", "1", "--seed", "7", "--items"];
        let against = ["--against", "harfrust", "--against-direction", "ltr"];
        // アラビア文字の区切りは、左から右に組めば違う
        assert!(run_to(&args(&[&list[..], &against].concat()), &mut |l| lines.push(l.to_owned())).is_err());
        let [.., totals, scripts] = &lines[..] else { panic!("{lines:?}") };
        assert!(totals.contains("・方式 Auto・--random 1・--seed 7・--items あり・書体 1・"), "{totals}");
        assert!(scripts.contains("morx のない書体 Arab 1・") && scripts.contains("morx の書体 なし"), "{scripts}");
    }

    /// 相手が断った入力は、違いにも、比べた数にも、文字ごとの数にも入れずに、断った数として出す。全部を断ったら誤り。
    #[test]
    fn refused_inputs_are_not_counted() {
        let texts = std::env::temp_dir().join(format!("sumie-refused-{}.txt", std::process::id()));
        std::fs::write(&texts, "abc\nسلام\n١٢٣\n(ب)\n").unwrap();
        let mut lines = Vec::new();
        let base = ["--fonts", TEST_FONTS, "--filter", "Amiri-Regular", "--against", "sumie", "--direction", "ltr"];
        let mut go = |more: &[&str]| {
            lines.clear();
            let r = run_to(&args(&[&base[..], more].concat()), &mut |l| lines.push(l.to_owned()));
            (r, lines.join("\n"))
        };
        let (r, said) = go(&["--texts", texts.to_str().unwrap()]);
        r.unwrap();
        assert!(said.contains("：2 / 4 は、字の並びを裏返して組む区切り"), "{said}");
        assert!(
            said.contains("・書体 1・入力 2・違い 0 ") && said.contains("断った入力 2（全部を断った書体 0）"),
            "{said}"
        );
        // アラビア文字の字のある入力は、どちらも断った
        assert!(said.contains("morx のない書体 なし") && said.contains("確かめていない文字：Arab・"), "{said}");
        let (r, said) = go(&["--text", "سلام"]);
        assert!(r.unwrap_err().contains("組んだ入力が 1 つもない"));
        assert!(said.contains("・書体 0・入力 0・") && said.contains("断った入力 1（全部を断った書体 1）"), "{said}");
        std::fs::remove_file(&texts).unwrap();
        for more in [["--text", "a"], ["--texts", "ない"]] {
            assert!(go(&[&more[..], &["--items"]].concat()).0.unwrap_err().contains("決めた文と一緒に使えない"));
        }
    }

    /// 右から左に書く文字の種類は、どれも、終わりの行で数える文字か [`RANGES`] にある（文字の種類の向きは harfrust の推し量り）。
    #[test]
    fn every_right_to_left_script_is_counted() {
        let known = counted_scripts();
        let mut found = std::collections::BTreeSet::new();
        for c in (0x590..0x1f000).filter_map(char::from_u32) {
            let mut buffer = UnicodeBuffer::new();
            buffer.add(c, 0);
            buffer.guess_segment_properties();
            if buffer.direction() == harfrust::Direction::RightToLeft {
                found.insert(buffer.script().tag().to_string());
            }
        }
        let missing: Vec<&String> = found.iter().filter(|s| known.iter().all(|k| k.0 != s.as_str())).collect();
        assert!(found.len() > 30 && missing.is_empty(), "{} {missing:?}", found.len());
        // 範囲が重ならず、札の文字の種類の字がある
        for (script, (lo, hi)) in RTL_MORE {
            let own = harfrust::Script::from_iso15924_tag(tag(script)).unwrap();
            let n = (*lo..=*hi).filter_map(char::from_u32).filter(|&c| {
                let mut buffer = UnicodeBuffer::new();
                buffer.add(c, 0);
                buffer.guess_segment_properties();
                buffer.script() == own
            });
            assert!(n.count() > 15, "{script}");
        }
    }

    /// 左から右に書くモンゴル文字・パスパ文字の並びは、どの向きにも入り、`rtl` には、ほかの右から左の文字も、`ltr` には、どちらの向きでも組む文字も入る（字を持つ書体は `tests/fonts/` に
    /// ないので、組み立てる）。
    #[test]
    fn other_scripts_are_added_only_for_their_directions() {
        use sumie_testkit::font_gen::item::char_font;
        let some = |from: u32| (from..from + 8).filter_map(char::from_u32).collect::<String>();
        let held = [0x1820, 0xa840, 0x10c80, 0x1e800, 0x2d30, 0x16a0].map(some).concat();
        let bytes = char_font("Others", "Regular", 400, &held).build();
        let font = FontRef::from_index(&bytes, 0).unwrap();
        let seen = |direction| {
            let mut c = Counted::new(false);
            inputs_for(&font, 2, 1, ShapeMethod::Auto, direction, false).iter().for_each(|i| c.add(i));
            let all = counted_scripts().into_iter().zip(c.scripts).filter(|(_, n)| *n > 0);
            all.map(|(s, _)| s.0).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(seen(Direction::Rtl), "Mong Phag Tfng Hung Mend Runr");
        assert_eq!([Direction::Auto, Direction::Ltr].map(seen), ["Mong Phag", "Mong Phag Tfng Hung Runr"]);
        // つながらない字だけの入力は、アラビア文字を確かめたことにならない
        let arab = |text: &str| {
            let mut c = Counted::new(false);
            c.add(&Input { text: text.into(), ..Input::default() });
            (c.inputs, c.scripts[0])
        };
        assert_eq!([arab("\u{660}\u{621}\u{64d}"), arab("\u{621}\u{628}"), arab("\u{8a0}")], [(1, 0), (1, 1), (1, 1)]);
    }

    /// 入力の、文のほかの全部が `hb-shape` の引数になる（引数が同じ入力だけを、まとめて組む）。
    #[test]
    fn every_part_of_the_input_reaches_hb_shape() {
        let whole = Input {
            text: "x".into(),
            before: "\u{628}\u{64e}".into(),
            after: "a".into(),
            script: "Arab".into(),
            lang: "ur".into(),
            features: vec![("kern".into(), 0), ("ss01".into(), 1)],
            variations: vec![("wght".into(), 612.5)],
            point_size: Some(9.5),
            direction: Direction::Rtl,
        };
        let want = [
            "--direction=rtl",
            "--language=ur",
            "--script=Arab",
            "--unicodes-before=628,64E",
            "--unicodes-after=61",
            "--features=kern=0,ss01=1",
            "--variations=wght=612.5",
            "--font-ptem=9.5",
        ];
        assert_eq!(hb_args(&whole), want);
        assert_eq!(hb_args(&Input { text: "x".into(), ..Input::default() }), [""; 0]);
    }

    /// 前後の字と文字の種類が、組む所まで届く：前後の「ب」とつながると字形が変わる。
    #[test]
    fn the_neighbors_and_the_script_reach_the_engine() {
        let bytes = Arc::new(std::fs::read(format!("{TEST_FONTS}/Amiri-Regular.ttf")).unwrap());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        let shape = |before: &str, text: &str, after: &str, script: &str, direction| {
            let [before, text, after, script] = [before, text, after, script].map(String::from);
            let input = Input { before, text, after, script, direction, ..Input::default() };
            Harfrust.shape(&face, &[input]).unwrap().unwrap().remove(0)
        };
        let beh = |before, after| shape(before, "\u{628}", after, "", Direction::Auto)[0].glyph;
        let forms = [beh("", ""), beh("", "\u{628}"), beh("\u{628}", "\u{628}"), beh("\u{628}", "")];
        assert!((0..4).all(|k| !forms[..k].contains(&forms[k])), "{forms:?}");
        // ラテン文字の区切りとして組めば、つながらない
        let latin = shape("\u{628}", "\u{628}", "\u{628}", "Latn", Direction::Rtl)[0].glyph;
        assert!(
            latin != forms[2] && shape("\u{628}", "\u{628}", "\u{628}", "Arab", Direction::Rtl)[0].glyph == forms[2]
        );
    }

    /// 方式を決めた照らしは、前後の字と文字の種類を受け取らない。理由の文まで見る。
    #[test]
    fn items_are_refused_where_they_cannot_be_shaped() {
        let refused = |list: &[&str]| run(&args(list)).unwrap_err();
        let e = refused(&["--fonts", TEST_FONTS, "--items", "--against", "sumie", "--method", "ot"]);
        assert!(e.contains("方式を決めない"), "{e}");
        let bytes = Arc::new(std::fs::read(format!("{TEST_FONTS}/Amiri-Regular.ttf")).unwrap());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        for input in [
            Input { before: "\u{628}".into(), ..Input::default() },
            Input { after: "\u{628}".into(), ..Input::default() },
            Input { script: "Arab".into(), ..Input::default() },
        ] {
            assert_eq!(Sumie { method: ShapeMethod::OpenType }.shape(&face, &[input]).unwrap_err(), ITEMS_REFUSED);
        }
    }

    /// シリア文字だけのつなぎの形が必ず当たる語と、ティフナグの語が、足した文にある（この道具の試験は組まない：字を持つ書体が
    /// `tests/fonts/` にない。形が変わることは、本家で 1 つずつ切って確かめた）。
    #[test]
    fn the_added_texts_reach_every_joining_form() {
        let has = |part: &str| RTL_SAMPLES.iter().flat_map(|s| s.1.split(' ')).any(|w| w == part || w.ends_with(part));
        // `fin2`：つながらない字のあとの、語の終わりのアラフ。`fin3`：ダラト・リシュのあと
        assert!(has("\u{717}\u{710}") && has("\u{715}\u{710}") && has("\u{72a}\u{710}"));
        // `init`・`medi`・`fina`：つながる字が 3 つ以上。`med2`：リシュのあとの、語の中のアラフ
        assert!(has("\u{721}\u{720}\u{71f}\u{710}") && has("\u{72a}\u{710}\u{712}"));
        assert!(RTL_SAMPLES.iter().any(|s| s.1.chars().all(|c| ('\u{2d30}'..='\u{2d67}').contains(&c))));
    }

    /// 同じ組版どうしを同じ向きで比べると、何も確かめていないのに「違い 0」になるので、組む前に断る。
    #[test]
    fn the_same_engine_on_both_sides_is_an_error() {
        let same =
            |list: &[&str]| run(&args(&[&["--fonts", TEST_FONTS], list].concat())).unwrap_err().contains("向きも同じ");
        assert!(same(&["--base", "hb"]));
        assert!(same(&["--base", "hb", "--direction", "rtl"]));
        assert!(same(&["--against", "harfrust"]));
        assert!(!same(&["--against", "harfrust", "--against-direction", "rtl", "--filter", "どの書体でもない"]));
    }

    /// sumie に渡せない向きは、左から右に組まずに誤りにする。
    #[test]
    fn sumie_refuses_directions_it_cannot_take() {
        let bytes = Arc::new(std::fs::read(TEST_FONTS.to_string() + "/NotoSans-Regular.ttf").unwrap());
        let face = Face { file: Path::new(""), index: 0, bytes: &bytes };
        let shape = |direction| {
            Sumie { method: ShapeMethod::OpenType }
                .shape(&face, &[Input { text: "Hamlet".into(), direction, ..Input::default() }])
        };
        assert_eq!(shape(Direction::Ltr).unwrap().unwrap()[0].len(), 6);
        for (d, name) in [(Direction::Rtl, "rtl"), (Direction::Ttb, "ttb")] {
            assert!(shape(d).is_err_and(|e| e.contains("向き")), "{d:?}");
            // 道具としても、組む前に断る
            let list = ["--fonts", TEST_FONTS, "--method", "ot", "--against", "sumie", "--direction", name];
            assert!(run(&args(&list)).is_err_and(|e| e.contains("向き")), "{d:?}");
        }
        assert!(Direction::parse("--direction", "up").is_err());
    }

    #[test]
    fn tags_are_padded() {
        assert_eq!(tag("kern"), Tag::new(b"kern"));
        assert_eq!(tag("ab"), Tag::new(b"ab  "));
    }
}
