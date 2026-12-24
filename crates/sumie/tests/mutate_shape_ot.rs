//! OpenType の組版（GDEF・GSUB・GPOS・`kern`。M5 の単位 O）の、種つきの変異・爆弾・中止・小さいスタックの試験。確かめの中身は
//! `sumie::fuzzing::shape_ot`（ファズの対象と同じ）。

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sumie::fuzzing::{Check, OT_TAIL, OtInput, OtOutcome, ot_shape, ot_shape_most, shape_ot};
use sumie::{Cancel, FontKey, FontLimits, FontSet, FontSource, Never};
use sumie_testkit::alloc::{Heap, assert_heap_within, measure};
use sumie_testkit::chacha::ChaCha;
use sumie_testkit::font_gen::ot::hostile::{CRAFTED, KINDS, Part, SMALL, TAIL, bombs, random_file, seeds};
use sumie_testkit::stack::on_small_stack;

fn set_of(file: &[u8]) -> Option<FontSet> {
    let sources = [FontSource { key: FontKey([1; 32]), data: Arc::new(file.to_vec()) }];
    FontSet::new(&sources, &FontLimits::DEFAULT, &Never).ok().filter(|s| !s.is_empty())
}

/// 種を、書体のファイルと終わりのバイトに分ける。
fn split(seed: &[u8]) -> (Vec<u8>, [u8; OT_TAIL]) {
    let (file, tail) = seed.split_at(seed.len() - TAIL);
    (file.to_vec(), tail.try_into().unwrap())
}

/// 表 `tag` を、名前を変えて隠した書体。
fn without(file: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let mut f = file.to_vec();
    let rows = 12..12 + 16 * usize::from(u16::from_be_bytes([f[4], f[5]]));
    let row = rows.step_by(16).find(|&r| &f[r..r + 4] == tag);
    // 表は名前の順に並ぶので、順の変わらない名前にする
    if let Some(r) = row {
        f[r + 3] -= 1;
    }
    f
}

/// 表 `tag` の、型 `kind` の lookup を、どれも知らない型に替えた書体（0 なら、表ごと隠す）。
fn without_kind(file: &[u8], (tag, kind): Part) -> Vec<u8> {
    if kind == 0 {
        return without(file, &tag);
    }
    let mut f = file.to_vec();
    // 変異で壊れた位置は、表の外を指すことがある（0 と読む）
    let short = |f: &[u8], at: usize| f.get(at..at + 2).map_or(0, |b| usize::from(b[0]) << 8 | usize::from(b[1]));
    let long = |f: &[u8], at: usize| short(f, at) << 16 | short(f, at + 2);
    let Some(row) = (12..12 + 16 * short(&f, 4)).step_by(16).find(|&r| f[r..r + 4] == tag) else { return f };
    let list = long(&f, row + 8) + short(&f, long(&f, row + 8) + 8);
    let extension = if &tag == b"GSUB" { 7 } else { 9 };
    for i in 0..short(&f, list) {
        let lookup = list + short(&f, list + 2 + 2 * i);
        let mut kinds = vec![lookup];
        if short(&f, lookup) == extension {
            kinds = (0..short(&f, lookup + 4)).map(|k| lookup + short(&f, lookup + 6 + 2 * k) + 2).collect();
        }
        for at in kinds {
            if short(&f, at) == usize::from(kind) {
                f[at] = 0xff;
            }
        }
    }
    f
}

/// 終わりのバイトの求めで組んだとき、`parts` のどれも結果に効くか（その型の lookup を殺すと、字形か位置が変わる）。
fn works(file: &[u8], parts: &[Part]) -> bool {
    let (font, tail) = split(file);
    let shape = |f: &[u8]| set_of(f).map(|s| shape_ot(&s, &tail, &Never).digest);
    let own = shape(&font);
    own.is_some() && parts.iter().all(|&p| shape(&without_kind(&font, p)) != own)
}

/// ファズの種（どれも、名前の型の lookup が結果に効く）。
fn effective_seeds() -> Vec<(String, Vec<u8>)> {
    seeds(&works)
}

/// 変異 1 件：GDEF・GSUB・GPOS・`kern` のどれか 1 つの表の中に、1〜4 か所、1・2 バイトを端の数・元の値 ± 1・乱数に書き換える。字の
/// 並びと求めも替える。
fn mutated(rng: &mut ChaCha, seed: &[u8]) -> (Vec<u8>, [u8; OT_TAIL]) {
    let (mut f, mut tail) = split(seed);
    let number = |b: &[u8]| b.iter().fold(0usize, |v, &b| v << 8 | usize::from(b));
    let rows: Vec<(usize, usize)> = (12..12 + 16 * number(&f[4..6]))
        .step_by(16)
        .filter(|&r| [b"GDEF", b"GSUB", b"GPOS", b"kern"].iter().any(|t| &f[r..r + 4] == *t))
        .map(|r| (number(&f[r + 8..r + 12]), number(&f[r + 12..r + 16])))
        .collect();
    let (at, len) = *rng.pick(&rows).unwrap();
    for _ in 0..rng.range(1, 4) {
        let size = 1 + usize::try_from(rng.below(2)).unwrap();
        // 半分は、位置と数の並ぶ頭の 96 バイトに
        let room = if rng.chance(1, 2) { (len - size).min(96) } else { len - size };
        let k = at + usize::try_from(rng.below(room as u64 + 1)).unwrap();
        let old = number(&f[k..k + size]) as u32;
        let new = match rng.below(6) {
            0 => 0,
            1 => u32::MAX,
            2 => old.wrapping_add(1),
            3 => old.wrapping_sub(1),
            4 => old ^ 1 << rng.below(8 * size as u64),
            _ => rng.next_u32(),
        };
        f[k..k + size].copy_from_slice(&new.to_be_bytes()[4 - size..]);
    }
    for b in &mut tail {
        if rng.chance(1, 4) {
            *b = rng.below(256) as u8;
        }
    }
    (f, tail)
}

/// 確かめを通り、数えた確保 = ヒープの確保、返し忘れなし（`twice` なら、2 度目も同じ）。
fn check(what: &str, twice: bool, run: &dyn Fn() -> OtOutcome) -> OtOutcome {
    let (out, heap) = measure(run);
    heap_matches(what, &out, &heap);
    assert_eq!((out.check, out.cancelled, out.limited), (Check::Ok, false, false), "{what} {out:?}");
    if twice {
        assert_eq!(run(), out, "{what}：2 度目");
    }
    out
}

fn heap_matches(what: &str, out: &OtOutcome, heap: &Heap) {
    assert_eq!(heap.current, 0, "{what}：返していない確保");
    assert_heap_within(heap, out.counted_peak, 0, what);
    assert_eq!(heap.total, out.charged_total, "{what}：数えない確保");
    assert!(heap.count <= out.charges, "{what}：確保の回数 {} > 数えた {}", heap.count, out.charges);
}

fn seed_dir() -> String {
    format!("{}/../../fuzz/seeds/shape_ot", env!("CARGO_MANIFEST_DIR"))
}

/// ファズの種が、組み立て器の出すものと同じ（ずれない）。書き直すのは `write_shape_ot_seeds`。
#[test]
fn fuzz_seeds_match_the_builder() {
    assert_eq!(TAIL, OT_TAIL);
    let want = effective_seeds();
    for (name, data) in &want {
        assert!(std::fs::read(format!("{}/{name}", seed_dir())).unwrap() == *data, "{name}");
    }
}

#[test]
#[ignore = "手で回す：組み立て器を変えたときに、種と、歩数の控えを書き直す"]
fn write_shape_ot_seeds() {
    std::fs::create_dir_all(seed_dir()).unwrap();
    for (name, data) in effective_seeds() {
        std::fs::write(format!("{}/{name}", seed_dir()), data).unwrap();
    }
    let [steps, work] = steps_and_work();
    std::fs::write(STEPS, steps).unwrap();
    std::fs::write(WORK, work).unwrap();
}

/// 種の爆弾は、40 字で頭打ちに当たる。どれも結果に効く。
#[test]
fn seeds_of_bombs_reach_the_limits() {
    let seeds = effective_seeds();
    for (name, _, _) in SMALL {
        let file = &seeds.iter().find(|s| s.0.strip_prefix("bomb-") == Some(name)).unwrap().1;
        let (font, tail) = split(file);
        let out = shape_ot(&set_of(&font).unwrap(), &tail, &Never);
        assert_eq!((out.capped, out.complex, out.exhausted), limits_of(name, true), "{name} {out:?}");
        let plain = [b"GPOS", b"GSUB", b"kern"].iter().fold(font, |f, t| without(&f, t));
        assert!(shape_ot(&set_of(&plain).unwrap(), &tail, &Never).digest != out.digest, "{name}：何も当たらない");
    }
}

/// 手作りの種は、挙げた型の lookup が結果に効く。`spent-kern` は GSUB で歩数を使い切り、`kern` 表を当てない。
#[test]
fn crafted_seeds_do_what_they_say() {
    let seeds = effective_seeds();
    for (name, parts) in CRAFTED {
        let file = &seeds.iter().find(|s| s.0 == name).unwrap().1;
        for &p in parts {
            assert!(works(file, &[p]), "{name}：{p:?}");
        }
        let (font, tail) = split(file);
        assert_eq!(shape_ot(&set_of(&font).unwrap(), &tail, &Never).exhausted, name == "spent-kern", "{name}");
        // GSUB で使い切ったあとは、`kern` 表があってもなくても同じ
        let digest = |f: &[u8]| shape_ot(&set_of(f).unwrap(), &tail, &Never).digest;
        assert_eq!(digest(&font), digest(&without(&font, b"kern")), "{name}");
    }
}

/// 表の変異。半分は種から、半分は、その場で引いた乱数の表から。
#[test]
fn shaping_survives_seeded_mutations() {
    let (hard, plain): (Vec<_>, Vec<_>) = effective_seeds().into_iter().partition(|s| s.0.starts_with("bomb-"));
    let mut rng = ChaCha::from_u64(0x5eed_0710);
    // 名前ごとの、組めた数と、挙げた型の lookup が結果に効いた数
    let mut seen: Vec<(usize, Vec<usize>)> = KINDS.iter().map(|k| (0, vec![0; k.2.len()])).collect();
    let n = 12_000;
    for k in 0..n {
        let kind = k / 2 % KINDS.len();
        let fresh;
        let (name, seed) = if k % 2 == 0 {
            // 爆弾は 1 件が重いので、少なく
            let s = if k % 16 == 0 { &hard[k / 16 % hard.len()] } else { &plain[k / 2 % plain.len()] };
            (s.0.as_str(), &s.1)
        } else {
            // 名前の型の表がある書体まで引き直す（`kern` は、いつもは作らない）
            let has = |f: &Vec<u8>| KINDS[kind].2.iter().all(|&p| without_kind(f, p) != *f);
            fresh = (0..).map(|_| random_file(&mut rng, &KINDS[kind].1)).find(has).unwrap();
            (KINDS[kind].0, &fresh)
        };
        let (file, mut tail) = mutated(&mut rng, seed);
        if name.starts_with("bomb-") {
            tail[11] %= 2;
        }
        let Some(fonts) = set_of(&file) else { continue };
        let what = format!("{k} 件目（{name}）");
        let out = check(&what, k % 8 == 0, &|| shape_ot(&fonts, &tail, &Never));
        if k % 2 == 1 {
            let changes = |p: &Part| {
                set_of(&without_kind(&file, *p)).is_some_and(|s| shape_ot(&s, &tail, &Never).digest != out.digest)
            };
            seen[kind].0 += 1;
            for (n, p) in seen[kind].1.iter_mut().zip(KINDS[kind].2) {
                *n += usize::from(changes(p));
            }
        }
    }
    let all: usize = seen.iter().map(|s| s.0).sum();
    assert!(all > n * 9 / 20, "{seen:?}");
    for ((name, ..), (shaped, worked)) in KINDS.iter().zip(&seen) {
        assert!(
            worked.iter().all(|&n| n * 20 > *shaped),
            "{name}：{shaped} 件のうち {worked:?} 件しか効いていない {seen:?}"
        );
    }
}

/// 種と、小さい爆弾を長い並びで、大きい爆弾をその並びで組んだときの、歩数とダイジェスト・手間。
fn steps_and_work() -> [String; 2] {
    let mut now = Vec::new();
    for (name, seed) in effective_seeds() {
        let (file, tail) = split(&seed);
        now.push((name, shape_ot(&set_of(&file).unwrap(), &tail, &Never)));
    }
    for (name, _, text) in SMALL {
        let font = bombs(2).into_iter().find(|b| b.0 == name).unwrap().1;
        now.push((format!("long-{name}"), on_bomb(&set_of(&font.build()).unwrap(), &text.repeat(20), &Never)));
    }
    for (name, font, text) in bombs(60) {
        now.push((format!("large-{name}"), on_bomb(&set_of(&font.build()).unwrap(), &text, &Never)));
    }
    let steps = now.iter().map(|(n, o)| format!("{n} {} {:016x}\n", o.steps, o.digest)).collect();
    [steps, now.iter().map(|(n, o)| format!("{n} {}\n", o.work)).collect()]
}

const STEPS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/shape_ot_steps.txt");
const WORK: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/shape_ot_work.txt");

/// 歩数の数え方と結果が変わらない。歩数は頭打ちを通して値に効くので、変えたら版の変更になる（determinism.md §8.1）。種と爆弾を
/// 変えたときは `write_shape_ot_seeds` で書き直す。
#[test]
fn steps_and_results_do_not_change() {
    same(&steps_and_work()[0], STEPS);
}

/// 払う手間が変わらない（払い忘れは、ほかの試験では見つからない）。値には効かないので、係数か払う所を変えたら
/// `write_shape_ot_seeds` で書き直してよい。
#[test]
fn work_does_not_change() {
    same(&steps_and_work()[1], WORK);
}

fn same(now: &str, file: &str) {
    let want = std::fs::read_to_string(file).unwrap();
    let moved: Vec<_> = now.lines().zip(want.lines()).filter(|(a, b)| a != b).collect();
    assert!(now == want, "{moved:#?}");
}

/// 爆弾が当たる頭打ち（字形の数・計画・歩数）。`small` は種の大きさ。
fn limits_of(name: &str, small: bool) -> (bool, bool, bool) {
    match name {
        "doubling" | "nested-doubling" => (true, false, false),
        "shared-features" | "repeated-feature" if small => (false, false, false),
        "shared-features" | "repeated-feature" => (false, true, false),
        // 飛ばす字形は lookup ごとに 1 度しか見ないので、頭打ちに届かない。同じまとまりの並びと `kern` も
        "far-pairs" | "one-cluster" | "wide-kern" => (false, false, false),
        _ => (false, false, true),
    }
}

/// 爆弾の書体を、その字の並びで組む求め。
fn on_bomb(fonts: &FontSet, text: &str, cancel: &dyn Cancel) -> OtOutcome {
    let all = [b"ccmp", b"kern", b"liga", b"mark", b"rvrn", b"ss01", b"ss02"].map(|t| (*t, 1, 0, false));
    let input = OtInput {
        text,
        scripts: &[*b"latn"],
        langs: &[],
        features: &all,
        ranges: &[],
        coords: &[0, -1],
        join_marks: true,
        hide: false,
        rtl: false,
    };
    ot_shape(fonts, 0, &input, cancel, &mut |_| ())
}

/// 爆弾は、版に入る頭打ちで続く：断らず、落ちず、手間は歩数の持ち分で抑えられる。
#[test]
fn bombs_stop_at_the_limits() {
    for (name, font, text) in bombs(1000) {
        let fonts = set_of(&font.build()).unwrap();
        let out = check(name, true, &|| on_bomb(&fonts, &text, &Never));
        println!("{name}：{out:?}");
        let chars = text.chars().count() as u64;
        assert!(out.steps <= (chars << 10) + (1 << 14), "{name} {out:?}");
        assert!(out.glyphs as u64 <= 32 * chars + (1 << 10), "{name} {out:?}");
        assert!(out.work <= ot_shape_most(&out), "{name} {out:?}");
        let hit = (out.capped, out.complex, out.exhausted);
        assert_eq!(hit, limits_of(name, false), "{name} {out:?}");
    }
}

/// 字のすぐ後ろに見えない字があっても、合字の候補と文脈の規則は先にふるう（ふるわないと、1 字に数千の候補のある書体が、短い文で持ち分を使い
/// 切る）。見えない字の種類が多すぎて覚え切れないときだけ、候補の全部を比べる。
#[test]
fn hidden_characters_do_not_open_every_candidate() {
    let (_, font, _) = bombs(100).into_iter().find(|b| b.0 == "cold-candidates").unwrap();
    let fonts = set_of(&font.build()).unwrap();
    let steps = |text: &str| {
        let all = [(*b"liga", 1, 0, false)];
        let input = OtInput {
            text,
            scripts: &[*b"latn"],
            langs: &[],
            features: &all,
            ranges: &[],
            coords: &[],
            join_marks: true,
            hide: true,
            rtl: false,
        };
        let out = ot_shape(&fonts, 0, &input, &Never, &mut |_| ());
        assert_eq!((out.check, out.exhausted), (Check::Ok, false), "{text:?}");
        out.steps
    };
    let plain = steps("eb");
    // 候補は 4 つの lookup に 800 個ずつ：ふるえば 16 個で 1 歩
    assert!((200..400).contains(&plain), "{plain}");
    for between in ["\u{200f}", "\u{200b}\u{200b}", "\u{ad}\u{200e}", "\u{2060}\u{200f}\u{200b}"] {
        let hidden = steps(&format!("e{between}b"));
        assert!(hidden < plain + 100, "{between:?}：{plain} から {hidden}");
    }
}

/// 決まった回数だけ読んだら立つ中止の印。
struct AfterCalls {
    left: AtomicU32,
}

impl Cancel for AfterCalls {
    fn cancelled(&self) -> bool {
        self.left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err()
    }
}

/// 途中のどこで中止しても、勘定が崩れず、確保をすべて返す。中止は、印が立った最初の確かめで返る。
#[test]
fn shaping_survives_cancellation() {
    let mut checked = 0;
    for (name, font, text) in bombs(60) {
        let fonts = set_of(&font.build()).unwrap();
        let full = on_bomb(&fonts, &text, &Never);
        let checks = u32::try_from(full.work >> 16).unwrap();
        for calls in (0..checks).step_by(usize::try_from(checks / 8 + 1).unwrap()) {
            let c = AfterCalls { left: AtomicU32::new(calls) };
            let (out, heap) = measure(|| on_bomb(&fonts, &text, &c));
            assert_eq!((out.check, out.cancelled, heap.current), (Check::Ok, true, 0), "{name}：{calls} 回で中止");
            assert!(out.work < (u64::from(calls) + 2) << 16, "{name}：{calls} 回で {} 単位まで回った", out.work);
            checked += 1;
        }
    }
    assert!(checked > 40, "{checked}");
}

/// 種と爆弾を、128 KiB のスタックで組む。
#[test]
fn shaping_on_a_small_stack() {
    for (name, seed) in effective_seeds() {
        let (file, tail) = split(&seed);
        let out = on_small_stack(move || shape_ot(&set_of(&file).unwrap(), &tail, &Never));
        assert_eq!(out.check, Check::Ok, "{name}");
    }
    for (name, font, text) in bombs(60) {
        let file = font.build();
        let out = on_small_stack(move || on_bomb(&set_of(&file).unwrap(), &text, &Never));
        assert_eq!(out.check, Check::Ok, "{name}");
    }
}

/// 波かっこの深さを見て、`lines` の `at` 行目から始まるブロックの終わりの行。
fn block_end(lines: &[&str], at: usize) -> usize {
    let (mut depth, mut opened) = (0i32, false);
    for (i, l) in lines.iter().enumerate().skip(at) {
        let code = l.split("//").next().unwrap();
        for c in code.chars() {
            depth += i32::from(c == '{') - i32::from(c == '}');
            opened |= c == '{';
        }
        if opened && depth <= 0 {
            return i;
        }
    }
    lines.len() - 1
}

/// 並びを順に見る口。
#[rustfmt::skip]
const WALKS: [&str; 23] = [
    ".any(", ".all(", ".find(", ".find_map(", ".position(", ".rposition(", ".for_each(", ".try_for_each(", ".fold(", ".try_fold(",
    ".reduce(", ".count()", ".max()", ".min()", ".max_by_key(", ".min_by_key(", ".max_by(", ".min_by(", ".contains(", ".nth(",
    ".skip_while(", ".map_while(", ".eq(",
];

/// `src` のループと、並びを順に見る口のうち、中で手間も歩数も払わず、すぐ上に「手間：」の注（だれが払うか・なぜ払わなくてよいか）もない
/// ものの行。`text::ot` の外の 2 分の探索（`lower_bound`）も拾う。字面で書き忘れを拾う目安なので、払いが一部の枝の中だけにあるもの、
/// `filter(…).next()` のようなつなぎ、注の誤りは見ない：足りているかは、手間の控えと `searches_pay_first` などが見る。
fn unpaid(src: &str) -> Vec<String> {
    const PAYS: [&str; 5] = [".spend(", "steps.take(", "take_steps(", "take_light(", "take_subtable("];
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let code = l.split("//").next().unwrap().trim();
        // 上に続く注の中の「手間：」
        let notes = lines[..i].iter().rev().take_while(|l| l.trim().starts_with("//"));
        let said = notes.into_iter().any(|l| l.contains("手間："));
        let has = |word| code.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == word);
        let is_loop = has("while") || has("loop") || has("for") && has("in");
        let body = &lines[i..=block_end(&lines, i)];
        let pays = body.iter().any(|l| PAYS.iter().any(|p| l.split("//").next().unwrap().contains(p)));
        // 数の範囲の `(1..=3).contains(…)` は、並びを見ない
        let range = |w, before: &str| {
            w == ".contains(" && before.ends_with(')') && before.rsplit('(').next().unwrap().contains("..")
        };
        let walks = WALKS.iter().any(|&w| code.split_once(w).is_some_and(|(before, _)| !range(w, before)));
        if code.contains("lower_bound") || !said && (is_loop && !pays || walks) {
            out.push(format!("{}：{code}", i + 1));
        }
    }
    out
}

/// 走査が拾う書き方と、拾わない書き方。
#[test]
fn the_scan_sees_loops_and_walks() {
    let seen = |body: &str| unpaid(&format!("fn f() {{\n{body}\n}}")).len();
    for bad in [
        "for g in list {\n}",
        "let r = loop {\n};",
        "return loop {\n};",
        "1 => while a {\n}",
        "'all: for g in list {\n}",
        "for g in list {\nsteps.take_remembered(1);\n}",
        "for g in list { // budget.spend(1)\n}",
        "// 払わない\nfor g in list {\n}",
        "list.as_slice().contains(&g)",
        "(1..n).any(f)",
        "// 手間：上で払った\nlower_bound(list, f)",
    ] {
        assert_eq!(seen(bad), 1, "{bad}");
    }
    for walk in WALKS {
        assert_eq!(seen(&format!("list.iter(){walk}")), 1, "{walk}");
    }
    for good in [
        "for g in list {\nbudget.spend(1)?;\n}",
        "// 手間：4 つ\n// 続き\nfor g in list {\n}",
        "impl Plain for Link {}",
        "Ok((1..=3).contains(&format))",
    ] {
        assert_eq!(seen(good), 0, "{good}");
    }
}

/// `text::ot`（中のフォルダも）と、その使う `buffer`・`steps` のループは、中で払うか、だれが払うかを「手間：」の注に書く。2 分の探索は、払う口
/// （`table::search`・`table::find_record`）だけに書く。
#[test]
fn loops_pay_or_say_why() {
    let text = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/text"));
    let (mut left, mut files) = (vec![text.join("ot")], vec![text.join("buffer.rs"), text.join("steps.rs")]);
    while let Some(dir) = left.pop() {
        for p in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() { left.push(p) } else { files.push(p) }
        }
    }
    files.retain(|p| p.extension().is_some_and(|e| e == "rs") && !p.ends_with("tests.rs"));
    files.sort();
    assert!(files.len() >= 11, "{files:?}");
    let mut loops = 0;
    for p in files {
        let src = std::fs::read_to_string(&p).unwrap();
        loops += src.lines().filter(|l| l.trim().starts_with("for ") || l.trim().starts_with("while ")).count();
        assert_eq!(unpaid(&src), [""; 0], "{}", p.display());
    }
    assert!(loops > 50, "{loops}");
}
