//! `ot-diff`：乱数の GDEF・GSUB・GPOS・`kern` の表を持つ書体を、手元の本家の HarfBuzz（`hb-shape`）か harfrust と、sumie
//! （`fuzzing::ot_shape`）で組んで、字形の番号・まとまり・送り・ずれを全部比べる（M5 の単位 O）。実際の書体に出ない組み合わせ（入れ子の
//! 文脈・合字の部分と記号・筆記体のつなぎの付け替え・見えない字）の決めを、動かした結果だけから確かめる。正は本家（Chrome と同じ）で、
//! harfrust は古い動きを残す所がある。
//!
//! `ot-diff [--count N] [--seed N] [--jobs N] [--gsub 型,型] [--gpos 型,型] [--kern] [--show N] [--save <フォルダ>]
//! [--against hb|harfrust] [--confirm] [--direction ltr|rtl|ttb] [--own sumie|harfrust|hb] [--against-direction <向き>]`
//!
//! 違いが出たら、違いが残る間だけ書体の表と字の並びを小さくしてから出す（`--save` で、その書体も書く）。まとまりは字ごとに数え、見えない字は、半分の入力で
//! 残し、半分で消す。向きは `--direction`（ふつうは左から右）。sumie は縦をまだ組まないので、誤りになる（黙って左から右に組まない）。`rtl` では、4 件に 3 件を右から左に書く文字（ターナ。組み方の特別な決めがない）として、表の `latn` を `thaa` に
//! 替えて組む：左から右に書く文字に右から左を頼むと、本家も harfrust も字の並びを裏返して左から右に組むだけで、右から左の道を通らない（残りの
//! 1 件は、その道を見る。sumie の `ot_shape` は字の並びを裏返さないので、sumie と比べるときは全部をターナにする）。乱数の表には、つなぎの形・`rtla`・`rtlm`・`vert`・縦の送りの表（`vmtx`・`VORG`）がない：それらは `shape-diff` で見る
//! （シリア文字だけのつなぎの形と `rtla` は、`--method auto --direction rtl` のときだけ入力に出る）。鏡になる字（括弧）も乱数の字にないので、
//! 鏡の誤りは `shape-diff --direction rtl` で見る。見えない字を消す半分の入力では、まとまりを比べない（付け替えの決めは H のもの。残りの半分で比べる）。`--own` は sumie の代わりに比べるもの、`--against-direction` は相手だけの向き：sumie なしで向きの口を
//! 確かめる（同じ相手どうしで、向きをわざと違えて、違いが出る）のに使う。同じ組版で向きも同じなら、誤りにする（何も確かめない）。`--confirm` は、harfrust と違ったものだけを本家にも確かめる（`--against harfrust` のとき）。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use harfrust::{
    BufferClusterLevel, BufferFlags, Feature, FontRef, Language, NormalizedCoord, Script, ShapeOptions, ShaperData,
    ShaperInstance, Tag, UnicodeBuffer,
};
use sumie::fuzzing::{Check, OtInput, ot_shape};
use sumie::{FontKey, FontLimits, FontSet, FontSource};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::ot::random::{ALL, Want, coords, font, spec, text};
use sumie_testkit::font_gen::ot::{LayoutSpec, Spec, Sub};

use crate::shape_diff::{Direction, Shaped, describe, difference};

/// 求める feature：名前・値・字の範囲（なければ全体）。
type Asked = ([u8; 4], u32, Option<(u32, u32)>);

/// 組む入力 1 つ。
#[derive(Debug, Clone, PartialEq)]
struct Case {
    spec: Spec,
    text: String,
    german: bool,
    /// 名前・値・範囲（字の番号。`None` なら全体）
    features: Vec<Asked>,
    coords: [i16; 2],
    /// 見えない字を消すか（HarfBuzz の既定。書体に空白の字形がないので、並びから消える）。でなければ、ふつうの字形と同じに残す
    hide: bool,
    /// 右から左に書く文字（ターナ）として組むか。でなければラテン
    thaana: bool,
}

impl Case {
    /// 組むときの文字の種類（ISO 15924）と、表の中の名前。
    fn script(&self) -> ([u8; 4], [u8; 4]) {
        if self.thaana { (*b"Thaa", *b"thaa") } else { (*b"Latn", *b"latn") }
    }

    /// 表の `latn` を `thaa` に替えて、ターナとして組む形にする。
    fn into_thaana(mut self) -> Self {
        self.thaana = true;
        rename_script(&mut self.spec, *b"latn", *b"thaa");
        self
    }
}

fn rename_script(spec: &mut Spec, from: [u8; 4], to: [u8; 4]) {
    for t in [&mut spec.gsub, &mut spec.gpos].into_iter().flatten() {
        t.scripts.iter_mut().filter(|s| s.tag == from).for_each(|s| s.tag = to);
    }
}

/// いつも当てる feature（harfrust の既定の組のうち、乱数の表に出るもの）。
const DEFAULT: [[u8; 4]; 8] = [*b"ccmp", *b"curs", *b"dist", *b"kern", *b"liga", *b"mark", *b"mkmk", *b"rvrn"];

fn random_case(r: &mut ChaCha, want: &Want<'_>) -> Case {
    let spec = spec(r, want);
    let text = text(r);
    let coords = coords(r);
    let n = text.chars().count() as u64;
    let mut features = Vec::new();
    for t in [*b"ss01", *b"ss02", *b"liga", *b"kern", *b"ccmp"] {
        if !r.chance(1, 2) {
            continue;
        }
        let value = r.below(4) as u32;
        let range = r.chance(1, 3).then(|| {
            let from = r.below(n);
            (from as u32, (from + r.range(1, 4)) as u32)
        });
        features.push((t, value, range));
    }
    let mut case = Case { spec, text, german: r.chance(1, 3), features, coords, hide: r.chance(1, 2), thaana: false };
    plain_alternates(r, &mut case);
    case
}

/// 選び替え（GSUB 3）のある表では、1 つの lookup を値の違う feature が指さないようにする：HarfBuzz は、2 つの値をつなげた大きな数を
/// 番号に使う（作りの都合で決まる値。sumie は、名前の順で初めの 0 でない値を使う）。
fn plain_alternates(r: &mut ChaCha, case: &mut Case) {
    let Some(t) = case.spec.gsub.as_mut().filter(|t| t.lookups.iter().any(|l| l.kind == 3)) else { return };
    if r.chance(1, 2) {
        for f in &mut case.features {
            *f = (f.0, f.1.min(1), None);
        }
        return;
    }
    let mut used = Vec::new();
    for f in &mut t.features {
        f.1.retain(|l| !used.contains(l));
        used.extend(&f.1);
    }
    t.variations.clear();
    for s in &mut t.scripts {
        for l in s.default.iter_mut().chain(s.langs.iter_mut().map(|l| &mut l.1)) {
            l.required = None;
        }
    }
}

fn harfrust(bytes: &[u8], case: &Case, direction: Direction) -> Vec<Shaped> {
    let font = FontRef::from_index(bytes, 0).expect("組み立てた書体");
    let data = ShaperData::new(&font);
    let instance = ShaperInstance::from_coords(&font, case.coords.map(NormalizedCoord::from_bits));
    let shaper = data.shaper(&font).instance(Some(&instance)).build();
    let mut buffer = UnicodeBuffer::new();
    for (c, i) in case.text.chars().zip(0u32..) {
        buffer.add(c, i);
    }
    buffer.set_script(Script::from_iso15924_tag(Tag::new(&case.script().0)).expect("文字の種類"));
    buffer.set_direction(direction.harfrust().expect("向きを決めて呼ぶ"));
    buffer.set_cluster_level(BufferClusterLevel::MonotoneCharacters);
    if !case.hide {
        buffer.set_flags(BufferFlags::PRESERVE_DEFAULT_IGNORABLES);
    }
    if case.german {
        buffer.set_language("de".parse::<Language>().expect("de"));
    }
    let features: Vec<Feature> = case
        .features
        .iter()
        .map(|(t, v, range)| match range {
            // harfrust の範囲の終わりは、渡したものより 1 つ前になる（終わりの字に当たらない）
            Some((a, b)) => Feature::new(Tag::new(t), *v, *a as usize..*b as usize + 1),
            None => Feature::new(Tag::new(t), *v, ..),
        })
        .collect();
    let out = shaper.shape(buffer, ShapeOptions::new().features(&features));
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
}

/// 手元の `hb-shape`（本家の HarfBuzz）。harfrust が本家と違うときの見分けに使う。1 件ごとに 1 度起動する。
fn hb_shape(bytes: &[u8], case: &Case, direction: Direction) -> Vec<Shaped> {
    let file =
        std::env::temp_dir().join(format!("ot-diff-{}-{:?}.ttf", std::process::id(), std::thread::current().id()));
    std::fs::write(&file, bytes).expect("書体を書く");
    let mut c = std::process::Command::new("hb-shape");
    c.args(["--output-format=json", "--no-glyph-names", "--cluster-level=1"]);
    if !case.hide {
        c.arg("--preserve-default-ignorables");
    }
    c.arg(format!("--script={}", tag(&case.script().0))).arg(direction.hb().expect("向きを決めて呼ぶ"));
    if case.german {
        c.arg("--language=de");
    }
    let features: Vec<String> = case
        .features
        .iter()
        .map(|(t, v, range)| match range {
            Some((a, b)) => format!("{}[{a}:{b}]={v}", tag(t)),
            None => format!("{}={v}", tag(t)),
        })
        .collect();
    if !features.is_empty() {
        c.arg(format!("--features={}", features.join(",")));
    }
    let at = case.coords.map(|c| f64::from(c) / 16384.0);
    c.arg(format!("--variations=AAAA={},BBBB={}", at[0], at[1]));
    c.arg(format!("--unicodes={}", case.text.chars().map(|c| format!("{:x}", c as u32)).collect::<Vec<_>>().join(",")));
    let out = c.arg(&file).output().expect("hb-shape");
    let _ = std::fs::remove_file(&file);
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && text.is_empty() {
        // 字形が 1 つも残らなければ、空の行
        return Vec::new();
    }
    let json = crate::json::Json::parse(&text);
    let json = json.unwrap_or_else(|e| panic!("hb-shape：{e}：{c:?}：{out:?}"));
    let n = |g: &crate::json::Json, k: &str| g.get(k).and_then(crate::json::Json::num).unwrap_or(0.0) as i32;
    json.arr()
        .iter()
        .map(|g| Shaped {
            glyph: n(g, "g") as u32,
            cluster: n(g, "cl") as u32,
            advance: [n(g, "ax"), n(g, "ay")],
            offset: [n(g, "dx"), n(g, "dy")],
        })
        .collect()
}

/// sumie が組める向きか（組めない向きは、黙って左から右に組まずに誤りにする）。
fn sumie_takes(direction: Direction) -> Result<(), String> {
    if matches!(direction, Direction::Ltr | Direction::Rtl) {
        return Ok(());
    }
    Err(format!("sumie の ot_shape は、向き {direction:?} をまだ受け取らない"))
}

fn sumie(bytes: &Arc<Vec<u8>>, case: &Case, direction: Direction) -> Result<Vec<Shaped>, String> {
    sumie_takes(direction)?;
    let source = FontSource { key: FontKey([0; 32]), data: Arc::clone(bytes) as _ };
    let set = FontSet::new(&[source], &FontLimits::DEFAULT, &sumie::Never).map_err(|e| format!("集まり：{e:?}"))?;
    let mut features: Vec<([u8; 4], u32, u32, bool)> =
        DEFAULT.iter().map(|&t| (t, 1, u32::from(t != *b"rvrn"), false)).collect();
    let mut ranges = Vec::new();
    for &(t, v, range) in &case.features {
        match (range, features.iter_mut().find(|f| f.0 == t)) {
            (None, Some(f)) => f.1 = v,
            (None, None) => features.push((t, v, 1, false)),
            // 0 のままの範囲は、ないのと同じ
            (Some(_), None) if v == 0 => {}
            (Some((a, b)), f) => {
                ranges.push((t, a, b, v));
                match f {
                    Some(f) => f.3 = true,
                    None => features.push((t, 0, 1, true)),
                }
            }
        }
    }
    ranges.sort_unstable();
    let langs: &[[u8; 4]] = if case.german { &[*b"DEU "] } else { &[] };
    let input = OtInput {
        text: &case.text,
        scripts: &[case.script().1],
        langs,
        features: &features,
        ranges: &ranges,
        coords: &case.coords,
        join_marks: false,
        hide: case.hide,
        rtl: direction == Direction::Rtl,
    };
    let mut out = Vec::new();
    let seen = ot_shape(&set, 0, &input, &sumie::Never, &mut |g| {
        out.push(Shaped { glyph: g.glyph, cluster: g.cluster, advance: g.advance, offset: g.offset });
    });
    if seen.check != Check::Ok || seen.exhausted || seen.capped || seen.complex || seen.limited {
        return Err(format!("{seen:?}"));
    }
    Ok(out)
}

/// `--confirm` で本家に確かめる件数の上限（1 件ごとにプログラムを 1 度起動する）。
const MAX_CONFIRM: usize = 500;

/// 自分の側の組版（組めない書体と向きは誤り）。
type Own = fn(&Arc<Vec<u8>>, &Case, Direction) -> Result<Vec<Shaped>, String>;

/// 相手の組版。
type Engine = fn(&[u8], &Case, Direction) -> Vec<Shaped>;

/// 照らす組。
#[derive(Clone, Copy)]
struct Pair {
    own: Own,
    others: &'static [Engine],
    /// 自分と相手の向き（ふだんは同じ）
    directions: [Direction; 2],
    /// 左から右に書く文字に右から左を頼む入力も入れるか
    latin: bool,
}

const HARFRUST: &[Engine] = &[harfrust];
const BOTH: &[Engine] = &[harfrust, hb_shape];

/// どの相手とも違えば、種類（1 つ目の相手との）と両方の結果。
fn compare(case: &Case, pair: Pair) -> Option<(String, String, String)> {
    let bytes = Arc::new(font(&case.spec).build());
    let own = (pair.own)(&bytes, case, pair.directions[0]);
    let mut kind = None;
    let mut seen = Vec::new();
    // 見えない字を消したときのまとまりの付け替えは H の決めなので、比べない
    let plain = |mut v: Vec<Shaped>| {
        v.iter_mut().filter(|_| case.hide).for_each(|g| g.cluster = 0);
        v
    };
    let own = own.map(plain);
    for other in pair.others {
        let a = plain(other(&bytes, case, pair.directions[1]));
        let found = match &own {
            Err(e) => e.clone(),
            Ok(b) => difference(&a, b)?.to_string(),
        };
        kind.get_or_insert(found);
        seen.push(describe(&a));
    }
    Some((kind?, seen.join("\n      "), own.map(|b| describe(&b)).unwrap_or_default()))
}

/// 1 か所だけ小さくしたもの。
fn smaller(c: &Case) -> Vec<Case> {
    let mut out = Vec::new();
    for skip in 0..c.text.chars().count() {
        let text: String = c.text.chars().enumerate().filter(|(i, _)| *i != skip).map(|x| x.1).collect();
        // 字の番号が変わるので、範囲のある feature のときは終わりだけを削る
        if !text.is_empty() && (skip + 1 == c.text.chars().count() || c.features.iter().all(|f| f.2.is_none())) {
            out.push(Case { text, ..c.clone() });
        }
    }
    for k in 0..c.features.len() {
        let mut d = c.clone();
        d.features.remove(k);
        out.push(d);
        if c.features[k].2.is_some() {
            let mut d = c.clone();
            d.features[k].2 = None;
            out.push(d);
        }
    }
    if c.german {
        out.push(Case { german: false, ..c.clone() });
    }
    let varied = |t: &Option<LayoutSpec>| t.as_ref().is_some_and(|t| !t.variations.is_empty());
    if c.coords != [0; 2] && !varied(&c.spec.gsub) && !varied(&c.spec.gpos) {
        out.push(Case { coords: [0; 2], ..c.clone() });
    }
    let with = |f: &dyn Fn(&mut Spec)| {
        let mut d = c.clone();
        f(&mut d.spec);
        d
    };
    out.push(with(&|s| s.gdef = None));
    out.push(with(&|s| s.gsub = None));
    out.push(with(&|s| s.gpos = None));
    for k in 0..c.spec.kern.len() {
        out.push(with(&|s| {
            s.kern.remove(k);
        }));
    }
    if let Some(g) = &c.spec.gdef {
        out.push(with(&|s| s.gdef.as_mut().unwrap().mark_classes = None));
        out.push(with(&|s| s.gdef.as_mut().unwrap().mark_sets = None));
        out.push(with(&|s| s.gdef.as_mut().unwrap().store = None));
        for k in 0..g.classes.as_ref().map_or(0, |c| c.list.len()) {
            out.push(with(&|s| {
                s.gdef.as_mut().unwrap().classes.as_mut().unwrap().list.remove(k);
            }));
        }
    }
    for gpos in [false, true] {
        let Some(t) = (if gpos { &c.spec.gpos } else { &c.spec.gsub }) else { continue };
        let edit = |f: &dyn Fn(&mut LayoutSpec)| {
            with(&|s| f(if gpos { s.gpos.as_mut().unwrap() } else { s.gsub.as_mut().unwrap() }))
        };
        for k in 0..t.features.len() {
            for i in 0..t.features[k].1.len() {
                out.push(edit(&|t| {
                    t.features[k].1.remove(i);
                }));
            }
        }
        for k in 0..t.variations.len() {
            out.push(edit(&|t| {
                t.variations.remove(k);
            }));
        }
        for k in 0..t.lookups.len() {
            let l = &t.lookups[k];
            if l.flag != 0 {
                out.push(edit(&|t| t.lookups[k].flag = 0));
            }
            if l.filter.is_some() {
                out.push(edit(&|t| t.lookups[k].filter = None));
            }
            if l.extended {
                out.push(edit(&|t| t.lookups[k].extended = false));
            }
            for i in 0..l.subs.len() {
                if l.subs.len() > 1 {
                    out.push(edit(&|t| {
                        t.lookups[k].subs.remove(i);
                    }));
                }
                for smaller in smaller_sub(&l.subs[i]) {
                    out.push(edit(&|t| t.lookups[k].subs[i] = smaller.clone()));
                }
            }
        }
    }
    out
}

/// 並びから 1 つずつ抜いたもの。
fn fewer<T: Clone>(v: &[T]) -> Vec<Vec<T>> {
    (0..v.len())
        .map(|k| {
            let mut w = v.to_vec();
            w.remove(k);
            w
        })
        .collect()
}

fn smaller_sub(s: &Sub) -> Vec<Sub> {
    let mut out = Vec::new();
    match s {
        Sub::Single(m) => out.extend(fewer(m).into_iter().map(Sub::Single)),
        Sub::Lists(m) => {
            out.extend(fewer(m).into_iter().map(Sub::Lists));
            for (k, x) in m.iter().enumerate() {
                for w in fewer(&x.1) {
                    let mut m = m.clone();
                    m[k].1 = w;
                    out.push(Sub::Lists(m));
                }
            }
        }
        Sub::Ligatures(m) => {
            out.extend(fewer(m).into_iter().map(Sub::Ligatures));
            for (k, x) in m.iter().enumerate() {
                for w in fewer(&x.1) {
                    let mut m = m.clone();
                    m[k].1 = w;
                    out.push(Sub::Ligatures(m));
                }
            }
        }
        Sub::Reverse(a, m, b) => {
            out.extend(fewer(m).into_iter().map(|m| Sub::Reverse(a.clone(), m, b.clone())));
            out.extend(fewer(a).into_iter().map(|a| Sub::Reverse(a, m.clone(), b.clone())));
            out.extend(fewer(b).into_iter().map(|b| Sub::Reverse(a.clone(), m.clone(), b)));
        }
        Sub::Glyphs(m) => {
            out.extend(fewer(m).into_iter().map(Sub::Glyphs));
            for (k, x) in m.iter().enumerate() {
                for w in smaller_rules(&x.1) {
                    let mut m = m.clone();
                    m[k].1 = w;
                    out.push(Sub::Glyphs(m));
                }
            }
        }
        Sub::Classes(c, classes, sets) => {
            for (k, x) in sets.iter().enumerate() {
                for w in smaller_rules(x.as_deref().unwrap_or(&[])) {
                    let mut sets = sets.clone();
                    sets[k] = Some(w);
                    out.push(Sub::Classes(c.clone(), classes.clone(), sets));
                }
            }
        }
        Sub::Covers(lists, records) => {
            out.extend(fewer(records).into_iter().map(|r| Sub::Covers(lists.clone(), r)));
            for k in 0..3 {
                for w in fewer(&lists[k]).into_iter().filter(|w| k != 1 || !w.is_empty()) {
                    let mut lists = lists.clone();
                    lists[k] = w;
                    out.push(Sub::Covers(lists, records.clone()));
                }
            }
        }
        Sub::Values(f, m) => out.extend(fewer(m).into_iter().map(|m| Sub::Values(*f, m))),
        Sub::Pairs(f, m) => out.extend(fewer(m).into_iter().map(|m| Sub::Pairs(*f, m))),
        Sub::Cursive(m) => out.extend(fewer(m).into_iter().map(Sub::Cursive)),
        Sub::Marks(n, a, b) => {
            out.extend(fewer(a).into_iter().map(|a| Sub::Marks(*n, a, b.clone())));
            out.extend(fewer(b).into_iter().map(|b| Sub::Marks(*n, a.clone(), b)));
        }
        Sub::MarkLigatures(n, a, b) => {
            out.extend(fewer(a).into_iter().map(|a| Sub::MarkLigatures(*n, a, b.clone())));
            out.extend(fewer(b).into_iter().map(|b| Sub::MarkLigatures(*n, a.clone(), b)));
        }
        _ => {}
    }
    out
}

fn smaller_rules(rules: &[sumie_testkit::font_gen::ot::Rule]) -> Vec<Vec<sumie_testkit::font_gen::ot::Rule>> {
    let mut out = fewer(rules);
    for (k, r) in rules.iter().enumerate() {
        let mut put = |f: &dyn Fn(&mut sumie_testkit::font_gen::ot::Rule)| {
            let mut w = rules.to_vec();
            f(&mut w[k]);
            out.push(w);
        };
        for i in 0..r.back.len() {
            put(&|r| {
                r.back.remove(i);
            });
        }
        for i in 0..r.input.len() {
            put(&|r| {
                r.input.remove(i);
            });
        }
        for i in 0..r.ahead.len() {
            put(&|r| {
                r.ahead.remove(i);
            });
        }
        for i in 0..r.records.len() {
            put(&|r| {
                r.records.remove(i);
            });
        }
    }
    out
}

/// 同じ種類の違いが残る間、小さくする。
fn shrink(case: Case, pair: Pair) -> Case {
    let Some(kind) = compare(&case, pair).map(|x| x.0) else { return case };
    let mut now = case;
    while let Some(next) =
        smaller(&now).into_iter().find(|c| *c != now && compare(c, pair).is_some_and(|x| x.0 == kind))
    {
        now = next;
    }
    now
}

/// `cases` のうち、相手のどれとも違うもの（番号の順）。
fn differing(cases: &[usize], seed: u64, want: &Want<'_>, jobs: usize, pair: Pair) -> Vec<usize> {
    let (next, bad) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some(&k) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if compare(&case_of(seed, k, want, pair), pair).is_some() {
                        bad.lock().unwrap_or_else(|e| e.into_inner()).push(k);
                    }
                }
            });
        }
    });
    let mut bad = bad.into_inner().unwrap_or_else(|e| e.into_inner());
    bad.sort_unstable();
    bad
}

fn case_of(seed: u64, k: usize, want: &Want<'_>, pair: Pair) -> Case {
    let case = random_case(&mut ChaCha::from_u64(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ k as u64), want);
    let thaana = pair.directions[1] == Direction::Rtl && !(pair.latin && k.is_multiple_of(4));
    if thaana { case.into_thaana() } else { case }
}

pub fn run(args: &[String]) -> Result<(), String> {
    use crate::corpus::{arg, num_arg};
    crate::corpus::check_args(
        args,
        &[
            "--count",
            "--seed",
            "--jobs",
            "--gsub",
            "--gpos",
            "--show",
            "--save",
            "--against",
            "--own",
            "--direction",
            "--against-direction",
        ],
        &["--kern", "--confirm"],
        0,
    )?;
    let kinds = |name: &str| -> Result<Option<Vec<u16>>, String> {
        let Some(list) = arg(args, name) else { return Ok(None) };
        let one = |s: &str| s.parse::<u16>().map_err(|e| format!("{name} {s}：{e}"));
        list.split(',').filter(|s| !s.is_empty()).map(one).collect::<Result<_, _>>().map(Some)
    };
    let (gsub, gpos, kern) = (kinds("--gsub")?, kinds("--gpos")?, args.iter().any(|a| a == "--kern"));
    // 型を選んだら、書いたものだけを作る
    let all = gsub.is_none() && gpos.is_none() && !kern;
    let (gsub, gpos) = (gsub.unwrap_or_default(), gpos.unwrap_or_default());
    let want = if all { ALL } else { Want { gsub: &gsub, gpos: &gpos, kern, varied: true, odd: true } };
    let (count, seed) = (num_arg::<usize>(args, "--count", 20_000)?, num_arg::<u64>(args, "--seed", 1)?);
    let others: &[Engine] = match arg(args, "--against").unwrap_or("hb") {
        "harfrust" => HARFRUST,
        "hb" => &[hb_shape],
        o => return Err(format!("--against は harfrust・hb（{o} は知らない）")),
    };
    if count == 0 {
        return Err("--count は 1 以上（0 件では、何も確かめない）".into());
    }
    let own = match arg(args, "--own").unwrap_or("sumie") {
        "sumie" => sumie,
        "harfrust" => |b: &Arc<Vec<u8>>, c: &Case, d: Direction| Ok(harfrust(b, c, d)),
        "hb" => |b: &Arc<Vec<u8>>, c: &Case, d: Direction| Ok(hb_shape(b, c, d)),
        o => return Err(format!("--own は sumie・harfrust・hb（{o} は知らない）")),
    };
    let direction = |name: &str, or: Direction| match arg(args, name) {
        None => Ok(or),
        Some("auto") => Err(format!("{name} は ltr・rtl・ttb（乱数の字は文字の種類を決めて組むので、auto はない）")),
        Some(d) => Direction::parse(name, d),
    };
    let first = direction("--direction", Direction::Ltr)?;
    let latin = arg(args, "--own").is_some_and(|o| o != "sumie");
    let pair = Pair { own, others, directions: [first, direction("--against-direction", first)?], latin };
    let confirm = args.iter().any(|a| a == "--confirm");
    if confirm && (arg(args, "--against") != Some("harfrust") || arg(args, "--own") == Some("hb")) {
        return Err("--confirm は --against harfrust と使う（--own hb は、本家と必ず同じになるので使えない）".into());
    }
    if arg(args, "--own").is_none_or(|o| o == "sumie") {
        sumie_takes(pair.directions[0])?;
    }
    let names = [arg(args, "--own").unwrap_or("sumie"), arg(args, "--against").unwrap_or("hb")];
    if names[0] == names[1] && pair.directions[0] == pair.directions[1] {
        return Err(format!(
            "自分と相手がどちらも {} で、向きも同じ：--own か --against か --against-direction を変える",
            names[0]
        ));
    }
    let jobs = num_arg::<usize>(args, "--jobs", 4)?.max(1);
    let mut bad = differing(&(0..count).collect::<Vec<_>>(), seed, &want, jobs, pair);
    if confirm {
        // harfrust と違うもののうち、本家の HarfBuzz が sumie と同じものは、harfrust の側の誤り
        if bad.len() > MAX_CONFIRM {
            return Err(format!(
                "harfrust との違いが {} 件：--confirm は {MAX_CONFIRM} 件まで（--count を減らす）",
                bad.len()
            ));
        }
        let all = bad.len();
        bad = differing(&bad, seed, &want, jobs, Pair { others: BOTH, ..pair });
        println!("本家の HarfBuzz は {} と同じ {}", arg(args, "--own").unwrap_or("sumie"), all - bad.len());
    }
    let pair = Pair { others: if confirm { BOTH } else { others }, ..pair };
    for &k in bad.iter().take(num_arg::<usize>(args, "--show", 3)?) {
        let case = shrink(case_of(seed, k, &want, pair), pair);
        let (kind, a, b) = compare(&case, pair).unwrap_or_default();
        println!(
            "---- {k} 件目：{kind}\n{:?}（{}・独 {}・座標 {:?}）",
            case.text,
            tag(&case.script().0),
            case.german,
            case.coords
        );
        println!("feature {:?}", case.features.iter().map(|f| (tag(&f.0), f.1, f.2)).collect::<Vec<_>>());
        print_spec(&case.spec);
        if let Some(dir) = arg(args, "--save") {
            let file = std::path::Path::new(dir).join(format!("ot-diff-{k}.ttf"));
            std::fs::write(&file, font(&case.spec).build()).map_err(|e| format!("{}：{e}", file.display()))?;
        }
        println!("相手  {a}\n自分  {b}");
    }
    let [own, against] = pair.directions;
    println!("自分 {}（{own:?}）・相手 {}（{against:?}）・入力 {count}・違い {}", names[0], names[1], bad.len());
    if bad.is_empty() { Ok(()) } else { Err(format!("違い {}", bad.len())) }
}

fn tag(t: &[u8; 4]) -> String {
    String::from_utf8_lossy(t).into_owned()
}

fn print_spec(s: &Spec) {
    if let Some(g) = &s.gdef {
        println!("GDEF 分類 {:?}", g.classes.as_ref().map(|c| &c.list));
        println!("     記号の分類 {:?}・組 {:?}", g.mark_classes.as_ref().map(|c| &c.list), g.mark_sets);
    }
    for (name, t) in [("GSUB", &s.gsub), ("GPOS", &s.gpos)] {
        let Some(t) = t else { continue };
        for x in &t.scripts {
            println!("{name} {} {:?} {:?}", tag(&x.tag), x.default, x.langs);
        }
        println!("{name} feature {:?}", t.features.iter().map(|f| (tag(&f.0), &f.1)).collect::<Vec<_>>());
        for v in &t.variations {
            println!("{name} 可変 {v:?}");
        }
        for (k, l) in t.lookups.iter().enumerate() {
            println!("{name} lookup {k}：型 {} 旗 {:#x} 組 {:?}", l.kind, l.flag, l.filter);
            for x in &l.subs {
                println!("    {x:?}");
            }
        }
    }
    for k in &s.kern {
        println!("kern {k:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 乱数の表の結果が変わらない。この 4,000 件が本家の HarfBuzz（`hb-shape` 15.2.0）と全部同じことは、手元で確かめた
    /// （`ot-diff --seed 7 --count 4000`）。乱数の表の作り方を変えたら、そこで確かめ直してから書き換える。harfrust とは、記号の縦の位置・
    /// 切った字・ちょうど半分の差分の丸め・座標がすべて既定のときの可変の条件（harfrust は見ない）・同じ鍵がいくつもある並び・`kern` の形 2 の端と形 3 など、本家と harfrust の違う所だけが違う。
    #[test]
    fn random_tables_keep_their_results() {
        let mut all = blake3::Hasher::new();
        let pair = Pair { own: sumie, others: HARFRUST, directions: [Direction::Ltr; 2], latin: false };
        for k in 0..4000 {
            let case = case_of(7, k, &ALL, pair);
            for g in sumie(&Arc::new(font(&case.spec).build()), &case, Direction::Ltr).expect("頭打ちに当たらない")
            {
                let cluster = if case.hide { 0 } else { g.cluster as i32 };
                for v in [g.glyph as i32, cluster, g.advance[0], g.advance[1], g.offset[0], g.offset[1]] {
                    all.update(&v.to_be_bytes());
                }
            }
            all.update(b"/");
        }
        assert_eq!(all.finalize().to_hex()[..16], *"8314596eac0ab7a2");
        assert_eq!(differing(&(0..4000).collect::<Vec<_>>(), 7, &ALL, 4, pair).len(), 806);
    }

    /// 同じ相手どうしは、どの向きでも同じ。相手だけ向きを替えると、ほとんどの並びで違いが出る（向きの口が、組む所まで届いている）。
    #[test]
    fn a_wrong_direction_is_found() {
        let own = |b: &Arc<Vec<u8>>, c: &Case, d: Direction| Ok(harfrust(b, c, d));
        let cases: Vec<usize> = (0..200).collect();
        let all = [Direction::Ltr, Direction::Rtl, Direction::Ttb];
        for a in all {
            for b in all {
                let pair = Pair { own, others: HARFRUST, directions: [a, b], latin: true };
                let n = differing(&cases, 7, &ALL, 4, pair).len();
                if a == b { assert_eq!(n, 0, "{a:?}") } else { assert!(n > 150, "{a:?} {b:?}：{n}") }
            }
        }
    }

    /// 右から左の道を持たない組版（字の並びを裏返して、左から右に組むだけ）を見つける。ラテンとして頼むと、harfrust は裏返すだけなので、
    /// それを「自分の側」に置く（表の名前も `latn` に戻す）。
    #[test]
    fn a_run_that_is_only_reversed_is_found() {
        let own = |_: &Arc<Vec<u8>>, c: &Case, d: Direction| {
            let mut c = Case { thaana: false, ..c.clone() };
            rename_script(&mut c.spec, *b"thaa", *b"latn");
            Ok(harfrust(&font(&c.spec).build(), &c, d))
        };
        let n = |direction, step: usize| {
            let cases: Vec<usize> = (0..400usize).filter(|k| k.is_multiple_of(4) == (step == 0)).collect();
            differing(&cases, 7, &ALL, 4, Pair { own, others: HARFRUST, directions: [direction; 2], latin: true }).len()
        };
        assert_eq!([n(Direction::Rtl, 0), n(Direction::Ltr, 0), n(Direction::Ltr, 1)], [0; 3]);
        let found = n(Direction::Rtl, 1);
        assert!(found > 100, "{found}");
    }

    /// sumie に渡せない向きは、左から右に組まずに誤りにする。
    #[test]
    fn sumie_refuses_directions_it_cannot_take() {
        let case = random_case(&mut ChaCha::from_u64(7), &ALL);
        let bytes = Arc::new(font(&case.spec).build());
        for d in [Direction::Auto, Direction::Ttb] {
            assert!(sumie(&bytes, &case, d).is_err(), "{d:?}");
        }
    }

    /// 組む前に断る：sumie に渡せない向き、使えない `--confirm`、何も確かめない組（同じ組版どうし・0 件）。
    #[test]
    fn useless_runs_are_refused() {
        for (list, why) in [
            ("--count 1 --direction ttb", "向き"),
            ("--count 1 --own hb --against harfrust --confirm", "--confirm"),
            ("--count 1 --own harfrust --against harfrust", "どちらも harfrust"),
            ("--count 1 --own hb --direction rtl", "どちらも hb"),
            ("--count 0 --against harfrust", "--count"),
        ] {
            let args: Vec<String> = list.split(' ').map(String::from).collect();
            let e = run(&args).expect_err(list);
            assert!(e.contains(why) && !e.starts_with("違い"), "{list}：{e}");
        }
    }
}
