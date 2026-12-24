//! `compare-sumie`：sumie の描いたものを resvg・Chrome と比べ、NFR-11（一致）の合否を出す（M2 から。ADR-15・ADR-35 (1)・
//! ADR-56 (1)・ADR-61・ADR-89 (2)・ADR-101 (2)・ADR-102・ADR-103・ADR-199・ADR-205 (1)(2)）。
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
//!   大きさで同じ式で決める（ADR-205 (2)）。resvg と Chrome の絵は `--cache` のフォルダ（`compare` か `compare-sumie` の出力。
//!   `report.jsonl` と `img/<id>-a.png`・`-b.png`）に同じ道・同じ入力のダイジェスト・同じ倍率のものがあれば使う。Chrome の絵は
//!   同じ版のものだけ（版を書いていない古い写しは使い、数を書く）。フォルダがなければ誤り
//! - 基準（中身で群を分ける。試しの SVG は印を持たないので）：画像を含むもの（sumie が画像のデコーダを使ったもの）は
//!   Chrome とだけ 16/255・1%（ADR-113 (6)）、filter を含むもの（字面の印 `corpus::features` の `filter`。使わない filter の
//!   定義だけでも入る）とグラデーションを含むもの（同じく `gradient`）は 16/255・1%（ADR-35 (1)・ADR-199 (3)・ADR-205 (1)・
//!   ADR-206 (5)）、ほかは図形と単色の基準（8/255 を超える画素が 2% 以下・平らな所の差 2/255 以下。ADR-15・ADR-56 (1)）
//! - 測るもの：sumie と resvg・sumie と Chrome・resvg と Chrome の差（`compare::measure`）と、sumie と Chrome の「大きな差の
//!   画素」（差が 128/255 以上で、相手の近傍 3 × 3 にも 64/255 以内の画素がないもの。縁のずれでなく要素の抜けや余分。ADR-103）
//! - 不具合の候補（理由を求める。ADR-199 (1)）：sumie だけが断るもの・大きさが resvg と違うもの（Chrome と測れないので既知の
//!   差にできない）・大きな差の画素があるもの（ADR-103）、画像を含まないもので resvg と Chrome は基準の内なのに sumie が両方
//!   から外れるもの（ADR-101 (2)）、画像も filter も含まないもので Chrome と平らな所で違うもの（resvg と通っても。ADR-103。
//!   グラデーションだけを含むものにも当て、filter を含むものには当てない：ADR-205 (1)・ADR-206 (5)）、画像を含むもので Chrome と
//!   16/255・1% で外れるもの
//! - NFR-11 の合否（ADR-199 (1)）：Chrome を撮れたもののうち、sumie と Chrome が通る数 ≥ resvg と Chrome が通る数、不具合の
//!   候補がすべて既知の差（[`KNOWN`]。ADR に方式の差の理由を書き、認めたときの差の上限の内）、前の回（`--cache` の
//!   compare-sumie の出力）に Chrome と通ったものが外れず、集まりの内だったものを外さない（外す・sumie だけが断る・大きさが
//!   違う。sumie が新しく断って「両方が断る」になったものも）なら合格。Chrome を撮れないものがあるか、`--cache` がないか、
//!   写しに合否がない（`compare` の出力だけ）か一部の回（`partial`）の写しだけか、写しの絵がなくて前の回の合否を今の基準で
//!   測り直せないものがあれば「不確か」、`--root`・`--filter`・`--limit`・`--all` で一部か別の集まりを流したときと既定でない
//!   `--min-side` のときは「参考」
//! - 書体：`--fonts` を渡すと、その書体を sumie・resvg・Chrome に渡す（[`crate::gate_fonts`]。既定の `none` は、文字のある
//!   文書を外す今までの関門）。書体の印を `report.jsonl` の `fonts` に書き、写しは印の同じものだけを使う（絵も、前の回の
//!   合否も）
//! - 出力：`<out>/report.jsonl`（`basis` は当てた基準、`*_pass` はその基準の合否）・`<out>/summary.txt`・`<out>/index.html`
//!   （外れの大きい順。絵は `<out>/img/`）。`--out` は `--cache` のフォルダと同じにできない（初めに絵を消すので）

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sumie_testkit::jsonl::Line;

use crate::compare::{DEFAULT_MIN_SIDE, Metrics, measure};
use crate::corpus::{arg, workspace_root};
use crate::gate_fonts::{GateFonts, SumieInput, Used};
use crate::image::{self, Rgba};
use crate::oracle::{Chrome, Fonts, Resvg, faces_used};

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

/// 既知の差：道・理由（ADR）・認めたときの差の上限（sumie と Chrome、sumie と resvg の 8/255 を超える画素の割合、Chrome との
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

/// 既知の差（ADR-101 (5)・ADR-103）。ここにない不具合の候補が 1 つでもあれば、NFR-11 の合否は不合格。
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

/// カラーの絵文字（v1 の外）。
const EMOJI: &str = "FR-TX-13・ADR-14 (5)：カラーの絵文字（sbix・CBDT・COLR・SVG の表）は v1 の外で、描かずに警告する（Chrome は書体の色の表で描くか、渡していないシステムの絵文字の書体で描く）";
/// インド系の並べ替え（v1 の外）。
const INDIC: &str = "FR-TX-13・ADR-14 (5)：インド系の文字の並べ替えと結合は v1 の外（字を並べ替えずに置いて警告する）";
/// 既定の文字の大きさ。
const FONT_SIZE: &str = "ADR-66 (2)：既定の文字の大きさは、sumie と resvg が 12、Chrome が 16（根からの `em`・`%`・言葉の大きさと、大きさを書かない文字。resvg/tests/text/font/simple-case は、Chrome も sumie も読まない `font` 属性で書いてあり、既定の大きさになる）";
/// `ex` の長さ。
const EX_UNIT: &str = "ADR-74 (1)・ADR-219 (10)：`ex` は em の半分（Chrome は書体の x の高さから測る）";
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
    /// Chrome が撮れなかった理由（sumie と resvg の差は測る）
    chrome_error: String,
    /// sumie と resvg の大きさが違う（外れに数える）
    size_mismatch: String,
    /// Chrome を撮った回数（やり直し）と、CSS の大きさが整数でないか（Chrome が引き伸ばす。`compare` と同じ）
    chrome_attempts: u32,
    fractional: bool,
    /// Chrome の絵を版の分からない写しから使った
    legacy_chrome: bool,
    /// 使った Chrome の絵の版（写しの版か、今撮った版。版の分からない写しは None：次の回にも版の分からない写しとして数える）
    chrome_used: Option<String>,
    sr: Option<Metrics>,
    sc: Option<Metrics>,
    rc: Option<Metrics>,
    /// sumie が画像を読んで描いた（Chrome とだけ比べ、基準は 16/255・1%。resvg と Chrome が通る数と sumie と resvg の数から
    /// 外す：Kura の設定の resvg は画像を描かない。ADR-113 (6)・ADR-172）
    images: bool,
    /// filter を含む（字面の印：`corpus::features`。基準は 16/255・1%、平らな所の差を候補にしない。ADR-35 (1)・
    /// ADR-205 (1)）
    filter: bool,
    /// グラデーションを含む（字面の印：`corpus::features`。filter を含まなければ基準は 16/255・1%、平らな所の差は候補のまま。
    /// ADR-35 (1)・ADR-199 (3)・ADR-206 (5)）
    gradient: bool,
    /// sumie と Chrome の大きな差の画素の数（大きさが違えば None）
    big: Option<u64>,
    scale: u32,
    /// 描いた入力の BLAKE3（この出力を次の回の `--cache` に使えるように）
    input: String,
    /// 書体を渡す関門（`--fonts`）で、文字に使った書体：resvg（PostScript の名前。名前の順）と Chrome
    resvg_fonts: Vec<String>,
    chrome_fonts: Option<Used>,
}

/// 基準（図形と単色。ADR-56 (1)・ADR-61）。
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

/// 当てる基準（ADR-199 (1)(3)・ADR-205 (1)）。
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

    /// 今回の集まりの外（外した・sumie だけが断った・両方が断った・大きさが resvg と違う）。前の回に集まりの内だったものが
    /// これになれば後戻り（ADR-199 (1)(c)。「両方が断る」も sumie が新しく断ったものなので数える）。
    fn out_of_set(&self) -> bool {
        !self.excluded.is_empty()
            || matches!(self.refusal, Refusal::SumieOnly | Refusal::Both)
            || !self.size_mismatch.is_empty()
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

    /// 不具合の候補の理由（候補でなければ空）。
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

    /// 既知の差の理由（上限の内のときだけ）。
    fn known(&self) -> Option<&'static str> {
        let k = KNOWN.iter().find(|k| k.path == self.path)?;
        let sc = self.sc.as_ref()?;
        let sr_ok = self.sr.as_ref().is_none_or(|m| ratio8(m) <= k.sr_max);
        (ratio8(sc) <= k.sc_max && sr_ok && sc.flat_max <= k.flat_max && self.big.unwrap_or(0) <= k.big_max)
            .then_some(k.reason)
    }
}

/// sumie と Chrome の大きな差の画素の数：差（4 つの値の差の最大）が 128 以上で、相手の近傍 3 × 3 にも差 64 以内の画素が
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

/// `compare` か `compare-sumie` の出力の絵の 1 つ（フォルダ・id・倍率・入力のダイジェスト・Chrome の版・前の合否と、その
/// 合否の基準。基準を書いていない古い写しの合否は、画像を含むものも図形と単色の基準で書いた：ADR-199 (5)）。
#[derive(Debug, Clone)]
struct Cached {
    dir: PathBuf,
    id: u64,
    scale: u64,
    input: String,
    chrome: Option<String>,
    sr_pass: Option<bool>,
    sc_pass: Option<bool>,
    /// 写しの合否の基準（鍵のない古い写しは図形と単色。鍵があって知らない名前なら None で、いつも測り直す）
    basis: Option<Basis>,
    /// 一部か別の集まりを流した回（「参考」）の写し。前の回との比べには使うが、これだけでは「不確か」を抜けない
    partial: bool,
    /// Chrome が使った書体（書体を渡す関門の写しだけ）
    chrome_fonts: Option<Used>,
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

/// `partial` の鍵を書く前の写しが一部の回（「参考」）か：`summary.txt` の合否の見出しに「参考」があれば一部の回。見出しが
/// 読めなければ一部の回とみなす（全体の回と取り違えて「不確か」を抜けない。D2c の 2 回目のレビューの重大）。
fn legacy_partial(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join("summary.txt")) else { return true };
    text.lines().find(|l| l.starts_with("## ") && l.contains("の合否")).is_none_or(|l| l.contains("参考"))
}

/// 写しの `basis` の鍵：鍵のない古い写しの合否は図形と単色の基準で書いた（ADR-199 (5)）。鍵があって知らない名前なら None
/// （ほかの基準の合否と取り違えず、いつも写しの絵から測り直す。D2c の 3 回目のレビュー）。
fn cached_basis(name: Option<&str>) -> Option<Basis> {
    match name {
        None => Some(Basis::Shape),
        Some(n) => Basis::parse(n),
    }
}

/// 写しに、全体の回（「参考」でない回）の合否が 1 つでもあるか（なければ前の回との比べが空のまま「不確か」を抜けうる。
/// ADR-199 (5)）。
fn has_full_cache(cache: &BTreeMap<String, Vec<Cached>>) -> bool {
    cache.values().flatten().any(|c| c.has_verdict() && !c.partial)
}

/// NFR-11 の合否の言葉（ADR-199 (1)）：一部の回は「参考」、Chrome を撮れないもの・全体の回の写しがない・前の回の合否を
/// 測り直せないものがあれば「不確か」、ほかは (a)〜(c) を満たせば「合格」。
fn gate_verdict(partial: bool, no_chrome: usize, full_cache: bool, unmeasured: usize, ok: bool) -> &'static str {
    if partial {
        "参考（一部か別の集まりを流した）"
    } else if no_chrome > 0 {
        "不確か（Chrome を撮れないものがある）"
    } else if !full_cache {
        "不確か（前の回の写しがないか合否がないか、一部の回の写しだけ：--cache で前の回の compare-sumie の出力を渡す）"
    } else if unmeasured > 0 {
        "不確か（前の回の写しの合否を今の基準で測り直せないものがある：写しの絵がない）"
    } else if ok {
        "合格"
    } else {
        "不合格"
    }
}

/// resvg が読む段で断った文書を sumie も断ったときの数え方：倍率 1 で描けて倍率 k（> 1）で断れば sumie だけの断り、倍率 1 で
/// 断れば両方が断る（ADR-205 (2)・ADR-206 (5)）。
fn refusal_after_resvg(scale: u32) -> Refusal {
    if scale > 1 { Refusal::SumieOnly } else { Refusal::Both }
}

/// 写しの在りか（道 → 写しの並び。フォルダの順）。書体の印（渡さなければ None）が違う写しは読まない。フォルダか
/// `report.jsonl` がなければ誤り。
fn load_cache(dirs: &[PathBuf], fonts: Option<&str>) -> Result<BTreeMap<String, Vec<Cached>>, String> {
    let mut out: BTreeMap<String, Vec<Cached>> = BTreeMap::new();
    for d in dirs {
        let report = d.join("report.jsonl");
        let text = std::fs::read_to_string(&report).map_err(|e| format!("--cache：{}：{e}", report.display()))?;
        let legacy = legacy_partial(d);
        for l in text.lines() {
            let Ok(line) = Line::parse(l) else { continue };
            let (Some(p), Some(id), Some(k), Some(input)) =
                (line.get_str("path"), line.get_int("id"), line.get_int("scale"), line.get_str("input"))
            else {
                continue;
            };
            if input.is_empty() || line.get_str("fonts") != fonts {
                continue;
            }
            out.entry(p.to_string()).or_default().push(Cached {
                dir: d.clone(),
                id: id as u64,
                scale: k as u64,
                input: input.to_string(),
                chrome: line.get_str("chrome").map(str::to_string),
                sr_pass: line.get_bool("sr_pass"),
                sc_pass: line.get_bool("sc_pass"),
                basis: cached_basis(line.get_str("basis")),
                partial: line.get_bool("partial").unwrap_or(legacy),
                chrome_fonts: line.get_str("chrome_fonts").map(|given| Used {
                    given: font_names(given),
                    other: line.get_str("chrome_other_fonts").map(font_names).unwrap_or_default(),
                }),
            });
        }
    }
    Ok(out)
}

/// `data:` で SVG を埋め込んでいるか（外側に文字がなくても、埋め込みの文字に書体が要る。[`GateFonts::shoot`] が印を付ける）。
fn embeds_svg(svg: &[u8]) -> bool {
    const HEAD: &[u8] = b"data:image/svg";
    svg.windows(HEAD.len()).any(|w| w.eq_ignore_ascii_case(HEAD))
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

/// resvg が読む段で断った文書の倍率と、Chrome に渡す CSS の大きさ（ADR-205 (2)）：倍率は sumie の倍率 1 の画素の大きさ `px`
/// から、ほかと同じ式で決め、CSS の大きさは小数の大きさ × 倍率（resvg が描くものと同じく、Chrome は CSS の大きさで描いて
/// 画素の大きさに引き伸ばす）。大きさが整数でないかも返す。
fn refused_scale(size: (f64, f64), px: (u32, u32), min_side: u32) -> (u32, (f32, f32), bool) {
    let k = crate::compare::scale_for(px.0, px.1, min_side);
    let css = ((size.0 * f64::from(k)) as f32, (size.1 * f64::from(k)) as f32);
    (k, css, size.0.fract() != 0.0 || size.1.fract() != 0.0)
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
    let cache = load_cache(&cache_dirs, fonts.map(|f| f.mark.as_str()))?;
    // 出力のフォルダは初めに絵を消すので、写しのフォルダと同じにしない
    if let Ok(out) = out_dir.canonicalize()
        && cache_dirs.iter().any(|d| d.canonicalize().is_ok_and(|d| d == out))
    {
        return Err(format!(
            "--out（{}）が --cache のフォルダと同じ（初めに絵を消すので写しを失う）",
            out_dir.display()
        ));
    }
    let (items, partial) = load_items(&ws, args, min_side)?;
    for f in ["report.jsonl", "summary.txt", "index.html"] {
        let _ = std::fs::remove_file(out_dir.join(f));
    }
    let _ = std::fs::remove_dir_all(out_dir.join("img"));
    std::fs::create_dir_all(out_dir.join("img")).map_err(|e| e.to_string())?;
    let chrome = Chrome::find()?;
    let no_fonts = Resvg::new(&Fonts::None);
    let resvg = fonts.map_or(&no_fonts, |f| &f.resvg);
    eprintln!("{} 件（絵の写し {} 件）を {jobs} 並びで比べる（{}）", items.len(), cache.len(), chrome.version);
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Outcome>> = Mutex::new(Vec::new());
    std::thread::scope(|s| -> Result<(), String> {
        for t in 0..jobs {
            let (items, next, results, resvg, chrome, out_dir, cache) =
                (&items, &next, &results, resvg, &chrome, &out_dir, &cache);
            let spawned = std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, move || {
                let work = out_dir.join(format!("work-{t}"));
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(k) else { break };
                    let o = one(k, item, out_dir, &work, resvg, chrome, cache, fonts);
                    if k % 100 == 0 {
                        eprintln!("{k}/{}", items.len());
                    }
                    results.lock().unwrap_or_else(|e| e.into_inner()).push(o);
                }
                let _ = std::fs::remove_dir_all(&work);
            });
            spawned.map_err(|e| format!("働き手を作れない：{e}"))?;
        }
        Ok(())
    })?;
    let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
    results.sort_by_key(|o| o.id);
    write_outputs(&out_dir, &results, &chrome.version, &cache, partial, fonts)?;
    println!("{} に report.jsonl・summary.txt・index.html を書いた", out_dir.display());
    if let Ok(text) = std::fs::read_to_string(out_dir.join("summary.txt"))
        && let Some(i) = text.find("## NFR-11 の合否")
    {
        println!("{}", text[i..].lines().take(5).collect::<Vec<_>>().join("\n"));
    }
    Ok(())
}

/// 写しの Chrome の絵（同じ版か、版を書いていない古い写し）。
fn cached_chrome(c: &Cached, version: &str) -> Option<(Rgba, bool)> {
    let legacy = match &c.chrome {
        Some(v) if v != version => return None,
        Some(_) => false,
        None => true,
    };
    let b = image::read_png(&c.dir.join("img").join(format!("{}-b.png", c.id))).ok()?;
    Some((b, legacy))
}

fn one(
    id: usize,
    item: &Item,
    out_dir: &Path,
    work: &Path,
    resvg: &Resvg,
    chrome: &Chrome,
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
    o.filter = features.contains(&"filter");
    o.gradient = features.contains(&"gradient");
    let with = match fonts {
        Some(f) => f.sumie(),
        None => SumieInput::no_fonts(),
    };
    let img = out_dir.join("img");
    let shot = |o: &mut Outcome, w: u32, h: u32, css: (f32, f32), k: u32| -> Option<Rgba> {
        let cached = cache
            .get(&item.path)
            .and_then(|v| v.iter().find(|c| c.scale == u64::from(k) && c.input == digest))
            .and_then(|c| cached_chrome(c, &chrome.version).map(|(b, legacy)| (b, legacy, c.chrome_fonts.clone())))
            .filter(|(b, ..)| b.w == w && b.h == h);
        if let Some((b, legacy, used)) = cached {
            o.legacy_chrome = legacy;
            o.chrome_fonts = used;
            o.chrome_used = (!legacy).then(|| chrome.version.clone());
            return Some(b);
        }
        let drawn = match fonts.filter(|_| features.contains(&"text") || embeds_svg(&svg)) {
            Some(f) => f.shoot(chrome, &svg, (w, h), css, work).map(|(b, attempts, used)| {
                o.chrome_fonts = Some(used);
                (b, attempts)
            }),
            None => chrome.render(&item.file, w, h, css, work),
        };
        match drawn {
            Ok((b, attempts)) => {
                o.chrome_attempts = attempts;
                o.chrome_used = Some(chrome.version.clone());
                Some(b)
            }
            Err(e) => {
                o.chrome_error = format!("chrome：{e}");
                None
            }
        }
    };
    let (k, css) = match resvg.tree(&svg) {
        Ok(t) => {
            let (w, h) = Resvg::size(&t);
            let k = crate::compare::scale_for(w, h, item.min_side);
            let (cw, ch) = Resvg::css_size(&t);
            o.fractional = cw.fract() != 0.0 || ch.fract() != 0.0;
            if fonts.is_some() {
                o.resvg_fonts = faces_used(&t).into_iter().map(|(_, post_script)| post_script).collect();
                o.resvg_fonts.sort();
            }
            (k, (cw * k as f32, ch * k as f32))
        }
        Err(e) => {
            // resvg が断った：sumie が描けば Chrome と比べる。倍率は sumie の倍率 1 の大きさから、ほかと同じ式で決める
            // （ADR-205 (2)。試しの SVG は倍率 1 のまま）。倍率 1 で描けて倍率 k で断れば sumie だけの断り
            let drawn = match render_sumie_with(&svg, 1, &with) {
                Drawn::Image(c1, imgs) => {
                    let size = sumie_size(&svg, &with).unwrap_or((f64::from(c1.w), f64::from(c1.h)));
                    let (k, css, fractional) = refused_scale(size, (c1.w, c1.h), item.min_side);
                    o.scale = k;
                    o.fractional = fractional;
                    (if k == 1 { Drawn::Image(c1, imgs) } else { render_sumie_with(&svg, k, &with) }, css)
                }
                other => (other, (0.0, 0.0)),
            };
            match drawn {
                (Drawn::Refused(s), _) => {
                    o.refusal = refusal_after_resvg(o.scale);
                    o.error = if o.refusal == Refusal::SumieOnly {
                        format!("resvg が断り、sumie は倍率 1 で描くが倍率 {} で断る：resvg：{e}・{s}", o.scale)
                    } else {
                        format!("両方が断る：resvg：{e}・{s}")
                    };
                }
                (Drawn::Image(c, imgs), css) => {
                    o.images = imgs;
                    o.refusal = Refusal::ResvgOnly;
                    o.error = format!("resvg だけが断る：{e}");
                    let _ = image::write_png(&img.join(format!("{id}-s.png")), &c);
                    let k = o.scale;
                    if let Some(b) = shot(&mut o, c.w, c.h, css, k) {
                        let _ = image::write_png(&img.join(format!("{id}-b.png")), &b);
                        o.sc = measure(&c, &b).map(|x| x.0);
                        o.big = big_diffs(&c, &b);
                    }
                }
                (Drawn::Excluded(reason), _) => o.excluded = reason,
            }
            return o;
        }
    };
    o.scale = k;
    // sumie だけが断っても resvg と Chrome は撮る（resvg と Chrome の差を測って候補を決める。単位 4 の 4 回目のレビュー）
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
    let cached = cache.get(&item.path).and_then(|v| v.iter().find(|c| c.scale == u64::from(k) && c.input == digest));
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
                o.refusal = Refusal::ResvgOnly;
                o.error = format!("resvg だけが断る：{e}");
                let _ = image::write_png(&img.join(format!("{id}-s.png")), &c);
                if let Some(b) = shot(&mut o, c.w, c.h, css, k) {
                    let _ = image::write_png(&img.join(format!("{id}-b.png")), &b);
                    o.sc = measure(&c, &b).map(|x| x.0);
                    o.big = big_diffs(&c, &b);
                }
                return o;
            }
        },
    };
    let b = shot(&mut o, a.w, a.h, css, k);
    let _ = image::write_png(&img.join(format!("{id}-a.png")), &a);
    if let Some(b) = &b {
        let _ = image::write_png(&img.join(format!("{id}-b.png")), b);
        o.rc = measure(&a, b).map(|x| x.0);
    }
    let Some(c) = c else { return o };
    let _ = image::write_png(&img.join(format!("{id}-s.png")), &c);
    match measure(&c, &a) {
        Some((m, d)) => {
            let _ = image::write_png(&img.join(format!("{id}-d.png")), &d);
            o.sr = Some(m);
        }
        None => o.size_mismatch = format!("大きさが違う（sumie {}×{}・resvg {}×{}）", c.w, c.h, a.w, a.h),
    }
    if let Some(b) = &b {
        o.sc = measure(&c, b).map(|x| x.0);
        o.big = big_diffs(&c, b);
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
        // 使った Chrome の絵の版（版の分からない写しを使ったものは書かない：次の回も版の分からない写しとして数える）
        if let Some(v) = o.chrome_used.as_deref() {
            l = l.str("chrome", v);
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
        l = l
            .str("excluded", o.excluded.as_str())
            .str("error", o.error.as_str())
            .str("size_mismatch", o.size_mismatch.as_str())
            .str("chrome_error", o.chrome_error.as_str())
            .bool("images", o.images)
            .bool("partial", partial)
            .int("chrome_attempts", u64::from(o.chrome_attempts))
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
        "\n## sumie と resvg（図形と単色の基準：8/255 を超える画素が 2% 以下・平らな所の差 2/255 以下。グラデーション・filter を含むものは 16/255 を超える画素が 1% 以下）"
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
    let no_chrome: Vec<&&&Outcome> =
        chrome_set.iter().filter(|o| o.refusal != Refusal::SumieOnly && !o.chrome_error.is_empty()).collect();
    let with_chrome: Vec<&&&Outcome> =
        chrome_set.iter().filter(|o| o.refusal == Refusal::SumieOnly || o.chrome_error.is_empty()).collect();
    let pass_c = with_chrome.iter().filter(|o| o.sc_pass()).count();
    let rc_pass = with_chrome.iter().filter(|o| o.rc_pass()).count();
    let retried = with_chrome.iter().filter(|o| o.chrome_attempts > 1).count();
    let fractional = with_chrome.iter().filter(|o| o.fractional).count();
    let legacy = with_chrome.iter().filter(|o| o.legacy_chrome).count();
    let _ = writeln!(s, "\n## Chrome との差（{} 件。sumie だけが断るものは外れ）", with_chrome.len());
    let _ = writeln!(s, "sumie と Chrome が同じ基準で通る {pass_c}・resvg と Chrome が通る {rc_pass}");
    let _ = writeln!(
        s,
        "Chrome を撮れなかった {} 件・やり直して撮れた {retried} 件・大きさが整数でない（Chrome が引き伸ばす）{fractional} 件・版の分からない写しを使った {legacy} 件",
        no_chrome.len()
    );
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
    // 不具合の候補
    let cand: Vec<(&&&Outcome, Vec<&'static str>)> =
        with_chrome.iter().map(|o| (*o, o.candidate())).filter(|(_, w)| !w.is_empty()).collect();
    let unknown: Vec<&(&&&Outcome, Vec<&'static str>)> = cand.iter().filter(|(o, _)| o.known().is_none()).collect();
    let _ = writeln!(
        s,
        "\n## 不具合の候補（sumie だけが断る・大きさが resvg と違う・Chrome と大きな差の画素がある・resvg と Chrome は近いのに sumie が両方から外れる・画像も filter も含まないもので Chrome と平らな所で違う・画像を含むもので Chrome と 16/255・1% で外れる）：{} 件（既知の差 {}・理由のないもの {}）",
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
    // KNOWN に挙げたのに候補でなくなったもの（直ったか、集まりから外れた。一覧を見直す）
    let stale: Vec<&str> = KNOWN.iter().map(|k| k.path).filter(|p| !cand.iter().any(|(o, _)| o.path == *p)).collect();
    if !stale.is_empty() && !partial {
        let _ = writeln!(s, "既知の差に挙げたが候補でないもの（一覧を見直す）：");
        for p in &stale {
            let _ = writeln!(s, "  {p}");
        }
    }
    // 前の回との件ごとの比べ（Chrome と通ったものが外れれば不合格。resvg とだけ外れたものは並べるだけ）。同じ入力と倍率の
    // 写しだけを照らす（単位 4 の 4 回目のレビュー）
    let prev = |o: &Outcome| {
        cache
            .get(&o.path)
            .and_then(|v| v.iter().find(|c| c.has_verdict() && c.input == o.input && c.scale == u64::from(o.scale)))
    };
    // 前の回に集まりの内（合否のある写し）だったのに、今回は外したか sumie だけが断った・大きさが違うもの（新しい NotYet の
    // 広がりや断りを見逃さない。入力が同じものだけ。単位 4 の 4 回目のレビュー）
    let was_in =
        |o: &Outcome| cache.get(&o.path).is_some_and(|v| v.iter().any(|c| c.has_verdict() && c.input == o.input));
    let set_lost: Vec<&Outcome> = results.iter().filter(|o| o.out_of_set() && was_in(o)).collect();
    // 前の回の合否は今の基準で（写しの基準が違えば写しの絵から測り直す。ADR-199 (5)）。測り直せない（写しの絵がない）ものが
    // あれば「不確か」（後戻りを黙って見逃さない）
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
        "\n## 前の回との比べ（写しに合否のある {compared_prev} 件。今の基準で測り直せなかった {unmeasured} 件）"
    );
    let _ = writeln!(
        s,
        "Chrome と通っていて外れたもの：{} 件・resvg と通っていて外れたもの：{} 件",
        sc_lost.len(),
        sr_lost.len()
    );
    for o in &sc_lost {
        let _ = writeln!(s, "  Chrome：{}（id {}）", o.path, o.id);
    }
    for o in &sr_lost {
        let _ = writeln!(s, "  resvg：{}（id {}）", o.path, o.id);
    }
    let _ = writeln!(s, "前の回に集まりの内だったのに外したか断ったもの：{} 件", set_lost.len());
    for o in &set_lost {
        let why = if !o.excluded.is_empty() {
            o.excluded.as_str()
        } else if !o.error.is_empty() {
            o.error.as_str()
        } else {
            o.size_mismatch.as_str()
        };
        let _ = writeln!(s, "  {}（id {}）：{why}", o.path, o.id);
    }
    let ok_count = pass_c >= rc_pass;
    let ok_known = unknown.is_empty();
    let ok_prev = sc_lost.is_empty() && set_lost.is_empty();
    let verdict =
        gate_verdict(partial, no_chrome.len(), has_full_cache(cache), unmeasured, ok_count && ok_known && ok_prev);
    let yes = |b: bool| if b { "満たす" } else { "満たさない" };
    let _ = writeln!(
        s,
        "\n## NFR-11 の合否（ADR-199 (1)）：{verdict}\n  sumie と Chrome が通る数 {pass_c} ≥ resvg と Chrome が通る数 {rc_pass}：{}\n  理由のない不具合の候補 0 件（{} 件）：{}\n  前の回に Chrome と通ったもの・集まりの内だったものが外れない（{} 件・{} 件）：{}\n  Chrome を撮れないもの 0 件（{} 件）：{}",
        yes(ok_count),
        unknown.len(),
        yes(ok_known),
        sc_lost.len(),
        set_lost.len(),
        yes(ok_prev),
        no_chrome.len(),
        yes(no_chrome.is_empty())
    );
    for (title, list) in [
        ("sumie だけが断る（外れ）", &sumie_only),
        ("両方が断る（集まりの外）", &both),
        ("resvg だけが断る（sumie は描き、Chrome と比べた）", &resvg_only),
    ] {
        if !list.is_empty() {
            let _ = writeln!(s, "\n## {title}");
            for o in list.iter() {
                let _ = writeln!(s, "  {}：{}", o.path, o.error);
            }
        }
    }
    if !no_chrome.is_empty() {
        let _ = writeln!(s, "\n## Chrome を撮れなかった");
        for o in &no_chrome {
            let _ = writeln!(s, "  {}：{}", o.path, o.chrome_error);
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

    // 外れの大きい順の一覧（大きさが違うもの・sumie だけが断るものを先に）
    let key = |o: &Outcome| -> f64 {
        if !o.size_mismatch.is_empty() || o.refusal == Refusal::SumieOnly {
            2.0
        } else {
            o.sr.as_ref().or(o.sc.as_ref()).map_or(0.0, ratio8)
        }
    };
    let mut order: Vec<&&Outcome> = set.iter().collect();
    order.sort_by(|a, b| key(b).total_cmp(&key(a)));
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>sumie と resvg・Chrome</title><style>body{font-family:sans-serif}\
         img{max-width:220px;image-rendering:pixelated;background:repeating-conic-gradient(#ccc 0 25%,#fff 0 50%) 0 0/16px 16px}\
         td{vertical-align:top;padding:4px}</style><table><tr><th>道</th><th>sumie</th><th>resvg</th><th>Chrome</th><th>差（sumie と resvg）</th></tr>",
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
        let _ = write!(
            html,
            "<tr><td>{}<br>id {}・倍率 {}<br>{}<br>Chrome と {}・大きな差 {}</td>\
             <td><img src=img/{id}-s.png></td><td><img src=img/{id}-a.png></td><td><img src=img/{id}-b.png></td>\
             <td><img src=img/{id}-d.png></td></tr>",
            o.path.replace('<', "&lt;"),
            o.id,
            o.scale,
            note.replace('<', "&lt;"),
            if o.sc_pass() { "通る" } else { "外れる" },
            o.big.map_or("-".to_string(), |b| b.to_string()),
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
    fn embedded_svg_is_seen_without_text_outside() {
        assert!(embeds_svg(b"<image href='data:image/svg+xml;base64,AA=='/>"));
        assert!(embeds_svg(b"<image href='DATA:image/SVG+xml,%3Csvg/%3E'/>"));
        assert!(!embeds_svg(b"<image href='data:image/png;base64,AA=='/>"));
        assert!(!embeds_svg(b""));
    }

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
            id: 0,
            scale: 1,
            input: String::new(),
            chrome: None,
            sr_pass: Some(true),
            sc_pass: Some(false),
            basis: cached_basis(None),
            partial: false,
            chrome_fonts: None,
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
        // 全体の回の合否のある写しがなければ「不確か」（一部の回の写しだけ・合否のない写しだけも）
        let full = BTreeMap::from([("a.svg".to_string(), vec![c.clone()])]);
        assert!(has_full_cache(&full));
        let part = BTreeMap::from([("a.svg".to_string(), vec![Cached { partial: true, ..c.clone() }])]);
        assert!(!has_full_cache(&part));
        let bare = BTreeMap::from([("a.svg".to_string(), vec![Cached { sr_pass: None, sc_pass: None, ..c.clone() }])]);
        assert!(!has_full_cache(&bare));
        assert_eq!(Basis::parse("plain"), None);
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
            scale: 1,
            input: String::new(),
            chrome: None,
            sr_pass: Some(false),
            sc_pass: Some(false),
            basis: cached_basis(None),
            partial: false,
            chrome_fonts: None,
        };
        assert_eq!(c.verdict(Basis::Shape), Some((Some(false), Some(false))), "同じ基準は写しの合否のまま");
        assert_eq!(c.verdict(Basis::Filter), Some((Some(true), Some(true))), "filter の基準で測り直す");
        assert_eq!(c.verdict(Basis::Image), Some((None, Some(true))), "画像の基準は resvg と比べない");
        // 合否のある相手の絵が読めなければ測り直せない（黙って合否を落とさない）
        std::fs::remove_file(dir.join("img").join("7-b.png")).unwrap();
        assert_eq!(c.verdict(Basis::Filter), None);
        assert_eq!(Cached { sc_pass: None, ..c.clone() }.verdict(Basis::Filter), Some((Some(true), None)));
        // partial の鍵のない古い写し：summary.txt の合否の見出しに「参考」があるか、見出しが読めなければ一部の回
        assert!(legacy_partial(&dir), "summary.txt がない");
        let write = |t: &str| std::fs::write(dir.join("summary.txt"), t).unwrap();
        write("前置き\n\n## M2 の合否（ADR-101 (2)・ADR-103・ADR-104）：合格\n");
        assert!(!legacy_partial(&dir));
        write("## NFR-11 の合否（ADR-199 (1)）：参考（一部か別の集まりを流した）\n");
        assert!(legacy_partial(&dir));
        write("## NFR-11 の合否（ADR-199 (1)）：不確か（Chrome を撮れないものがある）\n");
        assert!(!legacy_partial(&dir));
        write("見出しのない要約\n");
        assert!(legacy_partial(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 合否の言葉と、前の回の集まりから外れたものの数え方（ADR-199 (1)・ADR-206 (5)）。
    #[test]
    fn gate_verdicts_and_lost_documents() {
        assert!(gate_verdict(true, 1, false, 1, true).starts_with("参考"));
        assert!(gate_verdict(false, 1, true, 0, true).starts_with("不確か（Chrome"));
        assert!(gate_verdict(false, 0, false, 0, true).starts_with("不確か（前の回の写し"));
        assert!(gate_verdict(false, 0, true, 1, true).starts_with("不確か（前の回の写しの合否"));
        assert_eq!(gate_verdict(false, 0, true, 0, true), "合格");
        assert_eq!(gate_verdict(false, 0, true, 0, false), "不合格");
        // 両方が断るものも、前の回に集まりの内だったなら外したものに数える
        let base = Outcome::default();
        assert!(!base.out_of_set());
        assert!(Outcome { refusal: Refusal::Both, ..base.clone() }.out_of_set());
        assert!(Outcome { refusal: Refusal::SumieOnly, ..base.clone() }.out_of_set());
        assert!(!Outcome { refusal: Refusal::ResvgOnly, ..base.clone() }.out_of_set());
        assert!(Outcome { excluded: "NotYet：Filter".into(), ..base.clone() }.out_of_set());
        assert!(Outcome { size_mismatch: "10x10 と 11x10".into(), ..base }.out_of_set());
        // resvg が断ったもの：sumie が倍率 k（> 1）でだけ断れば sumie だけの断り、倍率 1 で断れば両方が断る
        assert_eq!(refusal_after_resvg(4), Refusal::SumieOnly);
        assert_eq!(refusal_after_resvg(1), Refusal::Both);
    }

    /// resvg が読む段で断った文書の倍率は sumie の倍率 1 の画素の大きさから決め、Chrome の CSS の大きさは小数の大きさ ×
    /// 倍率（ADR-205 (2)）。試しの SVG（下限 0）は倍率 1。
    #[test]
    fn refused_documents_scale_from_sumie_sizes() {
        assert_eq!(refused_scale((20.4, 10.0), (20, 10), 200), (10, (204.0, 100.0), true));
        assert_eq!(refused_scale((40.0, 30.0), (40, 30), 200), (5, (200.0, 150.0), false));
        assert_eq!(refused_scale((20.4, 10.0), (20, 10), 0), (1, (20.4, 10.0), true));
        assert_eq!(refused_scale((640.0, 480.0), (640, 480), 200), (1, (640.0, 480.0), false));
    }
}
