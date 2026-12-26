//! `compare-sumie`：sumie の描いたものを resvg・撮影済みの Chrome の絵と比べ、NFR-11（一致）の合否を出す（M2 から。ADR-15・
//! ADR-35 (1)・ADR-56 (1)・ADR-61・ADR-89 (2)・ADR-101 (2)・ADR-102・ADR-103・ADR-199・ADR-205 (1)(2)・ADR-267 (2)・ADR-268）。
//!
//! **Chrome を起こさない**：撮影済みの絵だけを使い、絵のない文書は「絵なし」と数えて resvg と比べる。撮り直せない絵の置き場
//! （[`SHOTS`]）は、`--cache` に渡さなくてもいつも読む。
//!
//! `compare-sumie [--root <index.jsonl のあるフォルダ>] [--filter <道の一部>] [--all] [--limit N] [--jobs N] [--min-side N]
//! [--cache <dir>,…] [--fonts none|system|<フォルダ>] [--out <dir>]`
//!
//! - 集まり：既定は照合の集まり（`corpus/index.jsonl` の `scope` が in のもの。`--all` ですべて）と、このリポジトリの試しの
//!   SVG（`tests/svg/` の m0・m1-probe・m2-probe・m3-probe・m3・m4-probe・m4。倍率 1 で比べる：non-scaling の線などの試しは、
//!   Chrome の `<img>` の拡大と sumie の倍率の意味が違う。単位 4 の 3 回目のレビュー）。`--root` を渡せばそのフォルダの
//!   index.jsonl だけ
//! - 比べに意味のない印（未定義の振る舞い・animation・script）のものは外す。後のマイルストーンの機能の印のものも sumie を
//!   走らせ、`NotYet`・`Unsupported` を返せば理由ごとに数えて外し、描けば測る（ADR-89 (2)。印のあるものが黙って違う絵に
//!   崩れても見えるように。単位 4 の 3 回目のレビュー）。sumie のほかの断りは、例外（ADR-78 (4) のマークアップを含む実体）の
//!   ほかは外れに数える
//! - 倍率は `compare` と同じ（長い辺が `--min-side` に満たなければ整数倍）。resvg が読む段で断ったものは sumie の倍率 1 の
//!   大きさで同じ式で決める（ADR-205 (2)）。resvg と Chrome の絵は、`--cache` のフォルダ（`compare` か `compare-sumie` の出力。
//!   `report.jsonl` と `img/<id>-a.png`・`-b.png`）と置き場に、同じ道（名前を変えたら [`MOVED`]）・同じ入力のダイジェスト・同じ倍率のものがあれば使う。Chrome の
//!   絵は、同じ版と書いてあるものだけ。`--cache` の初めのフォルダ（渡さなければ置き場）が「前の回」で、数を比べる。2 つ目からは絵を
//!   借りるだけ。フォルダか `report.jsonl` がない・読めない行がある・使える行がない・同じ道が 2 行あるものは誤り
//! - 測るもの：sumie と resvg・sumie と Chrome・resvg と Chrome の差（`compare::measure`）と、sumie と Chrome・sumie と resvg の
//!   「大きな差の画素」（差が 128/255 以上で、相手の近傍 3 × 3 にも 64/255 以内の画素がないもの。縁のずれでなく要素の抜けや
//!   余分。ADR-103）
//! - **合否**（ADR-267 (2)）：「大きな崩れ」の線。[`gate`] に書く。一部か別の集まり（`--root`・`--filter`・`--limit`・`--all`）と
//!   既定でない `--min-side` の回は「参考」
//! - 前からの細かい基準（合否にしない。数を毎回報告し、前の回より悪くなれば理由を書く）：中身で群を分ける（試しの SVG は印を
//!   持たないので）。画像を含むもの（sumie が画像のデコーダを使ったもの）は Chrome とだけ 16/255・1%（ADR-113 (6)）、filter を
//!   含むもの（字面の印 `corpus::features` の `filter`。使わない filter の定義だけでも入る）とグラデーションを含むもの（同じく
//!   `gradient`）は 16/255・1%（ADR-35 (1)・ADR-199 (3)・ADR-205 (1)・ADR-206 (5)）、ほかは図形と単色の基準（8/255 を超える画素が
//!   2% 以下・平らな所の差 2/255 以下。ADR-15・ADR-56 (1)）
//! - 細かい基準で外れたもの（ADR-199 (1)）：sumie だけが断るもの・大きさが resvg と違うもの・大きな差の画素があるもの（ADR-103）、
//!   画像を含まないもので resvg と Chrome は基準の内なのに sumie が両方から外れるもの（ADR-101 (2)）、画像も filter も含まない
//!   もので Chrome と平らな所で違うもの（resvg と通っても。ADR-103。グラデーションだけを含むものにも当て、filter を含むものには
//!   当てない：ADR-205 (1)・ADR-206 (5)）、画像を含むもので Chrome と 16/255・1% で外れるもの
//! - 書体：`--fonts` を渡すと、その書体を sumie・resvg に渡し、同じ書体で撮った Chrome の絵と比べる（[`crate::gate_fonts`]。既定の
//!   `none` は、文字のある文書を外す）。書体の印を `report.jsonl` の `fonts` に書き、写しは印の同じものだけを使う（絵も、前の回の
//!   数も）
//! - 出力：`<out>/report.jsonl`（`judge` は合否、`basis` は当てた細かい基準、`*_pass` はその基準の合否、`big`・`big_r` は Chrome・
//!   resvg との大きな差の画素の数、`no_shot` は使える Chrome の絵がない理由）・`<out>/summary.txt`・`<out>/index.html`（合否と、不合格・
//!   人が見るもの・差の大きい順の一覧。絵は `<out>/img/`）。`--out` は写し・置き場と重ねられない（初めに絵を消すので）

mod gate;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sumie_testkit::jsonl::Line;

use crate::compare::{DEFAULT_MIN_SIDE, Metrics, measure};
use crate::corpus::{arg, workspace_root};
use crate::gate_fonts::{GateFonts, SumieInput, TEST_MARK, Used};
use crate::image::{self, Rgba};
use crate::oracle::{Fonts, Resvg, faces_used, shot_version};
use gate::{Counts, Gate};

/// 撮影済みの Chrome の絵の置き場（渡した書体の印・ワークスペースからの道・絵の枚数）。**撮り直せないので、消さない・上書きしない。**
///
/// いつも読むのは、渡し忘れても絵と比べるためと、絵のある文書がなくなったら必ず気づくため。新しく撮った絵の置き場も、ここに足す。
const SHOTS: [(Option<&str>, &str, usize); 2] =
    [(None, "local/compare/sumie-m4-9", 3554), (Some(TEST_MARK), "local/compare/sumie-m5-p2-1", 3813)];

/// 名前を変えた文書（撮ったときの道と、いまの道）。撮影済みの絵も、「前は比べた」の記録も、新しい道のものとして読む。
const MOVED: &[(&str, &str)] = &[];

/// 比べに意味がないので外す印（未定義の振る舞い・動き・スクリプト）。
const SKIP_MARKS: &[&str] = &["ub", "animation", "script"];

/// sumie の断りのうち、外れに数えない例外（ADR-78 (4)：マークアップを含む実体は断る）。
const EXPECTED_REFUSALS: &[&str] = &["MarkupEntity"];

/// 関門に足す試しの SVG のフォルダ（ワークスペースからの道。倍率 1 で比べる）。
const PROBE_DIRS: &[&str] = &[
    "tests/svg/m0",
    "tests/svg/m1-probe",
    "tests/svg/m2-probe",
    "tests/svg/m3-probe",
    "tests/svg/m3",
    "tests/svg/m4-probe",
    "tests/svg/m4",
];

/// 既知の差（わざと違えている所）：道・理由（ADR）・認めたときの差の上限（sumie と Chrome、sumie と resvg の 8/255 を超える画素の割合、Chrome との
/// 平らな所の差と大きな差の画素の数）。上限を超えれば理由のない候補に戻す（単位 4 の 3 回目のレビュー：道だけで認めると、
/// その絵がどれだけ崩れても合格になった）。割合の上限は認めたときの値 ＋ 0.5%。
struct Known {
    path: &'static str,
    reason: &'static str,
    sc_max: f64,
    sr_max: f64,
    flat_max: u8,
    big_max: u64,
}

/// 縁の反エイリアスの差（ADR-101 (5)）の 1 件。
const fn edge(path: &'static str, reason: &'static str, sc: f64, sr: f64) -> Known {
    Known { path, reason, sc_max: sc + 0.005, sr_max: sr + 0.005, flat_max: 2, big_max: 0 }
}

/// 決めた規則による差の 1 件（平らな所の差と大きな差の画素も、認めたときの値まで）。
const fn rule(path: &'static str, reason: &'static str, sc: f64, sr: f64, flat: u8, big: u64) -> Known {
    let sc_max = if sc + 0.005 > 1.0 { 1.0 } else { sc + 0.005 };
    Known { path, reason, sc_max, sr_max: sr + 0.005, flat_max: flat, big_max: big }
}

/// 既知の差（ADR-101 (5)・ADR-103）。絵の合否（[`gate`]）と、細かい基準の数え方の両方が使う。
const KNOWN: &[Known] = &[
    edge("real/flag-icons/flags/4x3/eac.svg", THIN, 0.02195, 0.02213),
    rule("real/flag-icons/flags/4x3/fk.svg", THIN, 0.01198, 0.01058, 0, 1),
    edge("real/tabler-icons/icons/outline/brand-doctrine.svg", THICK, 0.02105, 0.02002),
    edge("real/tabler-icons/icons/outline/creative-commons-off.svg", THICK, 0.02737, 0.02411),
    edge("real/tabler-icons/icons/outline/fish-off.svg", THICK, 0.02028, 0.02058),
    edge("real/tabler-icons/icons/outline/om.svg", THICK, 0.02471, 0.02437),
    edge("real/tabler-icons/icons/outline/rainbow-off.svg", THICK, 0.02137, 0.02025),
    edge("real/tabler-icons/icons/outline/square-rounded-chevrons-up.svg", THICK, 0.02075, 0.02079),
    edge("real/tabler-icons/icons/outline/storm.svg", THICK, 0.02589, 0.02542),
    edge("real/tabler-icons/icons/outline/world-map-off.svg", THICK, 0.02473, 0.02278),
    rule("resvg/tests/painting/stroke/control-points-clamping-1.svg", CLAMP, 0.00428, 0.01232, 0, 20),
    rule("resvg/tests/structure/svg/no-size.svg", SIZE, 0.57903, 0.0, 255, 91237),
    rule("tests/svg/m1-probe/size/width-only.svg", SIZE, 0.43333, 0.0, 255, 1296),
    rule("tests/svg/m1-probe/size/height-only.svg", SIZE, 0.6, 0.0, 255, 1740),
    rule("tests/svg/m1-probe/size/percent.svg", SIZE, 0.26667, 0.0, 128, 778),
    rule("tests/svg/m1-probe/size/fraction.svg", FRACTION, 1.0, 0.0, 0, 50),
    rule("tests/svg/m1-probe/size/em.svg", DEFAULTS, 0.21, 0.0, 255, 1186),
    rule("tests/svg/m1-probe/system-language.svg", DEFAULTS, 1.0, 0.0, 255, 10000),
    rule("tests/svg/m1-probe/has.svg", HAS, 1.0, 0.0, 255, 10000),
    rule("resvg/tests/painting/stroke-dasharray/even-count.svg", DASH, 0.00983, 0.01020, 0, 2),
    rule("resvg/tests/painting/stroke-dasharray/odd-count.svg", DASH, 0.01303, 0.01337, 0, 2),
    rule("resvg/tests/painting/stroke-dasharray/on-a-circle.svg", DASH, 0.01107, 0.01080, 0, 4),
    rule("resvg/tests/painting/stroke-dasharray/ws-separator.svg", DASH, 0.01287, 0.01317, 0, 2),
    rule("resvg/tests/painting/stroke-dashoffset/default.svg", DASH, 0.01287, 0.01317, 0, 2),
    rule("resvg/tests/painting/stroke-dashoffset/em-units.svg", DASH, 0.01287, 0.01317, 0, 2),
    rule("resvg/tests/painting/stroke-dashoffset/negative-value.svg", DASH, 0.01298, 0.01323, 0, 4),
    rule("resvg/tests/painting/stroke-dashoffset/px-units.svg", DASH, 0.01298, 0.01323, 0, 4),
    rule("resvg/tests/shapes/rect/ch-values.svg", FONT_UNITS, 0.35340, 0.51850, 255, 13420),
    rule("resvg/tests/shapes/rect/ex-values.svg", FONT_UNITS, 0.15040, 0.00375, 255, 5571),
    rule("resvg/tests/shapes/rect/lh-values.svg", FONT_UNITS, 0.07850, 0.65617, 255, 3117),
    rule("resvg/tests/shapes/rect/rlh-values.svg", FONT_UNITS, 0.07850, 0.65617, 255, 3117),
    rule("tests/svg/m3-probe/box-border.svg", BOX, 0.11640, 0.0, 204, 1164),
    rule("tests/svg/m3-probe/box-margin.svg", BOX, 0.19000, 0.0, 255, 1900),
    rule("tests/svg/m3-probe/box-outline.svg", BOX, 0.07560, 0.0, 255, 756),
    rule("tests/svg/m3-probe/box-padding.svg", BOX, 0.19000, 0.0, 255, 1900),
    rule("tests/svg/m3-probe/box-position.svg", BOX, 0.20000, 0.0, 255, 2000),
    rule("tests/svg/m3-probe/box-radius.svg", BOX, 0.08820, 0.0, 255, 774),
    rule("tests/svg/m3-probe/box-shadow-visible.svg", BOX, 0.29560, 0.0, 0, 68),
    rule("resvg/tests/masking/clipPath/recursive-on-child.svg", CLIP_CYCLE, 0.09607, 0.09660, 255, 3552),
    rule("resvg/tests/masking/clipPath/recursive-on-self.svg", CLIP_CYCLE, 0.09607, 0.09660, 255, 3552),
    rule("tests/svg/m3-probe/clip-twice.svg", CLIP_SUM_EDGE, 0.02420, 0.01670, 0, 10),
    rule("real/flag-icons/flags/4x3/ba.svg", SLIVER, 0.00582, 0.00746, 0, 103),
    rule("real/flag-icons/flags/4x3/im.svg", SLIVER, 0.01211, 0.00963, 0, 2),
    rule("real/flag-icons/flags/4x3/pf.svg", SLIVER, 0.01016, 0.01000, 0, 4),
    // marker を描くようになって集まりに入った（M3 の C5）
    rule("resvg/tests/painting/marker/marker-on-circle.svg", SHAPE_MARKER, 0.02145, 0.00790, 251, 464),
    rule("resvg/tests/painting/marker/marker-on-rect.svg", SHAPE_MARKER, 0.01400, 0.00018, 239, 460),
    rule("resvg/tests/painting/marker/marker-on-rounded-rect.svg", SHAPE_MARKER, 0.03010, 0.00208, 251, 912),
    rule("tests/svg/m3-probe/marker-on-rect.svg", SHAPE_MARKER, 0.03490, 0.01370, 255, 295),
    rule("resvg/tests/painting/marker/recursive-5.svg", USE_MARKER_CYCLE, 0.00620, 0.02688, 255, 134),
    rule("tests/svg/m3-probe/marker-zero-length.svg", ARROW_EDGE, 0.01100, 0.00550, 0, 2),
    // filter を描くようになって集まりに入った（M4 の D2）
    rule("resvg/tests/filters/feImage/self-recursive.svg", SELF_FEIMAGE, 0.09320, 0.00010, 255, 3724),
    rule("tests/svg/m4-probe/frac-offset-0.5.svg", FRAC_OFFSET, 0.00400, 0.00800, 0, 40),
    rule("tests/svg/m4/local/skew-extreme.svg", SKEW_EXTREME, 0.25000, 0.0, 255, 2500),
    rule("tests/svg/m4/local/rot-skewy-offset.svg", SKEW_EDGE, 0.01465, 0.03465, 0, 2),
    rule("tests/svg/m4/local/skew-rot-offset.svg", SKEW_EDGE, 0.01604, 0.04021, 0, 8),
    rule("tests/svg/m4/local/squash-rot-offset.svg", SKEW_EDGE, 0.01285, 0.01854, 0, 1),
    rule("tests/svg/m4/local/rot37-frac-offset.svg", LOCAL_FRAC_OFFSET, 0.01097, 0.06903, 0, 13),
    rule("tests/svg/m4/d2a/offset-from-beyond-box.svg", BEYOND_BOX, 0.30000, 0.07500, 255, 11998),
    // 色のプリミティブを描くようになって集まりに入った（M4 の E1a）
    rule("tests/svg/m4/e1/ct-funcs.svg", STEP_SPLIT, 0.00503, 0.00197, 0, 26),
    rule("tests/svg/m4/e1/rot-chains.svg", STEP_SPLIT, 0.00185, 0.00797, 1, 23),
    // 2 つの入りを描くようになって集まりに入った（M4 の E1b）
    rule(
        "real/fluent-emoji-color/assets/Backhand index pointing up/Medium-Dark/Color/backhand_index_pointing_up_color_medium-dark.svg",
        HARD_ALPHA,
        0.00415,
        0.00533,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Ballet shoes/Color/ballet_shoes_color.svg",
        HARD_ALPHA,
        0.00754,
        0.02350,
        0,
        10,
    ),
    rule(
        "real/fluent-emoji-color/assets/Clapping hands/Light/Color/clapping_hands_color_light.svg",
        HARD_ALPHA,
        0.00391,
        0.01236,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Cloud with rain/Color/cloud_with_rain_color.svg",
        HARD_ALPHA,
        0.00297,
        0.04614,
        0,
        2,
    ),
    rule("real/fluent-emoji-color/assets/Cockroach/Color/cockroach_color.svg", HARD_ALPHA, 0.01930, 0.02225, 0, 17),
    rule(
        "real/fluent-emoji-color/assets/Delivery truck/Color/delivery_truck_color.svg",
        HARD_ALPHA,
        0.00437,
        0.00923,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Eleven-thirty/Color/eleven-thirty_color.svg",
        HARD_ALPHA,
        0.00315,
        0.02442,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Fast up button/Color/fast_up_button_color.svg",
        HARD_ALPHA,
        0.00100,
        0.04064,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Hollow red circle/Color/hollow_red_circle_color.svg",
        HARD_ALPHA,
        0.01077,
        0.01703,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Input latin lowercase/Color/input_latin_lowercase_color.svg",
        HARD_ALPHA,
        0.00276,
        0.04030,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Judge/Medium-Dark/Color/judge_color_medium-dark.svg",
        HARD_ALPHA,
        0.00963,
        0.01609,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Leaf fluttering in wind/Color/leaf_fluttering_in_wind_color.svg",
        HARD_ALPHA,
        0.01601,
        0.01782,
        1,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Leftwards hand/Default/Color/leftwards_hand_color_default.svg",
        HARD_ALPHA,
        0.00325,
        0.00507,
        0,
        3,
    ),
    rule("real/fluent-emoji-color/assets/Light bulb/Color/light_bulb_color.svg", HARD_ALPHA, 0.00565, 0.01049, 0, 3),
    rule("real/fluent-emoji-color/assets/Male sign/Color/male_sign_color.svg", HARD_ALPHA, 0.00204, 0.04102, 1, 1),
    rule(
        "real/fluent-emoji-color/assets/Man beard/Light/Color/man_beard_color_light.svg",
        HARD_ALPHA,
        0.00762,
        0.01541,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man bouncing ball/Default/Color/man_bouncing_ball_color_default.svg",
        HARD_ALPHA,
        0.01421,
        0.02362,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man cartwheeling/Medium-Light/Color/man_cartwheeling_color_medium-light.svg",
        HARD_ALPHA,
        0.00885,
        0.01344,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man cook/Medium-Dark/Color/man_cook_color_medium-dark.svg",
        HARD_ALPHA,
        0.01142,
        0.01848,
        0,
        4,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man in manual wheelchair facing right/Medium/Color/man_in_manual_wheelchair_facing_right_color_medium.svg",
        HARD_ALPHA,
        0.01376,
        0.01563,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man kneeling/Medium/Color/man_kneeling_color_medium.svg",
        HARD_ALPHA,
        0.00499,
        0.00772,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man kneeling/Medium-Dark/Color/man_kneeling_color_medium-dark.svg",
        HARD_ALPHA,
        0.00363,
        0.00724,
        0,
        4,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man playing water polo/Default/Color/man_playing_water_polo_color_default.svg",
        HARD_ALPHA,
        0.01599,
        0.02241,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man walking/Default/Color/man_walking_color_default.svg",
        HARD_ALPHA,
        0.00489,
        0.01230,
        0,
        4,
    ),
    rule(
        "real/fluent-emoji-color/assets/Man with white cane/Medium/Color/man_with_white_cane_color_medium.svg",
        HARD_ALPHA,
        0.00624,
        0.01272,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Manual wheelchair/Color/manual_wheelchair_color.svg",
        HARD_ALPHA,
        0.00634,
        0.03058,
        0,
        6,
    ),
    rule(
        "real/fluent-emoji-color/assets/Ninja/Medium-Dark/Color/ninja_color_medium-dark.svg",
        HARD_ALPHA,
        0.00989,
        0.01280,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Ok hand/Light/Color/ok_hand_color_light.svg",
        HARD_ALPHA,
        0.00736,
        0.00513,
        0,
        3,
    ),
    rule("real/fluent-emoji-color/assets/Pen/Color/pen_color.svg", HARD_ALPHA, 0.00381, 0.00915, 0, 3),
    rule(
        "real/fluent-emoji-color/assets/Person beard/Medium-Light/Color/person_beard_color_medium-light.svg",
        HARD_ALPHA,
        0.00999,
        0.01336,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person bouncing ball/Light/Color/person_bouncing_ball_color_light.svg",
        HARD_ALPHA,
        0.01226,
        0.01820,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person in lotus position/Dark/Color/person_in_lotus_position_color_dark.svg",
        HARD_ALPHA,
        0.00748,
        0.01242,
        0,
        4,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person pouting/Light/Color/person_pouting_color_light.svg",
        HARD_ALPHA,
        0.01015,
        0.01166,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person raising hand/Default/Color/person_raising_hand_color_default.svg",
        HARD_ALPHA,
        0.01097,
        0.01119,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person running facing right/Medium-Light/Color/person_running_facing_right_color_medium-light.svg",
        HARD_ALPHA,
        0.00822,
        0.00967,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person surfing/Medium/Color/person_surfing_color_medium.svg",
        HARD_ALPHA,
        0.01115,
        0.03006,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person taking bath/Dark/Color/person_taking_bath_color_dark.svg",
        HARD_ALPHA,
        0.01421,
        0.02029,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person taking bath/Default/Color/person_taking_bath_color_default.svg",
        HARD_ALPHA,
        0.01342,
        0.02009,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Person with white cane/Default/Color/person_with_white_cane_color_default.svg",
        HARD_ALPHA,
        0.00688,
        0.01320,
        0,
        4,
    ),
    rule("real/fluent-emoji-color/assets/Play button/Color/play_button_color.svg", HARD_ALPHA, 0.00108, 0.04405, 0, 2),
    rule(
        "real/fluent-emoji-color/assets/Prince/Default/Color/prince_color_default.svg",
        HARD_ALPHA,
        0.01501,
        0.01828,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Raised back of hand/Default/Color/raised_back_of_hand_color_default.svg",
        HARD_ALPHA,
        0.00325,
        0.00483,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Raising hands/Medium-Light/Color/raising_hands_color_medium-light.svg",
        HARD_ALPHA,
        0.00413,
        0.00967,
        0,
        8,
    ),
    rule(
        "real/fluent-emoji-color/assets/Right-facing fist/Medium-Light/Color/right-facing_fist_color_medium-light.svg",
        HARD_ALPHA,
        0.00289,
        0.00415,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Thumbs up/Light/Color/thumbs_up_color_light.svg",
        HARD_ALPHA,
        0.00439,
        0.00782,
        0,
        2,
    ),
    rule(
        "real/fluent-emoji-color/assets/Triangular ruler/Color/triangular_ruler_color.svg",
        HARD_ALPHA,
        0.00046,
        0.00722,
        0,
        2,
    ),
    rule("real/fluent-emoji-color/assets/Up arrow/Color/up_arrow_color.svg", HARD_ALPHA, 0.00122, 0.03745, 1, 2),
    rule("real/fluent-emoji-color/assets/Volleyball/Color/volleyball_color.svg", HARD_ALPHA, 0.00865, 0.02201, 0, 2),
    rule("real/fluent-emoji-color/assets/Wolf/Color/wolf_color.svg", HARD_ALPHA, 0.00704, 0.00875, 0, 1),
    rule(
        "real/fluent-emoji-color/assets/Woman beard/Medium-Dark/Color/woman_beard_color_medium-dark.svg",
        HARD_ALPHA,
        0.01182,
        0.02340,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman cook/Dark/Color/woman_cook_color_dark.svg",
        HARD_ALPHA,
        0.01003,
        0.01978,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman deaf/Medium-Dark/Color/woman_deaf_color_medium-dark.svg",
        HARD_ALPHA,
        0.00674,
        0.01242,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman elf/Light/Color/woman_elf_color_light.svg",
        HARD_ALPHA,
        0.01320,
        0.01730,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman in manual wheelchair/Medium-Light/Color/woman_in_manual_wheelchair_color_medium-light.svg",
        HARD_ALPHA,
        0.01176,
        0.01722,
        0,
        3,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman running facing right/Dark/Color/woman_running_facing_right_color_dark.svg",
        HARD_ALPHA,
        0.00784,
        0.01352,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman surfing/Medium/Color/woman_surfing_color_medium.svg",
        HARD_ALPHA,
        0.01131,
        0.02663,
        0,
        1,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman teacher/Medium/Color/woman_teacher_color_medium.svg",
        HARD_ALPHA,
        0.01549,
        0.03801,
        0,
        7,
    ),
    rule(
        "real/fluent-emoji-color/assets/Woman walking facing right/Medium-Dark/Color/woman_walking_facing_right_color_medium-dark.svg",
        HARD_ALPHA,
        0.00485,
        0.00818,
        0,
        6,
    ),
    // feImage を描くようになって集まりに入った（M4 の E1c）
    rule(
        "resvg/tests/filters/feImage/link-on-an-element-with-complex-transform.svg",
        SKEW_EDGE,
        0.00875,
        0.29920,
        0,
        2,
    ),
    rule("resvg/tests/filters/feImage/recursive-links-1.svg", FEIMAGE_CYCLE, 0.23040, 0.00020, 255, 8973),
    rule("resvg/tests/filters/feImage/recursive-links-2.svg", FEIMAGE_CYCLE, 0.23040, 0.00020, 255, 8973),
    rule("tests/svg/m4/e1c/element-paths.svg", FEIMAGE_PATHS, 0.00832, 0.02441, 255, 148),
    // feMorphology を描くようになって集まりに入った（M4 の E2a）
    rule("tests/svg/m4/e2a/known.svg", MORPH_KNOWN, 0.10413, 0.07816, 255, 3216),
    // feConvolveMatrix を描くようになって集まりに入った（M4 の E2b）
    rule("tests/svg/m4/e2b/known.svg", CONV_KNOWN, 0.17950, 0.17125, 255, 11186),
    rule("tests/svg/m4-probe/conv-area-289-lin.svg", CONV_AREA_LIN, 0.64000, 0.64000, 255, 6400),
    // feDisplacementMap を描くようになって集まりに入った（M4 の E2c）
    rule("tests/svg/m4/e2c/known.svg", DISP_KNOWN, 0.06934, 0.04239, 255, 1057),
    // 照明を描くようになって集まりに入った（M4 の E2d）
    rule("tests/svg/m4/e2d/known.svg", LIGHT_KNOWN, 0.03101, 0.20744, 0, 598),
    // E2 の締めで足した既知の差の枚
    rule("tests/svg/m4/e2/feimage-shrunk.svg", FEIMAGE_SHRUNK, 0.23916, 0.78328, 0, 0),
    // 5% の線だけを超え、人が絵を見て決めたもの（ADR-268 (6)）
    rule("resvg/tests/paint-servers/pattern/tiny-pattern-upscaled.svg", PATTERN_EDGE, 0.08663, 0.02983, 0, 0),
    rule("tests/svg/m3-probe/pat-scale-xy.svg", PATTERN_EDGE, 0.19294, 0.05774, 0, 0),
    rule("tests/svg/m3-probe/pat-skew.svg", PATTERN_EDGE, 0.40430, 0.92847, 0, 0),
    // 文字を描くようになって集まりに入った（M5 の P2）
    rule("resvg/tests/text/color-font/cbdt.svg", EMOJI, 0.06950, 0.00335, 255, 2644),
    rule("resvg/tests/text/color-font/colrv0.svg", EMOJI, 0.00880, 0.00660, 0, 16),
    rule("resvg/tests/text/color-font/colrv1.svg", EMOJI, 0.03918, 0.00620, 0, 1198),
    rule("resvg/tests/text/color-font/compound-emojis-and-coordinates-list.svg", EMOJI, 0.05618, 0.01190, 0, 1853),
    rule("resvg/tests/text/color-font/compound-emojis.svg", EMOJI, 0.01833, 0.00340, 0, 617),
    rule("resvg/tests/text/color-font/mixed-text.svg", EMOJI, 0.02435, 0.00802, 0, 553),
    rule("resvg/tests/text/color-font/sbix.svg", EMOJI, 0.09920, 0.01740, 255, 3968),
    rule("resvg/tests/text/color-font/svg.svg", EMOJI, 0.06950, 0.00335, 255, 2644),
    rule("tests/svg/m0/emoji.svg", EMOJI, 0.16875, 0.02930, 0, 375),
    rule("resvg/tests/text/font-family/noto-sans-malayalam-1.svg", INDIC, 0.01860, 0.01862, 0, 262),
    rule("resvg/tests/text/text/glyph-splitting.svg", INDIC, 0.00980, 0.01210, 0, 239),
    rule("resvg/tests/text/font/simple-case.svg", FONT_SIZE, 0.00602, 0.00225, 0, 81),
    rule("resvg/tests/text/font-size/em-on-the-root-element.svg", FONT_SIZE, 0.03787, 0.00683, 255, 1046),
    rule("resvg/tests/text/font-size/named-value.svg", FONT_SIZE, 0.02167, 0.01221, 255, 2588),
    rule("resvg/tests/text/font-size/named-value-without-a-parent.svg", FONT_SIZE, 0.01862, 0.01082, 0, 413),
    rule("resvg/tests/text/font-size/percent-value-without-a-parent.svg", FONT_SIZE, 0.03885, 0.00598, 255, 1048),
    rule("resvg/tests/text/font-size/ex.svg", EX_UNIT, 0.01750, 0.00570, 0, 224),
    rule("resvg/tests/text/font-size/ex-nested-and-mixed.svg", EX_UNIT, 0.01783, 0.00458, 0, 330),
    rule("resvg/tests/text/font-size/ex-on-the-root-element.svg", EX_UNIT, 0.03135, 0.00570, 255, 792),
    rule("resvg/tests/text/text/em-and-ex-coordinates.svg", EX_UNIT, 0.06317, 0.01617, 255, 1859),
    rule("resvg/tests/text/text-anchor/on-the-first-tspan.svg", SMALL_TEXT, 0.00460, 0.00550, 0, 1),
];

/// 細かい模様の縁（ユーザーが絵を見て決めた。ADR-268 (6)）。
const PATTERN_EDGE: &str = "ADR-268 (6)：pattern の中身の円の縁の反エイリアス（違う画素はすべて縁で、大きな差の画素は 0。ADR-148 (8) の pat-skew などと同じ種類の差とみる。4〜20 画素のタイルを並べるので、縁の画素が絵の多くを占める）";

/// カラーの絵文字（v1 の外）。
const EMOJI: &str = "FR-TX-13・ADR-14 (5)：カラーの絵文字（sbix・CBDT・COLR・SVG の表）は v1 の外で、色の表を読まずに警告し、書体にある輪郭（四角や空のこともある）か代わりの書体の字を描く（Chrome は書体の色の表で描くか、渡していないシステムの絵文字の書体で描く）";
/// インド系の並べ替え（v1 の外）。
const INDIC: &str = "FR-TX-13・ADR-14 (5)：インド系の文字の並べ替えと結合は v1 の外（字を並べ替えずに置いて警告する）";
/// 既定の文字の大きさ。
const FONT_SIZE: &str = "ADR-66 (2)：既定の文字の大きさは、sumie と resvg が 12、Chrome が 16（根からの `em`・`%`・言葉の大きさと、大きさを書かない文字。resvg/tests/text/font/simple-case は、Chrome も sumie も読まない `font` 属性で書いてあり、既定の大きさになる）";
/// `ex` の長さ。
const EX_UNIT: &str = "ADR-74 (1)・ADR-219 (10)：`ex` は em の半分（Chrome は書体の x の高さから測る。ex-on-the-root-element には、既定の文字の大きさの差（ADR-66 (2)）も効く）";
/// 小さい字の濃さ。
const SMALL_TEXT: &str = "ADR-228：整数で 18 px 以下の字の濃さと縁（Chrome は小さい整数の大きさだけ別の描き方をする）";

/// 転送の表の段の境（ADR-207 (11)）。
const STEP_SPLIT: &str = "ADR-207 (11)：転送の表の段の境（discrete・table の値の変わり目）で、元の ±1 の差（グラデーションと縁の反エイリアスの丸め）が境をまたぐと 0 と 255 ほどに分かれる（段の式は Chrome と同じ。元の差を段が広げる）";

/// Figma の内側の影が広げる前からの縁の差（ADR-208 (6)(j)）。
const HARD_ALPHA: &str = "ADR-208 (6)(j)：Figma の内側の影（SourceAlpha の α を 127 倍する feColorMatrix と arithmetic の feComposite）が、前からのラスタライズの差（細い隙間と縁で sumie が α 2〜46 を塗り Chrome が塗らない）を 200 ほどに広げる（差が 128 以上の画素はみな filter のない絵でも違う画素の 3 × 3 の近く）";

/// 自分を指す feImage（ADR-202 (5)・ADR-205 (5)）。
const SELF_FEIMAGE: &str = "ADR-202 (5)・ADR-205 (5)：自分を指す feImage の輪は、filter なしで描く（Chrome は filter を掛け、feImage で自分を filter なしで描く）";
/// 極端な斜めの変形（ユーザーの判断。ADR-206 (4)(b)）。
const SKEW_EXTREME: &str = "ADR-206 (4)(b)：座標があふれる極端な斜めの変形（matrix(1 0 1e307 1 0 0)）の中は描かない（resvg と同じ。Chrome は変形を無視したように描く）";
/// 要素を指す feImage で Chrome が別の道を通るものを集めた枚（ADR-209 (1)(e)(f)・(4)(d)）。
const FEIMAGE_PATHS: &str = "ADR-209 (1)(e)(f)・(4)(d)：要素を指す feImage を直に読む端数の feOffset は整数のずらしと後ろの縁（Chrome は端数のずらしを参照先の描きに畳む：縁の 2 列で最大 128〜191）。% の長さは symbol と svg を指さない use の width・height・描く木に入らない節（幅 0 の入れ子の svg・逆にできない変形の節とその中）・属性の負の % を数えない（Chrome は数えて写す：4 × 4 の矩形が 2 × 2 に。最大 255）。slice で切られる参照先の画像の、1/16 の重みの境に乗る 1 列は素の画像と同じ値（Chrome の feImage は自分の素の画像とも違う：最大 16）";
/// feImage の参照先が輪の中の filter を使う（ADR-202 (5)・ADR-209 (2)(d)）。
const FEIMAGE_CYCLE: &str = "ADR-202 (5)・ADR-209 (2)(d)：feImage を通る輪の中の要素は filter なしで描く（Chrome は輪の中の要素の filter を 2 回掛け、3 回目に外す：緑の矩形が 36 + 4 + 24 + 24 = 88 から）";
/// 斜めの局所の面の縁（ユーザーの判断。ADR-198 (4)(a)・ADR-206 (4)(c)）。
const SKEW_EDGE: &str = "ADR-198 (4)(a)・ADR-206 (4)(c)：斜め・一様でない拡大のあとの回転の下の局所の面は双線形で描く先へ写す（Chrome は局所の x の向きの縁がぎざぎざ。縁の画素で倍率 1 で最大 189、倍率 2 で 222）";
/// 局所の面の端数の feOffset（ADR-198 (3)・ADR-206 (4)(e)）。
const LOCAL_FRAC_OFFSET: &str = "ADR-198 (3)・ADR-206 (4)(e)：局所の面の端数の feOffset も局所の面の画素で ⌊dx + 0.5⌋ の整数でずらす（Chrome は段のついた反エイリアスのない縁で、すべての縁に出る。整数のずらしなら画素まで同じ）";
/// 幾何の決まった箱の外から feOffset で戻す中身（ユーザーの判断。ADR-206 (4)(h)）。
const BEYOND_BOX: &str = "ADR-206 (4)(h)：幾何の決まった箱（±2²² 画素）の外の中身は filter の前に箱で切るので、feOffset で戻しても描かない（Chrome は描く）";
/// 縮めた画像の feImage をじかに読む形（ユーザーの判断。ADR-248 (3)(b)）。
const FEIMAGE_SHRUNK: &str = "ADR-248 (3)(b)：縮めた data: の画像の feImage を feBlend・feComposite がじかに読む形（照明なし）で、Chrome は画素を間引き、sumie は平均して縮める（sumie のほうが滑らか。3/5 〜 1/4 倍の細かい模様で最大 94）。そのままの列と feColorMatrix の列は ±1";
/// feMorphology の既知の差を集めた枚（ADR-212 (4)）。
const MORPH_KNOWN: &str = "ADR-212 (4)：頭打ち前の半径の 2 倍が入りの箱の幅以上の erode を Chrome は透明にする（sumie は 256 画素で頭打ちの核の結果を描く）。この箱は図形の箱で、子・子孫の要素の filter が広げた分を含まないので、256 以下の半径でも、子孫の filter が図形の箱の外へ広げた中身に出る（Chrome は透明、sumie は広がった中身を削った絵。最大 255）。どちらもユーザーの判断で写さない（仕様に反する見切りで、半径 2.9 なら同じ絵）。積が実数でちょうど x.5 になる半径で、Chrome の f32 の幾何（transform の数の f32 の読み・点から求める外接矩形）の誤差が丸めの向きを決める形（入れ子の拡大 3 × 1.8 と外接矩形は Chrome が切り捨て、sumie は実数の値のとおり切り上げる。f32 で表せない拡大 1.1 と回転の組は Chrome が切り上げ、sumie は切り捨てる。ユーザーの判断で写さない：(4)(g)。回した群の下の倍率そのものは Chrome の式で合わせる：(1)(a)）。sRGB の filter で色の段を通らない結果の、回した局所の面の縁と、斜めの群の下の局所の面の縁（最大 16。feMorphology に固有でない）";
/// feConvolveMatrix の既知の差を並べた枚（ADR-213 (4)(a)(b)）。
const CONV_KNOWN: &str = "ADR-213 (4)(a)(b)：あふれうる大きさの値（核の絶対値の和・量子化した核の絶対値の和 × |gain|・|bias| が 2¹¹⁸ を超える、divisor が非正規数）の feConvolveMatrix は核を作らず透明に描く（NaN・∞ を値に入れない。Chrome は f32 の成り行きの絵：入りと同じ絵・白）。`*-srgb` の升は、sRGB の filter で色の段を通らない結果の、回した・斜めの局所の面の縁の α（ADR-198 (4)(a)。feConvolveMatrix に固有でない）";
/// 面積が 256 を超える核（ADR-198 (4)(e)・ADR-213 (4)(d)）。
const CONV_AREA_LIN: &str = "ADR-198 (4)(e)・ADR-213 (4)(d)：面積（order の積）が 256 を超える feConvolveMatrix は透明に描く（sRGB の Chrome と同じ）。linearRGB の filter の Chrome は入力を変換しないまま戻す（崩れた絵。真似ない）";

/// feDisplacementMap の既知の差を並べた枚（ADR-214 (6)）。
const DISP_KNOWN: &str = "ADR-214 (6)：地図が届くかの決めが Chrome と逆になり、−scale/2 と +scale/2 の逆の側へ動く形：端の画素を延ばす核に通した、中身を置く層の外へはみ出す決まった色（(d)。Chrome は全体をその色とみなす）・要る範囲の違う 2 つの所が同じ重ねを読む形（(f)。Chrome は読み手ごとに決める）・値の 0 の色の行列を erode に通した地図の境の隙間（(d)）・領域の外へ出た中身を核に通した地図（(o)）";

// 照明の既知の差（M4 の E2d）
/// 照明の既知の差を集めた 1 枚（ADR-215 (8)）。
const LIGHT_KNOWN: &str = "ADR-215 (8)：照明の既知の差を集めた 1 枚。`b-filtered`・`l-*` は中身の箱を決められない形（filter を掛けた子・filter の並び）、`clip-*`・`input-visible*` は照明の入りの箱の辺か、照明のあとの feOffset・erode で動いた辺が、切り抜きか枚の縁とちょうど重なる形、`post-*`・`two-readers`・`t-shadow-in` は照明の結果を 2 つの読み手が違う範囲で読む形、`image-*` は描く範囲からはみ出したか、拡大してからずらした feImage、`down-*` は縮めた feImage を縮小の平均を使う読み手と使わない読み手の両方が読む形（縁の 1 画素か、画像の細かい模様の中）、`box-*` は中身の箱の f32 の丸めの残り（inherit）と、Chrome と数え方の違う中身（大きさのない入れ子の svg と逆にできない変形の中・sumie が読まないプロパティ・空の pattern・切り抜きで消える図形。(8)(o)(q)(r)(s)）。どれも縁の 1 画素の線。`b-stroke-round` は見える矩形の丸い角の倍（ADR-209 (2)(b)）、`exp-128-*` は Chrome の冪の近似";

/// 端数の feOffset（ADR-198 (3)）。
const FRAC_OFFSET: &str = "ADR-198 (3)：端数の feOffset は局所の面の画素で ⌊dx + 0.5⌋ の整数でずらす（Chrome は動く向きの後ろの縁の 1 列を端数の位置で覆う。その 1 列で最大 63〜128）";

/// rect・circle・ellipse の marker（ADR-87 (3)）。
const SHAPE_MARKER: &str = "ADR-87 (3)・ADR-156 (7)：marker は SVG 2・resvg と同じく図形のすべてに付ける（Chrome は path・line・polyline・polygon だけ）";
/// use を通した marker の輪（入れ子の marker の単位）。
const USE_MARKER_CYCLE: &str = "ADR-161：use を通した marker の輪は、参照の段が要素の図で文書の順に切る（Chrome は use の中身の写しごとに切るので、入れ子の段の数が違う）";
/// 回した marker の斜めの縁（ADR-156 (7)）。
const ARROW_EDGE: &str =
    "ADR-156 (7)：回した marker の斜めの縁の反エイリアス（単位 A の照らしで原因は未確かめ。縁の数画素）";

/// clip・mask の参照の輪（ADR-123 (7)）。
const CLIP_CYCLE: &str = "ADR-123 (7)：clip・mask の参照の輪は、輪に入る参照をすべて使わない（M2 の輪の扱い。Chrome と resvg は参照する要素から入って戻る参照だけを切る）";
/// clip の子の和の近似（ADR-123 (4)）。
const CLIP_SUM_EDGE: &str = "ADR-114 (6)・ADR-123 (4)：clip の子の和は被覆の和を 255 で頭打ちにして近似する（同じ縁が重なると Chrome の形の和より濃い）";
/// 前からの塗りの差で、clip を描くようになって見えたもの（ADR-123 (7)）。
const SLIVER: &str = "ADR-123 (7)：前からの塗りの差（Chrome は副走査線より細いくさびや細い形を描かない。clip を外しても同じ差で、C2 で clip を描くようになって見えた）";

/// CSS の箱のプロパティ（ADR-113 (2)）。
const BOX: &str = "ADR-113 (2)：根の border・padding・margin・角の丸み・position・box-shadow と要素の outline は描かずに警告する（Chrome は描くか中身をずらす）";

/// 曲線の上の破線の境（ユーザーの判断。ADR-103）。
const DASH: &str = "ADR-103：曲線の上の破線の境の位置（Skia は粗い平坦化で長さを測るので、境が 0.5 画素ほど先にずれる。sumie は描く平坦化で測る。太い線の端の数画素）";
/// フォントの寸法に依る単位（ユーザーの判断。ADR-103）。
const FONT_UNITS: &str =
    "ADR-103：ex・ch・lh・rlh はフォントなしの既定（0.5em・1.2）で解く（Chrome は書体の寸法。M5 でフォントから解く）";

/// 寄せた制御点（ADR-101 (6)）。
const CLAMP: &str =
    "ADR-101 (6)：制御点が端点にごく近い曲線の継ぎ目（Skia は寄せた制御点を除いて向きを決める。方式の差）";
/// 大きさの規則（FR-OUT-01）。
const SIZE: &str = "FR-OUT-01・ADR-58 (1)・ADR-64 (8)：大きさは usvg の規則（幅か高さが欠ける・% なら中身の外接矩形。Chrome は書いた幅と既定の大きさ）";
/// 1 に満たない大きさ（ADR-78 (5)）。
const FRACTION: &str = "FR-OUT-01・ADR-78 (5)：画素の大きさは四捨五入で最小 1（Chrome は 0.3 の幅を引き伸ばす）";
/// 環境で決まる既定の値（ADR-66）。
const DEFAULTS: &str =
    "ADR-66：環境で決まる値は決めた既定（文字の大きさ 12・言語 en。usvg と同じ。Chrome は 16 と機械の言語）";
/// :has()（ADR-66 (1)・ADR-73 (4)）。
const HAS: &str = "ADR-66 (1)・ADR-73 (4)：`:has()` は正しいセレクタとして読むが当てない（警告。Chrome は当てる）";

/// 曲線の太い線の縁（ADR-97 (3)）。
const THICK: &str = "ADR-97 (3)・ADR-101 (5)：曲線の太い線の縁の反エイリアス（外れた画素はすべて縁の半端な画素。4 倍で描いて縮めた絵に sumie がいちばん近い）";
/// 細い線と線の縁（ADR-97 (2)(3)）。
const THIN: &str = "ADR-97 (2)(3)・ADR-101 (5)：細い線と曲線の線の縁の反エイリアス（外れた画素はすべて色の境。線を消すと Chrome との差は 2% 前後以下）";

/// 照合の集まりの 1 件。
#[derive(Debug, Clone)]
struct Item {
    /// 報告の道（照合の集まりは集まりの根から、試しの SVG はワークスペースから）
    path: String,
    /// 読むファイル
    file: PathBuf,
    features: String,
    /// 倍率を決める長い辺の下限（試しの SVG は 0：倍率 1）
    min_side: u32,
}

/// 断ったもの。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Refusal {
    #[default]
    None,
    /// resvg と sumie の両方（集まりの外）
    Both,
    /// resvg だけ（sumie は描く。Chrome と比べる）
    ResvgOnly,
    /// sumie だけ（外れに数える）
    SumieOnly,
}

/// 1 件の結果。
#[derive(Debug, Clone, Default)]
struct Outcome {
    id: usize,
    path: String,
    /// 外した理由（集まりに入らない）
    excluded: String,
    refusal: Refusal,
    /// 描けなかった理由
    error: String,
    /// 撮影済みの Chrome の絵を使った
    shot_used: bool,
    /// 使える Chrome の絵がない理由（sumie と resvg の差は測る）
    no_shot: String,
    /// sumie と resvg の大きさが違う（外れに数える）
    size_mismatch: String,
    /// CSS の大きさが整数でないか（Chrome が引き伸ばす。`compare` と同じ）
    fractional: bool,
    sr: Option<Metrics>,
    sc: Option<Metrics>,
    rc: Option<Metrics>,
    /// sumie が画像を読んで描いた（Chrome とだけ比べ、基準は 16/255・1%。resvg と Chrome が通る数と sumie と resvg の数から
    /// 外す：Kura の設定の resvg は画像を描かない。ADR-113 (6)・ADR-172）
    images: bool,
    /// 画像を含む（字面の印：`corpus::features`）。sumie が画像を落としても、resvg も描かないので、2 つの比べでは気づけない
    image_mark: bool,
    /// filter を含む（字面の印：`corpus::features`。基準は 16/255・1%、平らな所の差を候補にしない。ADR-35 (1)・
    /// ADR-205 (1)）
    filter: bool,
    /// グラデーションを含む（字面の印：`corpus::features`。filter を含まなければ基準は 16/255・1%、平らな所の差は候補のまま。
    /// ADR-35 (1)・ADR-199 (3)・ADR-206 (5)）
    gradient: bool,
    /// sumie と Chrome の大きな差の画素の数（大きさが違えば None）
    big: Option<u64>,
    /// sumie と resvg の大きな差の画素の数
    big_r: Option<u64>,
    scale: u32,
    /// 描いた入力の BLAKE3（この出力を次の回の `--cache` に使えるように）
    input: String,
    /// 書体を渡す関門（`--fonts`）で、文字に使った書体：resvg（PostScript の名前。名前の順）と Chrome
    resvg_fonts: Vec<String>,
    chrome_fonts: Option<Used>,
}

/// 細かい基準（図形と単色。ADR-56 (1)・ADR-61）。
fn passes(m: &Metrics) -> bool {
    ratio8(m) <= 0.02 && m.flat_max <= 2
}

fn ratio8(m: &Metrics) -> f64 {
    if m.n_all == 0 { 0.0 } else { m.over8 as f64 / m.n_all as f64 }
}

/// フィルタと画像を含むものの基準（差が 16/255 を超える画素が全画素の 1% 以下。ADR-35 (1)・ADR-56 (1)）。
fn passes16(m: &Metrics) -> bool {
    m.n_all == 0 || m.over16 as f64 / m.n_all as f64 <= 0.01
}

/// 当てる細かい基準（ADR-199 (1)(3)・ADR-205 (1)）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Basis {
    /// 図形と単色（8/255・2%・平らな所 2/255）
    Shape,
    /// グラデーションを含み filter を含まない（16/255・1%。Chrome との平らな所の差は候補のまま。ADR-206 (5)）
    Gradient,
    /// filter を含む（16/255・1%。平らな所の差を候補にしない）
    Filter,
    /// 画像を含む（Chrome とだけ 16/255・1%）
    Image,
}

impl Basis {
    fn name(self) -> &'static str {
        match self {
            Basis::Shape => "shape",
            Basis::Gradient => "gradient",
            Basis::Filter => "filter",
            Basis::Image => "image",
        }
    }

    fn parse(s: &str) -> Option<Basis> {
        [Basis::Shape, Basis::Gradient, Basis::Filter, Basis::Image].into_iter().find(|b| b.name() == s)
    }

    fn passes(self, m: &Metrics) -> bool {
        match self {
            Basis::Shape => passes(m),
            Basis::Gradient | Basis::Filter | Basis::Image => passes16(m),
        }
    }
}

impl Known {
    /// 認めたときの値の内か（resvg・Chrome の、測った側のすべての上限）。1 つでも超えれば、別の崩れなので認めない。
    fn allows(&self, o: &Outcome) -> bool {
        o.sr.as_ref().is_none_or(|m| ratio8(m) <= self.sr_max)
            && o.sc.as_ref().is_none_or(|m| ratio8(m) <= self.sc_max && m.flat_max <= self.flat_max)
            && o.big.unwrap_or(0) <= self.big_max
    }
}

impl Outcome {
    fn basis(&self) -> Basis {
        if self.images {
            Basis::Image
        } else if self.filter {
            Basis::Filter
        } else if self.gradient {
            Basis::Gradient
        } else {
            Basis::Shape
        }
    }

    fn sr_pass(&self) -> bool {
        !self.images && self.sr.as_ref().is_some_and(|m| self.basis().passes(m))
    }

    fn sc_pass(&self) -> bool {
        self.sc.as_ref().is_some_and(|m| self.basis().passes(m))
    }

    fn rc_pass(&self) -> bool {
        !self.images && self.rc.as_ref().is_some_and(|m| self.basis().passes(m))
    }

    /// 細かい基準で外れた理由（外れていなければ空）。
    fn candidate(&self) -> Vec<&'static str> {
        let mut why = Vec::new();
        // sumie だけが断る・大きさが resvg と違う（Chrome と比べられないので、理由を求める。単位 4 の 4 回目のレビュー）
        if self.refusal == Refusal::SumieOnly {
            why.push("sumie だけが断る");
        }
        if !self.size_mismatch.is_empty() {
            why.push("大きさが resvg と違う");
        }
        match self.basis() {
            // 画像を含むもの：Chrome とだけ画像の基準で比べる（平らな所の ±1 は双線形の丸めの差）
            Basis::Image => {
                if self.sc.is_some() && !self.sc_pass() {
                    why.push("Chrome と画像の基準（16/255・1%）で外れる");
                }
            }
            basis => {
                if self.rc_pass() && !self.sr_pass() && !self.sc_pass() {
                    why.push("resvg と Chrome は近いのに両方から外れる");
                }
                // filter を含むものは平らな所の差を候補にしない（ADR-198 の ±1〜3 と局所の面の写しの差。ADR-205 (1)）。
                // グラデーションだけのものは候補のまま（ADR-206 (5)）
                if basis != Basis::Filter && self.sc.as_ref().is_some_and(|m| m.flat_max > 2) {
                    why.push("Chrome と平らな所で違う");
                }
            }
        }
        if self.big.is_some_and(|b| b > 0) {
            why.push("Chrome と大きな差の画素がある");
        }
        why
    }

    /// 細かい基準での既知の差の理由（すべての上限の内のときだけ）。
    fn known(&self) -> Option<&'static str> {
        self.sc.as_ref()?;
        self.known_entry().filter(|k| k.allows(self)).map(|k| k.reason)
    }

    fn known_entry(&self) -> Option<&'static Known> {
        KNOWN.iter().find(|k| k.path == self.path)
    }
}

/// 2 枚の絵の大きな差の画素の数：差（4 つの値の差の最大）が 128 以上で、相手の近傍 3 × 3 にも差 64 以内の画素が
/// ないもの（どちらの向きでも。1 画素の縁のずれは数えず、細い要素の抜けや余分を数える。ADR-103）。大きさが違えば None。
fn big_diffs(s: &Rgba, c: &Rgba) -> Option<u64> {
    if s.w != c.w || s.h != c.h {
        return None;
    }
    let (w, h) = (s.w as i64, s.h as i64);
    let at = |img: &Rgba, x: i64, y: i64| -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [img.px[i], img.px[i + 1], img.px[i + 2], img.px[i + 3]]
    };
    let diff = |a: [u8; 4], b: [u8; 4]| (0..4).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0);
    let near = |p: [u8; 4], img: &Rgba, x: i64, y: i64| {
        (-1..=1).any(|dy| {
            (-1..=1).any(|dx| {
                let (xx, yy) = (x + dx, y + dy);
                (0..w).contains(&xx) && (0..h).contains(&yy) && diff(p, at(img, xx, yy)) <= 64
            })
        })
    };
    let mut n = 0u64;
    for y in 0..h {
        for x in 0..w {
            let (sp, cp) = (at(s, x, y), at(c, x, y));
            if diff(sp, cp) < 128 {
                continue;
            }
            if !near(sp, c, x, y) || !near(cp, s, x, y) {
                n += 1;
            }
        }
    }
    Some(n)
}

/// 照合の集まりの index.jsonl を読む。
fn load_index(root: &Path, all: bool, min_side: u32, out: &mut Vec<Item>) -> Result<(), String> {
    let index = root.join("index.jsonl");
    let text = std::fs::read_to_string(&index).map_err(|e| format!("{}：{e}", index.display()))?;
    for l in text.lines() {
        let line = Line::parse(l)?;
        let path = line.get_str("path").unwrap_or("").to_string();
        if !all && line.get_str("scope") != Some("in") {
            continue;
        }
        out.push(Item {
            file: root.join(&path),
            path,
            features: line.get_str("features").unwrap_or("").to_string(),
            min_side,
        });
    }
    Ok(())
}

/// 試しの SVG（[`PROBE_DIRS`] の下の .svg。名前の順）。
fn load_probes(ws: &Path, out: &mut Vec<Item>) -> Result<(), String> {
    let mut found = Vec::new();
    for d in PROBE_DIRS {
        let mut stack = vec![ws.join(d)];
        while let Some(dir) = stack.pop() {
            let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}：{e}", dir.display()))?;
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "svg") {
                    found.push(p);
                }
            }
        }
    }
    found.sort();
    for p in found {
        let path = p.strip_prefix(ws).unwrap_or(&p).display().to_string();
        out.push(Item { path, file: p, features: String::new(), min_side: 0 });
    }
    Ok(())
}

/// 集まりを決める（一部か別の集まりかも返す）。
fn load_items(ws: &Path, args: &[String], min_side: u32) -> Result<(Vec<Item>, bool), String> {
    let all = args.iter().any(|a| a == "--all");
    let mut out = Vec::new();
    let root = arg(args, "--root");
    match root {
        Some(r) => load_index(Path::new(r), all, min_side, &mut out)?,
        None => {
            load_index(&ws.join("corpus"), all, min_side, &mut out)?;
            load_probes(ws, &mut out)?;
        }
    }
    let filter = arg(args, "--filter");
    if let Some(f) = filter {
        out.retain(|i| i.path.contains(f));
    }
    let limit = arg(args, "--limit").is_some();
    if limit {
        out.truncate(crate::corpus::num_arg::<usize>(args, "--limit", 0)?);
    }
    // 既定でない倍率の下限も一部とみなす（既知の差の上限は既定の倍率で測った値。単位 4 の 4 回目のレビュー）
    let other_scale = min_side != DEFAULT_MIN_SIDE;
    Ok((out, root.is_some() || filter.is_some() || limit || all || other_scale))
}

/// 前の回の合否（resvg と・Chrome と。合否のないものは None）。
type Verdict = (Option<bool>, Option<bool>);

/// `compare` か `compare-sumie` の出力の絵の 1 つ（フォルダ・id・倍率・入力のダイジェスト・Chrome の版・線に照らす数・細かい
/// 基準の前の合否と、その基準。基準を書いていない古い写しの合否は、画像を含むものも図形と単色の基準で書いた：ADR-199 (5)）。
#[derive(Debug, Clone, Default)]
struct Cached {
    dir: PathBuf,
    id: u64,
    scale: u64,
    input: String,
    chrome: Option<String>,
    /// Chrome の絵との数（絵と比べていないか、大きな差の画素の数を書く前の写しは None）
    counts: Option<Counts>,
    /// resvg の絵との数
    counts_r: Option<Counts>,
    sr_pass: Option<bool>,
    sc_pass: Option<bool>,
    /// 写しの合否の基準（鍵のない古い写しは図形と単色。鍵があって知らない名前なら None で、いつも測り直す）
    basis: Option<Basis>,
    /// Chrome が使った書体（書体を渡す関門の写しだけ）
    chrome_fonts: Option<Used>,
    /// 「前の回」（`--cache` の初めのフォルダ。渡さなければ置き場）の行か
    prev: bool,
    /// 撮影済みの絵の置き場（[`SHOTS`]）の行か
    base: bool,
}

impl Cached {
    fn has_verdict(&self) -> bool {
        self.sc_pass.is_some() || self.sr_pass.is_some()
    }

    /// 前の回の合否（resvg と・Chrome と）を `basis` の基準で。写しの基準が違えば（基準を書いていない古い写しは図形と単色
    /// の基準）、写しの絵（sumie・resvg・Chrome）から測り直す。合否のある相手の絵が 1 つでも読めないか大きさが違えば None
    /// （測り直せない。黙って合否を落とさない。D2c の 2 回目のレビュー）。
    fn verdict(&self, basis: Basis) -> Option<Verdict> {
        if self.basis == Some(basis) {
            return Some((self.sr_pass, self.sc_pass));
        }
        let read = |s: &str| image::read_png(&self.dir.join("img").join(format!("{}-{s}.png", self.id))).ok();
        let s = read("s")?;
        let judge = |other: &str| read(other).and_then(|x| measure(&s, &x)).map(|(m, _)| basis.passes(&m));
        let sr = match self.sr_pass {
            Some(_) if basis != Basis::Image => Some(judge("a")?),
            _ => None,
        };
        let sc = match self.sc_pass {
            Some(_) => Some(judge("b")?),
            None => None,
        };
        Some((sr, sc))
    }
}

/// 写しの `basis` の鍵：鍵のない古い写しの合否は図形と単色の基準で書いた（ADR-199 (5)）。鍵があって知らない名前なら None
/// （ほかの基準の合否と取り違えず、いつも写しの絵から測り直す。D2c の 3 回目のレビュー）。
fn cached_basis(name: Option<&str>) -> Option<Basis> {
    match name {
        None => Some(Basis::Shape),
        Some(n) => Basis::parse(n),
    }
}

/// resvg が読む段で断った文書を sumie も断ったときの数え方：倍率 1 で描けて倍率 k（> 1）で断れば sumie だけの断り、倍率 1 で
/// 断れば両方が断る（ADR-205 (2)・ADR-206 (5)）。
fn refusal_after_resvg(scale: u32) -> Refusal {
    if scale > 1 { Refusal::SumieOnly } else { Refusal::Both }
}

/// 写しの行の、大きな差の画素の数（鍵 `big`）と 16/255 を超える画素の数（鍵 `over16`）。
fn counts(line: &Line, big: &str, over16: &str) -> Option<Counts> {
    let get = |k: &str| line.get_int(k).and_then(|n| u64::try_from(n).ok());
    Some(Counts { big: get(big)?, over16: get(over16)?, n_all: get("n_all")? })
}

/// 撮影済みの絵の置き場のすべて（始めに前の出力を消す `compare`・`compare-sumie`・`css-sweep` の出力とは重ねない）。
pub(crate) fn shots(ws: &Path) -> Vec<PathBuf> {
    SHOTS.iter().map(|(_, dir, _)| ws.join(dir)).collect()
}

/// この書体で撮った絵の置き場（[`SHOTS`]）。1 つでもこの機械になければ、どれも使わない（合否は「不確か」）。
fn shots_for(ws: &Path, fonts: Option<&GateFonts>) -> Vec<PathBuf> {
    let mark = fonts.map(|f| f.mark.as_str());
    let dirs: Vec<PathBuf> = SHOTS.iter().filter(|(m, ..)| *m == mark).map(|(_, dir, _)| ws.join(dir)).collect();
    if dirs.iter().all(|d| d.join("report.jsonl").exists()) { dirs } else { Vec::new() }
}

/// 読んだ置き場の絵の枚数を照らす（行が減ると、その文書は初めからなかったように見える）。
fn check_shots(ws: &Path, cache: &BTreeMap<String, Vec<Cached>>) -> Result<(), String> {
    for (_, dir, n) in SHOTS {
        let dir = ws.join(dir);
        let of = || cache.values().flatten().filter(|c| c.base && c.dir == dir);
        let have = of().filter(|c| c.chrome.is_some()).count();
        if of().next().is_some() && have != n {
            return Err(format!("撮影済みの絵の置き場（{}）の絵が {have} 枚（{n} 枚のはず）", dir.display()));
        }
    }
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// 写しの在りか（道 → 写しの並び。置き場 `bases`、`dirs` の順）。前の回は `dirs` の初めのもので、なければ置き場。`moved` の道は
/// 新しい道にする。書体の印が違う行は読まない。同じフォルダは 1 度だけ読む。フォルダか `report.jsonl` がない・読めない行がある・使える
/// 行がない・同じ道が 2 行あるものは誤り。
fn load_cache(
    dirs: &[PathBuf],
    bases: &[PathBuf],
    fonts: Option<&GateFonts>,
    moved: &[(&str, &str)],
) -> Result<BTreeMap<String, Vec<Cached>>, String> {
    let is_prev = |d: &PathBuf| dirs.first().is_none_or(|first| same_dir(first, d));
    let mut all: Vec<(&PathBuf, bool, bool)> = bases.iter().map(|d| (d, is_prev(d), true)).collect();
    for (at, d) in dirs.iter().enumerate() {
        if !all.iter().any(|(b, ..)| same_dir(b, d)) {
            all.push((d, at == 0, false));
        }
    }
    let mut out: BTreeMap<String, Vec<Cached>> = BTreeMap::new();
    for (d, prev, base) in all {
        let report = d.join("report.jsonl");
        let text = std::fs::read_to_string(&report).map_err(|e| format!("写し：{}：{e}", report.display()))?;
        let mut used = 0;
        for (n, l) in text.lines().enumerate() {
            // 飛ばすと、比べていた文書が黙って消える
            let line = Line::parse(l).map_err(|e| format!("写し：{} の {} 行目：{e}", report.display(), n + 1))?;
            let same_fonts = match (line.get_str("fonts"), fonts) {
                (None, None) => true,
                (Some(mark), Some(f)) => f.same_mark(mark),
                _ => false,
            };
            let (Some(p), Some(id), Some(k), Some(input)) =
                (line.get_str("path"), line.get_int("id"), line.get_int("scale"), line.get_str("input"))
            else {
                continue;
            };
            if input.is_empty() || !same_fonts {
                continue;
            }
            used += 1;
            let p = moved.iter().find(|(old, _)| *old == p).map_or(p, |(_, new)| *new);
            let copies = out.entry(p.to_string()).or_default();
            if copies.iter().any(|c| c.dir == *d) {
                return Err(format!("写し：{} に {p} が 2 行ある（`MOVED` の行き先にも絵がある？）", report.display()));
            }
            copies.push(Cached {
                dir: d.clone(),
                id: id as u64,
                scale: k as u64,
                input: input.to_string(),
                chrome: line.get_str("chrome").map(str::to_string),
                counts: counts(&line, "big", "sc_over16"),
                counts_r: counts(&line, "big_r", "sr_over16"),
                sr_pass: line.get_bool("sr_pass"),
                sc_pass: line.get_bool("sc_pass"),
                basis: cached_basis(line.get_str("basis")),
                chrome_fonts: line.get_str("chrome_fonts").map(|given| Used {
                    given: font_names(given),
                    other: line.get_str("chrome_other_fonts").map(font_names).unwrap_or_default(),
                }),
                prev,
                base,
            });
        }
        if used == 0 {
            return Err(format!("写し：{} に使える行がない（書体の印が違うか、空）", report.display()));
        }
    }
    Ok(out)
}

/// 報告の書体の並び（`,` でつないだ名前）を読む。
fn font_names(s: &str) -> Vec<String> {
    s.split(',').filter(|n| !n.is_empty()).map(str::to_string).collect()
}

/// sumie で描いた結果。
pub(crate) enum Drawn {
    /// 描いた絵と、画像を 1 つでも読んだか（画像を含む文書は Chrome とだけ比べる。ADR-113 (6)・ADR-172）
    Image(Rgba, bool),
    /// まだ描かない・描かない機能（外す）
    Excluded(String),
    /// ほかの断り（外れ。例外の断りは外す）
    Refused(String),
}

/// sumie の木の大きさ（ユーザー単位。小数のまま）。読めないか木を作れなければ None。
fn sumie_size(svg: &[u8], with: &SumieInput<'_>) -> Option<(f64, f64)> {
    let doc = sumie::parse(svg, &with.parse, &sumie::Never).ok()?;
    let size = doc.build(&with.resources, &sumie::Never).ok()?.size();
    Some((size.width, size.height))
}

/// resvg が読む段で断った文書の倍率（ADR-205 (2)）：sumie の倍率 1 の画素の大きさ `px` から、ほかと同じ式で決める。大きさが整数で
/// ない（Chrome が引き伸ばす）かも返す。
fn refused_scale(size: (f64, f64), px: (u32, u32), min_side: u32) -> (u32, bool) {
    (crate::compare::scale_for(px.0, px.1, min_side), size.0.fract() != 0.0 || size.1.fract() != 0.0)
}

/// sumie で描く（倍率 `k`。書体は渡さない）。
pub(crate) fn render_sumie(svg: &[u8], k: u32) -> Drawn {
    render_sumie_with(svg, k, &SumieInput::no_fonts())
}

/// sumie で描く（倍率 `k`。読みの設定と書体は `with`）。
pub(crate) fn render_sumie_with(svg: &[u8], k: u32, with: &SumieInput<'_>) -> Drawn {
    let refused = |e: String| {
        if EXPECTED_REFUSALS.iter().any(|x| e.contains(x)) {
            Drawn::Excluded(format!("例外の断り（ADR-78 (4)）：{e}"))
        } else {
            Drawn::Refused(e)
        }
    };
    let doc = match sumie::parse(svg, &with.parse, &sumie::Never) {
        Ok(d) => d,
        Err(sumie::Error::Unsupported(u)) => return refused(format!("sumie：未対応：{:?}", u.feature)),
        Err(e) => return Drawn::Refused(format!("sumie：{e:?}")),
    };
    let tree = match doc.build(&with.resources, &sumie::Never) {
        Ok(t) => t,
        Err(sumie::Error::Unsupported(u)) => {
            return match u.feature {
                sumie::Feature::NotYet(l) => Drawn::Excluded(format!("NotYet：{l:?}")),
                // 文字・画像・入れ子の SVG（後の機能）は描かないものとして外す
                f @ (sumie::Feature::TextWithoutFonts
                | sumie::Feature::Image
                | sumie::Feature::NestedSvg
                | sumie::Feature::ImageFormat) => Drawn::Excluded(format!("描かない機能：{f:?}")),
                f => refused(format!("sumie：未対応：{f:?}")),
            };
        }
        Err(e) => return Drawn::Refused(format!("sumie：{e:?}")),
    };
    // 外を指す画像（sumie は読まずに読まなかった参照に載せ、Kura の設定の resvg も読まず、Chrome はネットから読みうる）は、
    // デコーダを渡す前と同じに外す（ADR-172 (7)）
    // （描く木に入りうる画像があるときだけ。clipPath の中の画像は描かない）
    let external_image = doc.needs().raster_images
        && tree.report().unread_refs().any(|u| {
            svg.get(usize::try_from(u.position).unwrap_or(usize::MAX)..).is_some_and(|s| s.starts_with(b"<image"))
        });
    if external_image {
        return Drawn::Excluded("描かない機能：外を指す画像".to_string());
    }
    // 壊れた画像（sumie は描かずに警告し、Chrome は壊れた画像のアイコン（ブラウザの UI の絵）を描く）は外す（ADR-180）
    if tree.report().warnings().any(|w| w.kind == sumie::WarningKind::BrokenImage) {
        return Drawn::Excluded("描かない機能：壊れた画像".to_string());
    }
    let images = tree.report().image_decoder().is_some();
    let opts = sumie::RenderOptions { scale: f64::from(k), ..sumie::RenderOptions::DEFAULT };
    let plan = match tree.plan(&opts, &sumie::Never) {
        Ok(p) => p,
        Err(e) => return Drawn::Refused(format!("sumie：{e:?}")),
    };
    let size = plan.pixel_size();
    let mut px = vec![0u8; size.width as usize * size.height as usize * 4];
    let drawn = sumie::PixmapMut::new(&mut px, size.width, size.height, size.width as usize * 4)
        .and_then(|mut out| plan.render(&mut out, &sumie::Never));
    match drawn {
        Ok(()) => Drawn::Image(Rgba { w: size.width, h: size.height, px }, images),
        Err(e) => Drawn::Refused(format!("sumie：{e:?}")),
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    crate::corpus::check_args(
        args,
        &["--root", "--out", "--jobs", "--min-side", "--filter", "--limit", "--cache", "--fonts"],
        &["--all"],
        0,
    )?;
    let ws = workspace_root();
    let out_dir = arg(args, "--out").map(PathBuf::from).unwrap_or_else(|| ws.join("local/compare/sumie"));
    let jobs = crate::corpus::num_arg::<usize>(args, "--jobs", 8)?.max(1);
    let min_side = crate::corpus::num_arg::<u32>(args, "--min-side", DEFAULT_MIN_SIDE)?;
    let cache_dirs: Vec<PathBuf> =
        arg(args, "--cache").map(|c| c.split(',').map(PathBuf::from).collect()).unwrap_or_default();
    let fonts = GateFonts::parse(arg(args, "--fonts").unwrap_or("none"))?;
    let fonts = fonts.as_ref();
    let cache = load_cache(&cache_dirs, &shots_for(&ws, fonts), fonts, MOVED)?;
    check_shots(&ws, &cache)?;
    let (items, partial) = load_items(&ws, args, min_side)?;
    let version = shot_version();
    let keep = [cache_dirs, shots(&ws)].concat();
    let out_dir = crate::compare::out_folder(&out_dir, "img", "-b.png", &keep)?;
    for f in ["report.jsonl", "summary.txt", "index.html"] {
        let _ = std::fs::remove_file(out_dir.join(f));
    }
    let _ = std::fs::remove_dir_all(out_dir.join("img"));
    std::fs::create_dir_all(out_dir.join("img")).map_err(|e| e.to_string())?;
    let no_fonts = Resvg::new(&Fonts::None);
    let resvg = fonts.map_or(&no_fonts, |f| &f.resvg);
    eprintln!("{} 件（写し {} 件）を {jobs} 並びで比べる（{version}。Chrome は起こさない）", items.len(), cache.len());
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Outcome>> = Mutex::new(Vec::new());
    std::thread::scope(|s| -> Result<(), String> {
        for _ in 0..jobs {
            let (items, next, results, resvg, version, out_dir, cache) =
                (&items, &next, &results, resvg, &version, &out_dir, &cache);
            let spawned = std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, move || {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(k) else { break };
                    let o = one(k, item, out_dir, resvg, version, cache, fonts);
                    if k % 100 == 0 {
                        eprintln!("{k}/{}", items.len());
                    }
                    results.lock().unwrap_or_else(|e| e.into_inner()).push(o);
                }
            });
            spawned.map_err(|e| format!("働き手を作れない：{e}"))?;
        }
        Ok(())
    })?;
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|o| o.id);
    write_outputs(&out_dir, &results, &version, &cache, partial, fonts)?;
    println!("{} に report.jsonl・summary.txt・index.html を書いた", out_dir.display());
    if let Ok(text) = std::fs::read_to_string(out_dir.join("summary.txt"))
        && let Some(i) = text.find("## 絵の合否")
    {
        println!("{}", text[i..].lines().take_while(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"));
    }
    Ok(())
}

/// 使える Chrome の絵。
struct ChromeShot<'a> {
    img: Rgba,
    fonts: Option<&'a Used>,
}

/// 文書の写し `copies` から、同じ入力・倍率・版・大きさの Chrome の絵を選ぶ。なければその理由。
fn find_shot<'a>(
    copies: &'a [Cached],
    input: &str,
    scale: u32,
    version: &str,
    (w, h): (u32, u32),
) -> Result<ChromeShot<'a>, String> {
    let png = |c: &Cached| c.dir.join("img").join(format!("{}-b.png", c.id));
    // 絵のない行は見ない：理由が、間に挟んだ回に依って変わると、[`gate::LOST`] に書いた理由が次の回で効かなくなる
    let shots: Vec<&Cached> = copies.iter().filter(|c| c.chrome.is_some() || png(c).exists()).collect();
    if shots.is_empty() {
        return Err("写しにない".into());
    }
    let same: Vec<&Cached> = shots.into_iter().filter(|c| c.input == input).collect();
    if same.is_empty() {
        // いまの中身も書く（[`gate::LOST`] に理由を書いたあとで、また変わったら気づくように）
        return Err(format!("撮ったときと SVG の中身が違う（いま {}）", input.get(..16).unwrap_or(input)));
    }
    let mut why = format!("倍率 {scale} の写しがない");
    for c in same.into_iter().filter(|c| c.scale == u64::from(scale)) {
        let png = png(c);
        if !png.exists() {
            why = "写しに Chrome の絵がない".into();
            continue;
        }
        if c.chrome.as_deref() != Some(version) {
            why = format!("絵の Chrome の版が違う：{}", c.chrome.as_deref().unwrap_or("書いていない"));
            continue;
        }
        let img = match image::read_png(&png) {
            Ok(img) => img,
            Err(e) => {
                why = format!("絵を読めない：{e}");
                continue;
            }
        };
        if (img.w, img.h) != (w, h) {
            why = format!("絵の大きさが違う（{}×{}・いま {w}×{h}）", img.w, img.h);
            continue;
        }
        return Ok(ChromeShot { img, fonts: c.chrome_fonts.as_ref() });
    }
    Err(why)
}

/// 1 件の絵の出し入れ（出力は `<out>/img/<id>-<種類>.png`。種類は s（sumie）・a（resvg）・b（Chrome）・d（差））。
struct Pictures<'a> {
    img: PathBuf,
    id: usize,
    copies: &'a [Cached],
    input: &'a str,
    version: &'a str,
}

impl Pictures<'_> {
    fn save(&self, kind: &str, i: &Rgba) {
        let _ = image::write_png(&self.img.join(format!("{}-{kind}.png", self.id)), i);
    }

    /// 撮影済みの絵（次の回も使えるように、出力にも写す）。使えなければ、わけを残す。
    fn shot(&self, o: &mut Outcome, size: (u32, u32)) -> Option<Rgba> {
        match find_shot(self.copies, self.input, o.scale, self.version, size) {
            Ok(s) => {
                self.save("b", &s.img);
                o.shot_used = true;
                o.chrome_fonts = s.fonts.cloned();
                Some(s.img)
            }
            Err(e) => {
                o.no_shot = e;
                None
            }
        }
    }

    /// sumie の絵 `c` を Chrome の絵 `b` と比べる。差の絵も、合否を決めるこちらのものにする。
    fn against_chrome(&self, o: &mut Outcome, c: &Rgba, b: &Rgba) {
        if let Some((m, d)) = measure(c, b) {
            self.save("d", &d);
            o.sc = Some(m);
            o.big = big_diffs(c, b);
        }
    }

    /// resvg だけが断った：Chrome の絵とだけ比べる。
    fn without_resvg(&self, o: &mut Outcome, c: &Rgba, error: &str) {
        o.refusal = Refusal::ResvgOnly;
        o.error = format!("resvg だけが断る：{error}");
        self.save("s", c);
        if let Some(b) = self.shot(o, (c.w, c.h)) {
            self.against_chrome(o, c, &b);
        }
    }
}

fn one(
    id: usize,
    item: &Item,
    out_dir: &Path,
    resvg: &Resvg,
    version: &str,
    cache: &BTreeMap<String, Vec<Cached>>,
    fonts: Option<&GateFonts>,
) -> Outcome {
    let mut o = Outcome { id, path: item.path.clone(), scale: 1, ..Outcome::default() };
    if let Some(f) = item.features.split(',').find(|f| SKIP_MARKS.contains(f)) {
        o.excluded = format!("印：{f}");
        return o;
    }
    let svg = match std::fs::read(&item.file) {
        Ok(b) => b,
        Err(e) => {
            o.error = e.to_string();
            o.refusal = Refusal::SumieOnly;
            return o;
        }
    };
    let digest = blake3::hash(&svg).to_hex().to_string();
    o.input = digest.clone();
    let features = crate::corpus::features(&svg);
    o.image_mark = features.contains(&"image");
    o.filter = features.contains(&"filter");
    o.gradient = features.contains(&"gradient");
    let with = match fonts {
        Some(f) => f.sumie(),
        None => SumieInput::no_fonts(),
    };
    let copies = cache.get(&item.path).map(Vec::as_slice).unwrap_or_default();
    let pictures = Pictures { img: out_dir.join("img"), id, copies, input: &digest, version };
    let k = match resvg.tree(&svg) {
        Ok(t) => {
            let (w, h) = Resvg::size(&t);
            let k = crate::compare::scale_for(w, h, item.min_side);
            let (cw, ch) = Resvg::css_size(&t);
            o.fractional = cw.fract() != 0.0 || ch.fract() != 0.0;
            if fonts.is_some() {
                o.resvg_fonts = faces_used(&t).into_iter().map(|(_, post_script)| post_script).collect();
                o.resvg_fonts.sort();
            }
            k
        }
        Err(e) => {
            // resvg が断った：sumie が描けば Chrome と比べる。倍率は sumie の倍率 1 の大きさから、ほかと同じ式で決める
            // （ADR-205 (2)。試しの SVG は倍率 1 のまま）。倍率 1 で描けて倍率 k で断れば sumie だけの断り
            let drawn = match render_sumie_with(&svg, 1, &with) {
                Drawn::Image(c1, imgs) => {
                    let size = sumie_size(&svg, &with).unwrap_or((f64::from(c1.w), f64::from(c1.h)));
                    let (k, fractional) = refused_scale(size, (c1.w, c1.h), item.min_side);
                    o.scale = k;
                    o.fractional = fractional;
                    if k == 1 { Drawn::Image(c1, imgs) } else { render_sumie_with(&svg, k, &with) }
                }
                other => other,
            };
            match drawn {
                Drawn::Refused(s) => {
                    o.refusal = refusal_after_resvg(o.scale);
                    o.error = if o.refusal == Refusal::SumieOnly {
                        format!("resvg が断り、sumie は倍率 1 で描くが倍率 {} で断る：resvg：{e}・{s}", o.scale)
                    } else {
                        format!("両方が断る：resvg：{e}・{s}")
                    };
                }
                Drawn::Image(c, imgs) => {
                    o.images = imgs;
                    pictures.without_resvg(&mut o, &c, &e);
                }
                Drawn::Excluded(reason) => o.excluded = reason,
            }
            return o;
        }
    };
    o.scale = k;
    // sumie だけが断っても、resvg と Chrome の差は測る（単位 4 の 4 回目のレビュー）
    let c = match render_sumie_with(&svg, k, &with) {
        Drawn::Image(c, imgs) => {
            o.images = imgs;
            Some(c)
        }
        Drawn::Excluded(reason) => {
            o.excluded = reason;
            return o;
        }
        Drawn::Refused(e) => {
            o.error = e;
            o.refusal = Refusal::SumieOnly;
            None
        }
    };
    let cached = copies.iter().find(|c| c.scale == u64::from(k) && c.input == digest);
    let a = match cached.and_then(|c| image::read_png(&c.dir.join("img").join(format!("{}-a.png", c.id))).ok()) {
        Some(a) => a,
        None => match resvg.render(&svg, k as f32) {
            Ok(r) => r.img,
            Err(e) => {
                // resvg の描画だけが断った：sumie が描けば Chrome と比べる（resvg だけが断るものと同じ。単位 4 の 4 回目の
                // レビュー）
                let Some(c) = c else {
                    o.error = format!("両方が断る：resvg：{e}・{}", o.error);
                    o.refusal = Refusal::Both;
                    return o;
                };
                pictures.without_resvg(&mut o, &c, &e);
                return o;
            }
        },
    };
    let b = pictures.shot(&mut o, (a.w, a.h));
    pictures.save("a", &a);
    if let Some(b) = &b {
        o.rc = measure(&a, b).map(|x| x.0);
    }
    let Some(c) = c else { return o };
    pictures.save("s", &c);
    match measure(&c, &a) {
        Some((m, d)) => {
            pictures.save("d", &d);
            o.sr = Some(m);
            o.big_r = big_diffs(&c, &a);
        }
        None => o.size_mismatch = format!("大きさが違う（sumie {}×{}・resvg {}×{}）", c.w, c.h, a.w, a.h),
    }
    if let Some(b) = &b {
        pictures.against_chrome(&mut o, &c, b);
    }
    o
}

/// 差の数と、当てた基準の合否（[`Outcome::sr_pass`] などと同じ値。前は画像を含むものも図形と単色の基準で書いていた：
/// ADR-199 (5)）。
fn metrics_line(l: Line, key: &str, m: &Option<Metrics>, pass: bool) -> Line {
    match m {
        Some(m) => l
            .int(&format!("{key}_over8"), m.over8)
            .int(&format!("{key}_over16"), m.over16)
            .int(&format!("{key}_flat_max"), m.flat_max)
            .int(&format!("{key}_max"), m.max_diff)
            .bool(&format!("{key}_pass"), pass),
        None => l,
    }
}

fn write_outputs(
    out_dir: &Path,
    results: &[Outcome],
    chrome: &str,
    cache: &BTreeMap<String, Vec<Cached>>,
    partial: bool,
    fonts: Option<&GateFonts>,
) -> Result<(), String> {
    let mut jsonl = String::new();
    for o in results {
        let mut l = Line::new()
            .int("id", o.id as u64)
            .str("path", o.path.as_str())
            .int("scale", o.scale)
            .str("input", o.input.as_str());
        // 使った Chrome の絵の版（次の回が照らす）
        if o.shot_used {
            l = l.str("chrome", chrome);
        }
        if let Some(f) = fonts {
            l = l.str("fonts", f.mark.as_str());
        }
        if let Some(u) = &o.chrome_fonts {
            l = l
                .str("resvg_fonts", o.resvg_fonts.join(","))
                .str("chrome_fonts", u.given.join(","))
                .str("chrome_other_fonts", u.other.join(","));
        }
        if let Some(m) = o.sr.as_ref().or(o.sc.as_ref()) {
            l = l.int("w", m.w).int("h", m.h).int("n_all", m.n_all);
        }
        l = l.str("basis", o.basis().name());
        l = metrics_line(l, "sr", &o.sr, o.sr_pass());
        l = metrics_line(l, "sc", &o.sc, o.sc_pass());
        l = metrics_line(l, "rc", &o.rc, o.rc_pass());
        if let Some(b) = o.big {
            l = l.int("big", b);
        }
        if let Some(b) = o.big_r {
            l = l.int("big_r", b);
        }
        l = l
            .str("excluded", o.excluded.as_str())
            .str("error", o.error.as_str())
            .str("size_mismatch", o.size_mismatch.as_str())
            .str("no_shot", o.no_shot.as_str())
            .str("judge", o.judge().name())
            .bool("images", o.images)
            .bool("partial", partial)
            .bool("fractional_size", o.fractional);
        jsonl.push_str(&l.to_json());
        jsonl.push('\n');
    }
    std::fs::write(out_dir.join("report.jsonl"), jsonl).map_err(|e| e.to_string())?;

    let mut s = String::new();
    let _ = writeln!(
        s,
        "sumie（{}）と resvg 0.48.1・{chrome} の差（乗算済み RGBA8）。CPU：{}\n",
        sumie::RENDERER,
        crate::corpus::cpu_name()
    );
    if let Some(f) = fonts {
        let _ = writeln!(s, "書体：{}\n", f.about);
    }
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for o in results.iter().filter(|o| !o.excluded.is_empty()) {
        *reasons.entry(o.excluded.clone()).or_default() += 1;
    }
    let set: Vec<&Outcome> = results.iter().filter(|o| o.excluded.is_empty()).collect();
    let probes = set.iter().filter(|o| o.path.starts_with("tests/svg/")).count();
    let _ = writeln!(s, "## 集まり（ADR-89 (2)）");
    let _ = writeln!(
        s,
        "全 {} 件・外した {} 件・集まり {} 件（うち試しの SVG {probes} 件。基準：図形と単色 {}・グラデーションを含む {}・filter を含む {}・画像を含む {}）",
        results.len(),
        results.len() - set.len(),
        set.len(),
        set.iter().filter(|o| o.basis() == Basis::Shape).count(),
        set.iter().filter(|o| o.basis() == Basis::Gradient).count(),
        set.iter().filter(|o| o.basis() == Basis::Filter).count(),
        set.iter().filter(|o| o.basis() == Basis::Image).count()
    );
    let _ = writeln!(s, "外した理由：");
    for (r, n) in &reasons {
        let _ = writeln!(s, "  {r}：{n}");
    }
    let by = |r: Refusal| -> Vec<&&Outcome> { set.iter().filter(|o| o.refusal == r).collect() };
    let (both, resvg_only, sumie_only) = (by(Refusal::Both), by(Refusal::ResvgOnly), by(Refusal::SumieOnly));
    // sumie と resvg：resvg が描いたもの（sumie だけの断り・大きさの違いは外れ）
    let with_resvg: Vec<&&Outcome> =
        set.iter().filter(|o| !o.images && matches!(o.refusal, Refusal::None | Refusal::SumieOnly)).collect();
    let _ = writeln!(
        s,
        "\n## sumie と resvg（細かい基準。合否にしない。図形と単色：8/255 を超える画素が 2% 以下・平らな所の差 2/255 以下。グラデーション・filter を含むものは 16/255 を超える画素が 1% 以下）"
    );
    let pass = with_resvg.iter().filter(|o| o.sr_pass()).count();
    let mismatched = with_resvg.iter().filter(|o| !o.size_mismatch.is_empty()).count();
    let _ = writeln!(
        s,
        "比べた {} 件（大きさが違う {mismatched} 件と sumie だけが断る {} 件は外れ）・両方が断る {} 件・resvg だけが断る {} 件",
        with_resvg.len(),
        sumie_only.len(),
        both.len(),
        resvg_only.len()
    );
    let _ = writeln!(s, "基準で通る {pass}/{}", with_resvg.len());
    for (label, basis) in [("グラデーションを含むもの", Basis::Gradient), ("filter を含むもの", Basis::Filter)]
    {
        let group: Vec<&&&Outcome> = with_resvg.iter().filter(|o| o.basis() == basis).collect();
        let _ =
            writeln!(s, "うち {label}：基準で通る {}/{}", group.iter().filter(|o| o.sr_pass()).count(), group.len());
    }
    // 目標と分布は図形と単色の基準のものだけ（ADR-56 (1)）。目標の分母は sumie だけが断るものと大きさが違うものも含む
    let shapes: Vec<&&&Outcome> = with_resvg.iter().filter(|o| o.basis() == Basis::Shape).collect();
    let measured: Vec<&&&Outcome> = shapes.iter().copied().filter(|o| o.sr.is_some()).collect();
    let goal = measured.iter().filter(|o| o.sr.as_ref().is_some_and(|m| ratio8(m) <= 0.005 && m.flat_max <= 2)).count();
    let _ = writeln!(s, "図形と単色の基準のもの：目標（0.5%）で通る {goal}/{}", shapes.len());
    let mut r: Vec<f64> = measured.iter().filter_map(|o| o.sr.as_ref().map(ratio8)).collect();
    r.sort_by(f64::total_cmp);
    if !r.is_empty() {
        let p = |q: f64| r[((r.len() - 1) as f64 * q).round() as usize] * 100.0;
        let _ = writeln!(
            s,
            "8/255 を超える画素の割合：中央 {:.3}%・90% {:.3}%・99% {:.3}%・最大 {:.3}%",
            p(0.5),
            p(0.9),
            p(0.99),
            p(1.0)
        );
    }
    let flat_bad = measured.iter().filter(|o| o.sr.as_ref().is_some_and(|m| m.flat_max > 2)).count();
    let _ = writeln!(s, "平らな所の差が 2/255 を超える：{flat_bad} 件");
    // Chrome との差（両方が断るもののほか）
    let chrome_set: Vec<&&Outcome> = set.iter().filter(|o| o.refusal != Refusal::Both).collect();
    let with_chrome: Vec<&&&Outcome> =
        chrome_set.iter().filter(|o| o.refusal == Refusal::SumieOnly || o.no_shot.is_empty()).collect();
    let pass_c = with_chrome.iter().filter(|o| o.sc_pass()).count();
    let rc_pass = with_chrome.iter().filter(|o| o.rc_pass()).count();
    let fractional = with_chrome.iter().filter(|o| o.fractional).count();
    let _ = writeln!(
        s,
        "\n## Chrome との差（細かい基準。合否にしない。{} 件。sumie だけが断るものは外れ）",
        with_chrome.len()
    );
    let _ = writeln!(s, "sumie と Chrome が同じ基準で通る {pass_c}・resvg と Chrome が通る {rc_pass}");
    let _ = writeln!(s, "大きさが整数でない（Chrome が引き伸ばす）{fractional} 件");
    // 書体を渡す関門：Chrome と resvg の書体が違うもの（絵の差のもとが書体の選び方にあるとわかるように）
    if fonts.is_some() {
        // resvg が 1 字も描かないもの（大きさ 0 など）は、書体では比べない
        let used = |o: &Outcome| {
            let drawn = !o.resvg_fonts.is_empty();
            o.chrome_fonts.as_ref().is_some_and(|u| !u.other.is_empty() || (drawn && u.given != o.resvg_fonts))
        };
        let differ: Vec<&&&Outcome> = with_chrome.iter().copied().filter(|o| used(o)).collect();
        let _ = writeln!(s, "resvg と Chrome の使った書体が違う {} 件：", differ.len());
        for o in differ {
            let Some(u) = &o.chrome_fonts else { continue };
            let other =
                if u.other.is_empty() { String::new() } else { format!("＋渡していない {}", u.other.join(",")) };
            let _ = writeln!(s, "  {}：resvg {}・Chrome {}{other}", o.path, o.resvg_fonts.join(","), u.given.join(","));
        }
    }
    // 細かい基準で外れたもの
    let cand: Vec<(&&&Outcome, Vec<&'static str>)> =
        with_chrome.iter().map(|o| (*o, o.candidate())).filter(|(_, w)| !w.is_empty()).collect();
    let unknown: Vec<&(&&&Outcome, Vec<&'static str>)> = cand.iter().filter(|(o, _)| o.known().is_none()).collect();
    let _ = writeln!(
        s,
        "\n## 細かい基準で外れたもの（合否にしない。sumie だけが断る・大きさが resvg と違う・Chrome と大きな差の画素がある・resvg と Chrome は近いのに sumie が両方から外れる・画像も filter も含まないもので Chrome と平らな所で違う・画像を含むもので Chrome と 16/255・1% で外れる）：{} 件（既知の差 {}・理由のないもの {}）",
        cand.len(),
        cand.len() - unknown.len(),
        unknown.len()
    );
    for (o, why) in &cand {
        let detail = format!(
            "Chrome と {:.3}%・平らな所 {}・大きな差 {}",
            o.sc.as_ref().map_or(0.0, ratio8) * 100.0,
            o.sc.as_ref().map_or(0, |m| m.flat_max),
            o.big.unwrap_or(0)
        );
        match o.known() {
            Some(r) => {
                let _ = writeln!(s, "  {}（id {}。{detail}）：既知の差：{r}", o.path, o.id);
            }
            None => {
                let _ = writeln!(s, "  {}（id {}。{detail}）：理由なし（{}）", o.path, o.id, why.join("・"));
            }
        }
    }
    // KNOWN に挙げたのに外れなくなったもの（直ったか、集まりから外れた。一覧を見直す）
    // 線を超えて認めているもの（細かい基準では外れていなくても）と、絵がなくて確かめられないものは除く
    let in_use = |o: &Outcome| !o.no_shot.is_empty() || matches!(o.judge(), gate::Judge::Known(_));
    let stale: Vec<&str> = KNOWN
        .iter()
        .map(|k| k.path)
        .filter(|p| !cand.iter().any(|(o, _)| o.path == *p) && !results.iter().any(|o| o.path == *p && in_use(o)))
        .collect();
    if !stale.is_empty() && !partial {
        let _ = writeln!(s, "既知の差に挙げたが、細かい基準で外れていないもの（一覧を見直す）：");
        for p in &stale {
            let _ = writeln!(s, "  {p}");
        }
    }
    // 前の回との件ごとの比べ（細かい基準。外れたら理由を書く）。同じ入力と倍率の写しだけを照らす（単位 4 の 4 回目のレビュー）
    let prev = |o: &Outcome| {
        cache.get(&o.path).and_then(|v| {
            v.iter().find(|c| c.prev && c.has_verdict() && c.input == o.input && c.scale == u64::from(o.scale))
        })
    };
    // 前の回の合否は今の基準で（写しの基準が違えば写しの絵から測り直す。ADR-199 (5)）。測り直せない（写しの絵がない）ものは
    // 数を書く
    let prevs: BTreeMap<usize, Option<Verdict>> =
        set.iter().filter_map(|o| prev(o).map(|c| (o.id, c.verdict(o.basis())))).collect();
    let unmeasured = prevs.values().filter(|v| v.is_none()).count();
    let prev_verdict = |o: &Outcome| prevs.get(&o.id).copied().flatten();
    let sc_lost: Vec<&&&Outcome> = with_chrome
        .iter()
        .copied()
        .filter(|o| !o.sc_pass() && prev_verdict(o).is_some_and(|(_, sc)| sc == Some(true)))
        .collect();
    let sr_lost: Vec<&&&Outcome> =
        with_resvg.iter().filter(|o| !o.sr_pass() && prev_verdict(o).is_some_and(|(sr, _)| sr == Some(true))).collect();
    let compared_prev = set.iter().filter(|o| prev(o).is_some()).count();
    let _ = writeln!(
        s,
        "\n## 前の回との比べ（細かい基準。合否にしない。悪くなったら理由を書く。写しに合否のある {compared_prev} 件。今の基準で測り直せなかった {unmeasured} 件）"
    );
    let before =
        |f: fn(Verdict) -> Option<bool>| set.iter().filter(|o| prev_verdict(o).and_then(f) == Some(true)).count();
    let no_shot_now = set
        .iter()
        .filter(|o| {
            o.sc.is_none() && o.refusal != Refusal::SumieOnly && prev_verdict(o).is_some_and(|v| v.1 == Some(true))
        })
        .count();
    let _ = writeln!(
        s,
        "sumie と Chrome が通る：今 {pass_c}・前 {}（通っていて外れた {}・絵を使えなくなった {no_shot_now}）",
        before(|v| v.1),
        sc_lost.len()
    );
    let _ =
        writeln!(s, "sumie と resvg が通る：今 {pass}・前 {}（通っていて外れた {}）", before(|v| v.0), sr_lost.len());
    for o in &sc_lost {
        let _ = writeln!(s, "  Chrome：{}（id {}）", o.path, o.id);
    }
    for o in &sr_lost {
        let _ = writeln!(s, "  resvg：{}（id {}）", o.path, o.id);
    }
    // 絵の合否（ADR-267 (2)）
    let mut verdict = String::new();
    Gate::new(results, cache, partial, gate::LOST).write(&mut verdict);
    s += &verdict;
    for (title, list) in [
        ("sumie だけが断る（外れ）", &sumie_only),
        ("両方が断る（集まりの外）", &both),
        ("resvg だけが断る（sumie は描いた）", &resvg_only),
    ] {
        if !list.is_empty() {
            let _ = writeln!(s, "\n## {title}");
            for o in list.iter() {
                let _ = writeln!(s, "  {}：{}", o.path, o.error);
            }
        }
    }
    let mism: Vec<&&&Outcome> = with_resvg.iter().filter(|o| !o.size_mismatch.is_empty()).collect();
    if !mism.is_empty() {
        let _ = writeln!(s, "\n## 大きさが違う（外れ）");
        for o in &mism {
            let _ = writeln!(s, "  {}：{}", o.path, o.size_mismatch);
        }
    }
    std::fs::write(out_dir.join("summary.txt"), &s).map_err(|e| e.to_string())?;

    // 不合格・人が見るもの・既知の差・合否を決めた相手との差の大きい順の一覧
    // （断ったもの・大きさの違うものは、比べた数がないので、それぞれの中の先に置く）
    let key = |o: &Outcome| f64::from(o.judge().rank()) + o.judged().map_or(0.9, |c| c.part(c.over16) / 200.0);
    let mut order: Vec<&&Outcome> = set.iter().collect();
    order.sort_by(|a, b| key(b).total_cmp(&key(a)));
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>sumie と resvg・Chrome</title><style>body{font-family:sans-serif}pre{white-space:pre-wrap}\
         img{max-width:220px;image-rendering:pixelated;background:repeating-conic-gradient(#ccc 0 25%,#fff 0 50%) 0 0/16px 16px}\
         td{vertical-align:top;padding:4px}</style>",
    );
    let _ = write!(html, "<pre>{}</pre>", verdict.trim().replace('&', "&amp;").replace('<', "&lt;"));
    html.push_str(
        "<table><tr><th>道</th><th>sumie</th><th>resvg</th><th>Chrome</th><th>差（Chrome の絵と。絵がなければ resvg と）</th></tr>",
    );
    for o in order {
        let m = o.sr.as_ref();
        let note = if !o.size_mismatch.is_empty() {
            o.size_mismatch.clone()
        } else if !o.error.is_empty() {
            o.error.clone()
        } else {
            format!(
                "8/255 超 {:.3}%・平らな所 {}・最大 {}",
                m.map_or(0.0, ratio8) * 100.0,
                m.map_or(0, |m| m.flat_max),
                m.map_or(0, |m| m.max_diff)
            )
        };
        let with = |c: Option<Counts>| c.map_or("比べていない".to_string(), Counts::text);
        let chrome =
            if o.no_shot.is_empty() { with(o.chrome_counts()) } else { format!("絵なし（{}）", o.no_shot) };
        let _ = write!(
            html,
            "<tr><td>{}<br>id {}・倍率 {}<br><b>{}</b><br>Chrome と：{}<br>resvg と：{}・{}</td>\
             <td><img src=img/{id}-s.png></td><td><img src=img/{id}-a.png></td><td><img src=img/{id}-b.png></td>\
             <td><img src=img/{id}-d.png></td></tr>",
            o.path.replace('<', "&lt;"),
            o.id,
            o.scale,
            o.judge().text().replace('<', "&lt;"),
            chrome.replace('<', "&lt;"),
            with(o.resvg_counts()),
            note.replace('<', "&lt;"),
            id = o.id
        );
    }
    html.push_str("</table>");
    std::fs::write(out_dir.join("index.html"), html).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus;

    fn metrics(over8: u64, over16: u64, flat: u8) -> Metrics {
        Metrics { n_all: 1000, over8, over16, flat_max: flat, ..Metrics::default() }
    }

    /// 中身で基準を選ぶ（試しの SVG は印を持たない）。filter を含むものは 16/255・1% で、平らな所の差を候補にしない
    /// （ADR-205 (1)）。グラデーションだけのものは 16/255・1% で、Chrome との平らな所の差は候補のまま（ADR-206 (5)）。
    #[test]
    fn bases_follow_contents() {
        let filter = corpus::features(b"<svg><rect filter='url(#f)'/></svg>");
        let gradient = corpus::features(b"<svg><linearGradient id='g'/><rect fill='url(#g)'/></svg>");
        assert!(filter.contains(&"filter") && !filter.contains(&"gradient"));
        assert!(gradient.contains(&"gradient") && !gradient.contains(&"filter"));
        // 16/255 を超える画素 0.9%・8/255 を超える画素 3%・平らな所 5
        let m = metrics(30, 9, 5);
        let shape =
            Outcome { sc: Some(m.clone()), sr: Some(m.clone()), rc: Some(metrics(0, 0, 0)), ..Outcome::default() };
        assert_eq!(shape.basis(), Basis::Shape);
        assert!(!shape.sc_pass());
        assert_eq!(shape.candidate(), ["resvg と Chrome は近いのに両方から外れる", "Chrome と平らな所で違う"]);
        // グラデーションだけ：16/255・1% で通るが、平らな所の差は候補のまま
        let graded = Outcome { gradient: true, ..shape.clone() };
        assert_eq!(graded.basis(), Basis::Gradient);
        assert!(graded.sc_pass() && graded.sr_pass() && graded.rc_pass());
        assert_eq!(graded.candidate(), ["Chrome と平らな所で違う"]);
        let filtered = Outcome { filter: true, gradient: true, ..shape.clone() };
        assert_eq!(filtered.basis(), Basis::Filter);
        assert!(filtered.sc_pass() && filtered.sr_pass() && filtered.rc_pass());
        assert!(filtered.candidate().is_empty(), "平らな所の差は候補にしない");
        // 16/255・1% で両方から外れれば候補（resvg と Chrome は通る）
        let worse = Outcome { sc: Some(metrics(30, 11, 0)), sr: Some(metrics(30, 11, 0)), ..filtered.clone() };
        assert_eq!(worse.candidate(), ["resvg と Chrome は近いのに両方から外れる"]);
        // 大きな差の画素はどの基準でも候補
        assert_eq!(Outcome { big: Some(1), ..filtered }.candidate(), ["Chrome と大きな差の画素がある"]);
        // 画像を含むものは filter を含んでも画像の基準（resvg とは数えない）
        let image = Outcome { images: true, filter: true, gradient: true, sc: Some(metrics(30, 11, 0)), ..shape };
        assert_eq!(image.basis(), Basis::Image);
        assert!(!image.sr_pass() && !image.rc_pass());
        assert_eq!(image.candidate(), ["Chrome と画像の基準（16/255・1%）で外れる"]);
    }

    /// 写しの合否は同じ基準ならそのまま、基準を書いていない写しは図形と単色の基準とみなす（違う基準なら絵から測り直す）。
    #[test]
    fn cached_verdicts_keep_their_basis() {
        let c = Cached {
            dir: PathBuf::from("/nonexistent"),
            sr_pass: Some(true),
            sc_pass: Some(false),
            basis: cached_basis(None),
            ..Cached::default()
        };
        assert!(c.has_verdict());
        assert_eq!(c.verdict(Basis::Shape), Some((Some(true), Some(false))));
        // 基準が違い、絵がない：比べられない
        assert_eq!(c.verdict(Basis::Filter), None);
        let f = Cached { basis: Some(Basis::Filter), ..c.clone() };
        assert_eq!(f.verdict(Basis::Filter), Some((Some(true), Some(false))));
        assert!(!Cached { sr_pass: None, sc_pass: None, ..c.clone() }.has_verdict());
        assert_eq!(Basis::parse("image"), Some(Basis::Image));
        assert_eq!(Basis::parse("gradient"), Some(Basis::Gradient));
        // 知らない名前の基準の写しは、同じ基準とみなさず測り直す（絵がないので比べられない）
        assert_eq!(cached_basis(Some("plain")), None);
        assert_eq!(cached_basis(Some("filter")), Some(Basis::Filter));
        assert_eq!(Cached { basis: cached_basis(Some("plain")), ..c.clone() }.verdict(Basis::Shape), None);
        assert_eq!(Basis::parse("plain"), None);
    }

    /// 撮影済みの絵がある文書はその絵と比べ、使えない文書は「絵なし」の理由を書いて resvg とだけ比べる。
    #[test]
    fn a_shot_is_used_only_for_the_same_document() {
        let dir = crate::launch::fake::Dir::new("cached");
        let svg =
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"6\"><rect width=\"8\" height=\"6\"/></svg>";
        let (file, old, out) = (dir.0.join("a.svg"), dir.0.join("old"), dir.0.join("out"));
        std::fs::write(&file, svg).unwrap();
        for d in [&old, &out] {
            std::fs::create_dir_all(d.join("img")).unwrap();
        }
        let write = |w: u32, h: u32| {
            let px = [0, 0, 0, 255].repeat((w * h) as usize);
            image::write_png(&old.join("img/5-b.png"), &Rgba { w, h, px }).unwrap();
        };
        write(8, 6);
        let item = Item { path: "a.svg".into(), file, features: String::new(), min_side: 0 };
        let input = blake3::hash(svg.as_bytes()).to_hex().to_string();
        let version = shot_version();
        let compare = |path: &str, version: &str, input: &str, scale: u32| {
            let line = format!(
                "{{\"id\":5,\"path\":\"{path}\",\"scale\":{scale},\"input\":\"{input}\",\"chrome\":\"{version}\",\"n_all\":48,\"sc_over16\":2,\"sc_pass\":true,\"big\":1}}\n"
            );
            std::fs::write(old.join("report.jsonl"), line).unwrap();
            let cache = load_cache(&[], std::slice::from_ref(&old), None, &[]).unwrap();
            assert_eq!(cache[path][0].counts, Some(Counts { big: 1, over16: 2, n_all: 48 }));
            one(0, &item, &out, &Resvg::new(&Fonts::None), &shot_version(), &cache, None)
        };
        let o = compare("a.svg", &version, &input, 1);
        assert_eq!((o.no_shot.as_str(), o.error.as_str(), o.big, o.big_r), ("", "", Some(0), Some(0)));
        assert!(o.sc.is_some() && o.sc_pass());
        assert_eq!(o.judge(), gate::Judge::Fine);
        // 使えない絵：理由を書き、resvg とだけ比べる
        for (o, why) in [
            (compare("b.svg", &version, &input, 1), "写しにない"),
            (compare("a.svg", "Google Chrome for Testing 1.0", &input, 1), "版が違う"),
            (compare("a.svg", &version, "00", 1), &format!("中身が違う（いま {}）", &input[..16])),
            (compare("a.svg", &version, &input, 2), "倍率 1 の写しがない"),
            (compare("a.svg", "", &input, 1), "版が違う"),
        ] {
            assert!(o.no_shot.contains(why), "{why}：{}", o.no_shot);
            assert!(o.sc.is_none() && o.big.is_none() && o.sr.is_some() && o.big_r == Some(0), "{why}");
        }
        write(7, 6);
        assert!(compare("a.svg", &version, &input, 1).no_shot.contains("大きさが違う（7×6・いま 8×6）"));
        std::fs::write(old.join("img/5-b.png"), b"\x89PNG").unwrap();
        assert!(compare("a.svg", &version, &input, 1).no_shot.contains("絵を読めない"));
        std::fs::remove_file(old.join("img/5-b.png")).unwrap();
        assert!(compare("a.svg", &version, &input, 1).no_shot.contains("Chrome の絵がない"));
    }

    /// 写しが 2 つあれば、使える絵のある方を使う（先のフォルダの絵が使えなくても、後ろへ進む）。
    #[test]
    fn a_later_cache_lends_its_shot() {
        let dir = crate::launch::fake::Dir::new("lend");
        let version = shot_version();
        let copy = |name: &str, color: u8, chrome: Option<&str>| {
            let d = dir.0.join(name);
            std::fs::create_dir_all(d.join("img")).unwrap();
            let px = [color, 0, 0, 255].repeat(4);
            image::write_png(&d.join("img/0-b.png"), &Rgba { w: 2, h: 2, px }).unwrap();
            Cached { dir: d, scale: 1, input: "x".into(), chrome: chrome.map(str::to_string), ..Cached::default() }
        };
        let (old, unknown) = (copy("old", 1, Some("Google Chrome for Testing 1.0")), copy("unknown", 2, None));
        let (good, second) = (copy("good", 3, Some(&version)), copy("second", 4, Some(&version)));
        let color =
            |c: &[Cached]| find_shot(c, "x", 1, &version, (2, 2)).map(|s| s.img.px[0]).map_err(|e| e.contains("版"));
        assert_eq!(color(&[old.clone(), unknown.clone(), good.clone(), second.clone()]), Ok(3));
        assert_eq!(color(&[second, good]), Ok(4));
        assert_eq!(color(&[old, unknown]), Err(true));
    }

    /// 書体の印の違う写しは読まない。壊れた行は、飛ばさずに誤りにする。
    #[test]
    fn caches_are_read_for_the_same_fonts() {
        let dir = crate::launch::fake::Dir::new("fonts");
        let ws = workspace_root().join("tests/fonts/resvg");
        let gate = GateFonts::parse(&ws.display().to_string()).unwrap().unwrap();
        let load = |fonts: &str, with: Option<&GateFonts>| {
            let line = format!("{{\"id\":1,\"path\":\"a.svg\",\"scale\":1,\"input\":\"x\"{fonts}}}\n");
            std::fs::write(dir.0.join("report.jsonl"), line).unwrap();
            match load_cache(std::slice::from_ref(&dir.0), &[], with, &[]) {
                Ok(c) => {
                    assert!(!c.is_empty(), "空の写しは断る");
                    c.len()
                }
                Err(e) => {
                    assert!(e.contains("使える行がない"), "{e}");
                    0
                }
            }
        };
        let (now, old) = (format!(",\"fonts\":\"{}\"", gate.mark), ",\"fonts\":\"b8b0ff58fd2eb573\"");
        assert_eq!((load("", None), load(&now, None), load(old, None)), (1, 0, 0));
        assert_eq!((load("", Some(&gate)), load(&now, Some(&gate)), load(old, Some(&gate))), (0, 1, 1));
        assert_eq!(load(",\"fonts\":\"0123456789abcdef\"", Some(&gate)), 0);
        std::fs::write(dir.0.join("report.jsonl"), "{\"path\":\"a.svg\"}\n{\"path\":\"b.s").unwrap();
        let e = load_cache(std::slice::from_ref(&dir.0), &[], None, &[]).unwrap_err();
        assert!(e.contains("2 行目"), "{e}");
    }

    /// 大きな差の画素：差が 128 以上で、まわりの 3 × 3 に差 64 以内の相手がないもの。余分も抜けも数える。
    #[test]
    fn big_diffs_count_what_a_pixel_of_shift_cannot_explain() {
        // 黒い 9 × 9 に、点を置く
        let img = |dots: &[(usize, usize, u8)]| {
            let mut px = [0, 0, 0, 255].repeat(81);
            for (x, y, v) in dots {
                px[(y * 9 + x) * 4 + 1] = *v;
            }
            Rgba { w: 9, h: 9, px }
        };
        let none = img(&[]);
        for (v, n) in [(127, 0), (128, 1), (255, 1)] {
            assert_eq!(big_diffs(&img(&[(4, 4, v)]), &none), Some(n), "余分 {v}");
            assert_eq!(big_diffs(&none, &img(&[(4, 4, v)])), Some(n), "抜け {v}");
        }
        let moved = |x, y, v| big_diffs(&img(&[(4, 4, 255)]), &img(&[(x, y, v)]));
        assert_eq!([moved(5, 4, 255), moved(3, 5, 255)], [Some(0); 2], "1 画素のずれ");
        assert_eq!([moved(6, 4, 255), moved(4, 2, 255)], [Some(2); 2], "2 画素のずれ");
        assert_eq!([moved(5, 4, 191), moved(5, 4, 190)], [Some(0), Some(2)], "近い色は 64 まで");
        // 端の画素
        assert_eq!(big_diffs(&img(&[(0, 0, 255), (8, 8, 255)]), &img(&[(1, 0, 255)])), Some(1));
        assert_eq!(big_diffs(&none, &Rgba { w: 81, h: 1, px: none.px.clone() }), None);
    }

    /// 画像を含む文書は、絵がなければ、resvg（画像を描かない）と合っても「線の内」にしない。
    #[test]
    fn documents_with_images_need_a_shot() {
        let dir = crate::launch::fake::Dir::new("image");
        std::fs::create_dir_all(dir.0.join("img")).unwrap();
        let file = dir.0.join("a.svg");
        std::fs::write(&file, square("#000").replace("</svg>", "<image width='9' height='9'/></svg>")).unwrap();
        let item = Item { path: "a.svg".into(), file, features: String::new(), min_side: 0 };
        let o = one(0, &item, &dir.0, &Resvg::new(&Fonts::None), &shot_version(), &BTreeMap::new(), None);
        assert_eq!((o.big_r, o.images, o.excluded.as_str(), o.error.as_str()), (Some(0), false, "", ""));
        assert!(matches!(o.judge(), gate::Judge::See(_)), "{:?}", o.judge());
    }

    /// 既定の集まりの全部を既定の倍率で流す回だけを、合否に使う。
    #[test]
    fn anything_but_the_whole_set_is_partial() {
        let ws = workspace_root();
        // 名前を変えた文書：前の道はもうなく、新しい道は集まりにある
        let (items, _) = load_items(&ws, &[], DEFAULT_MIN_SIDE).unwrap();
        let has = |p: &str| items.iter().any(|i| i.path == p);
        assert!(MOVED.iter().all(|(old, new)| !has(old) && has(new)));
        let load = |args: &[&str], min_side| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let (items, partial) = load_items(&ws, &args, min_side).unwrap();
            (items.len(), partial)
        };
        let (all, partial) = load(&[], DEFAULT_MIN_SIDE);
        assert!(all > 4000 && !partial);
        assert_eq!(load(&["--limit", "3"], DEFAULT_MIN_SIDE), (3, true));
        assert_eq!(load(&[], 0), (all, true));
        let root = ws.join("corpus").display().to_string();
        for args in [&["--filter", "tests/svg/m0"][..], &["--all"], &["--root", &root]] {
            assert!(load(args, DEFAULT_MIN_SIDE).1, "{args:?}");
        }
    }

    /// 撮影済みの絵の置き場は、渡さなくても、いつも読む。前の回は `--cache` の初めのフォルダで、渡さなければ置き場。
    #[test]
    fn the_shots_are_always_read() {
        let dir = crate::launch::fake::Dir::new("shots");
        let folder = |name: &str| {
            let d = dir.0.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("report.jsonl"), "{\"id\":1,\"path\":\"a.svg\",\"scale\":1,\"input\":\"x\"}\n")
                .unwrap();
            d
        };
        let ws = workspace_root().join("tests/fonts/resvg");
        let mut fonts = GateFonts::parse(&ws.display().to_string()).unwrap().unwrap();
        assert!(shots_for(&dir.0, None).is_empty() && shots_for(&dir.0, Some(&fonts)).is_empty(), "この機械にない");
        let base = folder("local/compare/sumie-m4-9");
        // 置き場は、出力にできない（絵が 1 枚もなくても）
        let e = crate::compare::out_folder(&base.join("x"), "img", "-b.png", &shots(&dir.0)).unwrap_err();
        assert!(e.contains("と重なる"), "{e}");
        assert_eq!((shots_for(&dir.0, None), shots_for(&dir.0, Some(&fonts))), (vec![base.clone()], vec![]));
        let text = folder("local/compare/sumie-m5-p2-1");
        assert_eq!(shots_for(&dir.0, Some(&fonts)), [text]);
        fonts.mark = "0".into();
        assert!(shots_for(&dir.0, Some(&fonts)).is_empty(), "ほかの書体の絵は使わない");
        let (last, lent) = (folder("last"), folder("lent"));
        let read = |dirs: &[&PathBuf]| -> Vec<(bool, bool)> {
            let dirs: Vec<PathBuf> = dirs.iter().map(|d| d.to_path_buf()).collect();
            let cache = load_cache(&dirs, std::slice::from_ref(&base), None, &[]).unwrap();
            cache["a.svg"].iter().map(|c| (c.prev, c.base)).collect()
        };
        assert_eq!(read(&[]), [(true, true)]);
        assert_eq!(read(&[&last, &lent]), [(false, true), (true, false), (false, false)]);
        assert_eq!(read(&[&last, &base]), [(false, true), (true, false)], "2 度は読まない");
        assert_eq!(read(&[&base]), [(true, true)]);
        // 絵の枚数が違えば断る（置き場を読まない回は照らさない）
        let cache = load_cache(&[], std::slice::from_ref(&base), None, &[]).unwrap();
        assert!(check_shots(&dir.0, &cache).unwrap_err().contains("絵が 0 枚（3554 枚のはず）"));
        let row =
            |id: usize| format!("{{\"id\":{id},\"path\":\"{id}\",\"scale\":1,\"input\":\"x\",\"chrome\":\"v\"}}\n");
        std::fs::write(base.join("report.jsonl"), (0..3554).map(row).collect::<String>()).unwrap();
        check_shots(&dir.0, &load_cache(&[], std::slice::from_ref(&base), None, &[]).unwrap()).unwrap();
        let twice = load_cache(&[last.clone(), last.clone()], &[], None, &[]).unwrap();
        assert!(twice.values().all(|c| c.len() == 1 && c[0].prev), "同じフォルダは 1 度だけ読む");
        check_shots(&dir.0, &load_cache(&[last], &[], None, &[]).unwrap()).unwrap();
        // 名前を変えた文書は、新しい名前で読む。行き先に絵があれば、どちらかを忘れるので断る
        let moved = |list: &[(&str, &str)]| load_cache(&[], std::slice::from_ref(&base), None, list);
        let cache = moved(&[("1", "new"), ("gone", "2")]).unwrap();
        assert!(cache.contains_key("new") && !cache.contains_key("1") && cache.len() == 3554);
        assert!(moved(&[("1", "2")]).unwrap_err().contains("2 が 2 行ある"));
    }

    /// 黒い 40 × 40 で、隅の `side` × `side` だけを `v` にした絵。
    fn patch(side: usize, v: u8) -> Rgba {
        let mut px = [0, 0, 0, 255].repeat(1600);
        for (x, y) in (0..side).flat_map(|y| (0..side).map(move |x| (x, y))) {
            px[(y * 40 + x) * 4..][..3].fill(v);
        }
        Rgba { w: 40, h: 40, px }
    }

    fn corner(marked: bool) -> Rgba {
        patch(if marked { 4 } else { 0 }, 255)
    }

    fn square(color: &str) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"><rect width=\"40\" height=\"40\" fill=\"{color}\"/></svg>"
        )
    }

    /// 道具を通しで何回か流す：前の回の出力が、次の回の「前の回」になる。Chrome の絵とだけ違う所・resvg とだけ違う所を取り違えず、
    /// 絵を使えなくなった文書・なくなった文書は、間に何回挟んでも忘れない。
    #[test]
    fn a_run_hands_its_results_to_the_next() {
        let dir = crate::launch::fake::Dir::new("runs");
        let (root, base) = (dir.0.join("root"), dir.0.join("base"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(base.join("img")).unwrap();
        let mut rows = String::new();
        for (id, name) in ["same", "chrome", "resvg", "faint", "gone"].into_iter().enumerate() {
            let text = square("#000");
            std::fs::write(root.join(format!("{name}.svg")), &text).unwrap();
            // Chrome と resvg の絵：名前の側だけ、隅を白くする。faint は、Chrome の広めの隅（6.25%）だけを少し明るくする
            for (side, marked) in [("a", "resvg"), ("b", "chrome")] {
                let img = if (side, name) == ("b", "faint") { patch(10, 40) } else { corner(marked == name) };
                image::write_png(&base.join(format!("img/{id}-{side}.png")), &img).unwrap();
            }
            rows += &format!(
                "{{\"id\":{id},\"path\":\"{name}.svg\",\"scale\":1,\"input\":\"{}\",\"chrome\":\"{}\",\"n_all\":1600,\"sr_pass\":true,\"sc_over16\":0,\"sc_pass\":true,\"big\":0}}\n",
                blake3::hash(text.as_bytes()).to_hex(),
                shot_version()
            );
        }
        std::fs::write(base.join("report.jsonl"), rows).unwrap();
        let run_items = |names: &[&str], prev: &[PathBuf], out: &str| {
            let out = dir.0.join(out);
            std::fs::create_dir_all(out.join("img")).unwrap();
            let cache = load_cache(prev, std::slice::from_ref(&base), None, &[]).unwrap();
            let results: Vec<Outcome> = names
                .iter()
                .enumerate()
                .map(|(id, n)| {
                    let path = format!("{n}.svg");
                    let item = Item { file: root.join(&path), path, features: String::new(), min_side: 0 };
                    one(id, &item, &out, &Resvg::new(&Fonts::None), &shot_version(), &cache, None)
                })
                .collect();
            write_outputs(&out, &results, &shot_version(), &cache, false, None).unwrap();
            let read = |f: &str| std::fs::read_to_string(out.join(f)).unwrap();
            let rows: Vec<Line> = read("report.jsonl").lines().map(|l| Line::parse(l).unwrap()).collect();
            (out.clone(), rows, read("summary.txt"), read("index.html"))
        };
        let row = |rows: &[Line], p: &str| {
            let r = rows.iter().find(|r| r.get_str("path") == Some(&format!("{p}.svg"))).unwrap();
            let n = ["big", "sc_over16", "big_r", "sr_over16", "rc_over16"].map(|k| r.get_int(k).unwrap_or(-1));
            (n, r.get_str("judge").unwrap_or("").to_string())
        };
        let has = |text: &str, wants: &[&str]| {
            for want in wants {
                assert!(text.contains(want), "{want}\n{text}");
            }
        };
        let white = |out: &Path, f: &str| image::read_png(&out.join("img").join(f)).unwrap().px[0] == 255;

        let (second, rows, summary, page) = run_items(&["same", "chrome", "resvg", "faint"], &[], "second");
        assert_eq!(rows[0].get_bool("partial"), Some(false));
        assert_eq!(row(&rows, "same"), ([0, 0, 0, 0, 0], "fine".into()));
        assert_eq!(row(&rows, "chrome"), ([16, 16, 0, 0, 16], "bad".into()));
        assert_eq!(row(&rows, "resvg"), ([0, 0, 16, 16, 16], "fine".into()));
        assert_eq!(row(&rows, "faint"), ([0, 100, 0, 0, 100], "see".into()));
        has(
            &summary,
            &[
                "：不合格\n  前の回：",
                "  不合格 1 件・撮影済みの絵と比べられなくなった 1 件\n",
                "人が見る 1 件・既知の差 0 件\n",
                "新しく線を超えた 2 件",
                "gone.svg：集まりにない",
            ],
        );
        has(&page, &["：不合格", "gone.svg：集まりにない", "差（Chrome の絵と。絵がなければ resvg と）"]);
        let at = [1, 3, 0].map(|id| page.find(&format!("img/{id}-s.png")).unwrap());
        assert!(at[0] < at[1] && at[1] < at[2], "不合格・人が見る・線の内の順");
        // 出力の絵は、描いた相手のもの。差の絵は、合否を決めた Chrome とのもの
        assert_eq!((white(&second, "1-a.png"), white(&second, "1-b.png")), (false, true));
        assert_eq!((white(&second, "2-a.png"), white(&second, "2-b.png")), (true, false));
        let diff = |id: u32| std::fs::read(second.join(format!("img/{id}-d.png"))).unwrap();
        assert!(diff(1) != diff(0) && diff(2) == diff(0));

        // 次の回：1 件は SVG を変え、1 件は集まりから外す。「前の回」にしかない数とも比べる
        std::fs::write(root.join("resvg.svg"), square("#010101")).unwrap();
        let (third, rows, summary, _) = run_items(&["same", "resvg", "faint"], std::slice::from_ref(&second), "third");
        assert_eq!((row(&rows, "same").1, row(&rows, "resvg").1), ("fine".into(), "fine".into()));
        let lost = [
            "比べられなくなった 3 件",
            "gone.svg：集まりにない",
            "chrome.svg：集まりにない",
            "resvg.svg：Chrome の絵を使えない：撮ったときと SVG の中身が違う（いま ",
        ];
        has(&summary, &lost);
        // さらに次の回も、忘れない。戻ってきた文書は、前の回になくても絵と比べる
        let (_, rows, summary, _) = run_items(&["same", "chrome", "resvg", "faint"], &[third], "fourth");
        assert_eq!(row(&rows, "chrome"), ([16, 16, 0, 0, 16], "bad".into()));
        has(&summary, &["比べられなくなった 2 件", lost[1], lost[3], "前の回の数がない"]);
        // 絵のない文書がなくなったら、次の回だけが知らせる（合否にしない）
        std::fs::write(root.join("new.svg"), square("#020202")).unwrap();
        let (sixth, _, summary, _) = run_items(&["same", "new"], std::slice::from_ref(&second), "sixth");
        has(&summary, &["new.svg（id 1）：写しにない"]);
        let (_, _, summary, _) = run_items(&["same"], &[sixth], "seventh");
        has(&summary, &["今回は比べていない（合否にしない。1 件）\n  new.svg：集まりにない\n"]);
        // 出力を前の回に渡せば、不合格の数も前の回と比べる
        let (_, _, summary, _) = run_items(&["same", "chrome"], &[second], "fifth");
        has(&summary, &["新しく線を超えた 0 件", "・前の回と同じ）：Chrome の絵と"]);
    }

    /// 引数からの通し：一部の回は「参考」と書き、写しか撮った絵のあるフォルダへは書かない。
    #[test]
    fn partial_runs_are_marked_and_copies_are_kept() {
        let dir = crate::launch::fake::Dir::new("args");
        let root = dir.0.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.svg"), square("#000")).unwrap();
        std::fs::write(root.join("index.jsonl"), "{\"path\":\"a.svg\",\"scope\":\"in\",\"features\":\"\"}\n").unwrap();
        let go = |out: &Path, more: &[&str]| {
            let (root, out) = (root.display().to_string(), out.display().to_string());
            let args: Vec<String> =
                ["--root", &root, "--out", &out].iter().chain(more).map(|a| a.to_string()).collect();
            run(&args)
        };
        let out = dir.0.join("out");
        go(&out, &[]).unwrap();
        let read = |f: &str| std::fs::read_to_string(out.join(f)).unwrap();
        assert!(read("summary.txt").contains("ADR-267 (2)）：参考"));
        let row = Line::parse(read("report.jsonl").trim()).unwrap();
        assert_eq!((row.get_bool("partial"), row.get_str("no_shot")), (Some(true), Some("写しにない")));
        // Chrome の絵が 1 枚もない写しでも、上書きしない
        assert!(!out.join("img/0-b.png").exists());
        assert!(go(&out, &["--cache", &out.display().to_string()]).unwrap_err().contains("と重なる"));
        assert!(out.join("report.jsonl").exists());
        assert!(go(&out.join("img"), &["--cache", &out.display().to_string()]).unwrap_err().contains("と重なる"));
        // 写しが、始めに消す `img` の中にあっても
        let inner = out.join("img/old");
        std::fs::create_dir(&inner).unwrap();
        std::fs::copy(out.join("report.jsonl"), inner.join("report.jsonl")).unwrap();
        assert!(go(&out, &["--cache", &inner.display().to_string()]).unwrap_err().contains("と重なる"));
        assert!(inner.join("report.jsonl").exists());
        // まだないフォルダと `..` で、照らしをすり抜けない
        let around = dir.0.join("new/../out");
        assert!(go(&around, &["--cache", &out.display().to_string()]).unwrap_err().contains("と重なる"));
        std::fs::remove_dir(dir.0.join("new")).unwrap();
        // 撮った絵のあるフォルダは、写しに渡し忘れても守る
        std::fs::write(out.join("img/0-b.png"), "x").unwrap();
        assert!(go(&out, &[]).unwrap_err().contains("新しい名前"));
        assert!(go(&around, &[]).unwrap_err().contains("新しい名前"));
        assert!(out.join("img/0-b.png").exists() && out.join("report.jsonl").exists());
    }

    /// 書体つきの回：出力に書体の印と、Chrome が使った書体を残す（撮り直せないので、写すたびに受け継ぐ）。
    #[test]
    fn runs_with_fonts_keep_what_chrome_used() {
        let dir = crate::launch::fake::Dir::new("text");
        let ws = workspace_root().join("tests/fonts/resvg");
        let gate = GateFonts::parse(&ws.display().to_string()).unwrap().unwrap();
        let (file, base, out) = (dir.0.join("a.svg"), dir.0.join("base"), dir.0.join("out"));
        std::fs::write(&file, square("#000")).unwrap();
        for d in [&base, &out] {
            std::fs::create_dir_all(d.join("img")).unwrap();
        }
        image::write_png(&base.join("img/0-b.png"), &corner(false)).unwrap();
        std::fs::write(
            base.join("report.jsonl"),
            format!(
                "{{\"id\":0,\"path\":\"a.svg\",\"scale\":1,\"input\":\"{}\",\"chrome\":\"{}\",\"fonts\":\"b8b0ff58fd2eb573\",\"chrome_fonts\":\"A,B\",\"chrome_other_fonts\":\"C\"}}\n",
                blake3::hash(square("#000").as_bytes()).to_hex(),
                shot_version()
            ),
        )
        .unwrap();
        let cache = load_cache(&[], &[base], Some(&gate), &[]).unwrap();
        let item = Item { path: "a.svg".into(), file, features: String::new(), min_side: 0 };
        let o = one(0, &item, &out, &gate.resvg, &shot_version(), &cache, Some(&gate));
        assert_eq!((o.judge(), o.big), (gate::Judge::Fine, Some(0)));
        write_outputs(&out, &[o], &shot_version(), &cache, false, Some(&gate)).unwrap();
        let next = load_cache(&[out], &[], Some(&gate), &[]).unwrap();
        let used = next["a.svg"][0].chrome_fonts.clone().unwrap();
        assert_eq!((used.given, used.other), (vec!["A".to_string(), "B".into()], vec!["C".to_string()]));
    }

    /// resvg だけが断る文書も、Chrome の絵があれば、その絵で決める（いまの集まりには 1 件もない）。
    #[test]
    fn documents_only_resvg_refuses_are_judged_by_the_shot() {
        let dir = crate::launch::fake::Dir::new("refused");
        std::fs::create_dir_all(dir.0.join("img")).unwrap();
        image::write_png(&dir.0.join("img/9-b.png"), &corner(true)).unwrap();
        let version = shot_version();
        let copy = Cached {
            dir: dir.0.clone(),
            id: 9,
            scale: 1,
            input: "x".into(),
            chrome: Some(version.clone()),
            ..Cached::default()
        };
        let judge = |input: &str, c: &Rgba| {
            let copies = std::slice::from_ref(&copy);
            let pictures = Pictures { img: dir.0.join("img"), id: 1, copies, input, version: &version };
            let mut o = Outcome { scale: 1, ..Outcome::default() };
            pictures.without_resvg(&mut o, c, "わけ");
            (o.judge(), o.big, o.error)
        };
        let error = "resvg だけが断る：わけ".to_string();
        assert_eq!(judge("x", &corner(true)), (gate::Judge::Fine, Some(0), error));
        assert!(matches!(judge("x", &corner(false)), (gate::Judge::Bad(_), Some(16), _)));
        assert!(matches!(judge("y", &corner(true)), (gate::Judge::See(_), None, _)));
        for kind in ["s", "b", "d"] {
            assert!(dir.0.join(format!("img/1-{kind}.png")).exists(), "{kind}");
        }
    }

    /// 基準の違う写しは、写しの絵（sumie・resvg・Chrome）から今の基準で測り直す。8/255 を超える画素 3%・16/255 を超える
    /// 画素 0% の絵は、図形と単色の基準で外れ、filter の基準で通る。
    #[test]
    fn cached_verdicts_are_measured_again() {
        let dir = std::env::temp_dir().join(format!("sumie-compare-cache-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("img")).unwrap();
        let (w, h) = (10u32, 10u32);
        let s = Rgba { w, h, px: vec![255; (w * h * 4) as usize] };
        let mut b = s.clone();
        // 3 画素（3%）を 12 だけ違える
        for i in 0..3 {
            b.px[i * 4] = 243;
        }
        for (k, img) in [("s", &s), ("a", &b), ("b", &b)] {
            image::write_png(&dir.join("img").join(format!("7-{k}.png")), img).unwrap();
        }
        let c = Cached {
            dir: dir.clone(),
            id: 7,
            sr_pass: Some(false),
            sc_pass: Some(false),
            basis: cached_basis(None),
            ..Cached::default()
        };
        assert_eq!(c.verdict(Basis::Shape), Some((Some(false), Some(false))), "同じ基準は写しの合否のまま");
        assert_eq!(c.verdict(Basis::Filter), Some((Some(true), Some(true))), "filter の基準で測り直す");
        assert_eq!(c.verdict(Basis::Image), Some((None, Some(true))), "画像の基準は resvg と比べない");
        // 合否のある相手の絵が読めなければ測り直せない（黙って合否を落とさない）
        std::fs::remove_file(dir.join("img").join("7-b.png")).unwrap();
        assert_eq!(c.verdict(Basis::Filter), None);
        assert_eq!(Cached { sc_pass: None, ..c.clone() }.verdict(Basis::Filter), Some((Some(true), None)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// resvg が断ったもの：sumie が倍率 k（> 1）でだけ断れば sumie だけの断り、倍率 1 で断れば両方が断る。
    #[test]
    fn refusals_after_resvg() {
        assert_eq!(refusal_after_resvg(4), Refusal::SumieOnly);
        assert_eq!(refusal_after_resvg(1), Refusal::Both);
    }

    /// resvg が読む段で断った文書の倍率は sumie の倍率 1 の画素の大きさから決める（ADR-205 (2)）。試しの SVG（下限 0）は倍率 1。
    #[test]
    fn refused_documents_scale_from_sumie_sizes() {
        assert_eq!(refused_scale((20.4, 10.0), (20, 10), 200), (10, true));
        assert_eq!(refused_scale((40.0, 30.0), (40, 30), 200), (5, false));
        assert_eq!(refused_scale((20.4, 10.0), (20, 10), 0), (1, true));
        assert_eq!(refused_scale((640.0, 480.0), (640, 480), 200), (1, false));
    }
}
