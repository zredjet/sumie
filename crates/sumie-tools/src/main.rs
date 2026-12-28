//! sumie の照合・計測・生成の道具（architecture.md §10）。本番に入らない。
//!
//! `cargo run -p sumie-tools --release -- <命令> …`

mod bench;
mod bench_sumie;
mod box_cases;
mod box_diff;
mod check_aat;
mod check_fonts;
mod check_outlines;
mod check_variations;
mod check_verticals;
mod chrome_dom;
mod compare;
mod compare_sumie;
mod corpus;
mod corpus_real;
mod css_sweep;
mod decoder;
mod font_pick;
mod font_rewrite;
mod font_truth;
mod gate_fonts;
mod gen_disallowed;
mod gen_fonts;
mod gen_heavy;
mod gen_unicode;
mod glyph_shape;
mod image;
mod inject;
mod json;
mod kura_compat;
mod latency;
mod launch;
mod layout_diff;
mod layout_flow;
mod layout_voices;
mod lint_probe;
mod oracle;
mod oracle_lock;
mod ot_diff;
mod ot_max;
mod probe;
mod probe_m2;
mod probe_m3;
mod probe_m3_cases;
mod probe_m3_more;
mod probe_m4;
mod probe_m4_cases;
mod probe_m5;
mod probe_m5_cases;
mod probe_m6_cases;
mod shape_diff;
mod sizes;
mod text_flow;
mod values;
mod wellformed;

use std::path::PathBuf;

const USAGE: &str = "使い方：sumie-tools <命令> …
  oracle resvg <in.svg> <out.png> [--fonts system|none|<dir>] [--scale S]   resvg（Kura の設定）で描き、使った書体を出す
  oracle chrome <in.svg> <out.png> [--fonts system|<dir>]                Chrome のヘッドレスで描く（大きさは resvg と同じ。<dir> の書体は
                                                                         文字の関門と同じように注ぎ込む）
  dom <in.svg>… [--props 名,名[,@spans]] [--chars]                       Chrome の DOM の測り（字の数・位置・箱・計算した値・使った書体）を JSON の行で出す
  shape-diff [--fonts system|<dir>] [--filter 名の一部] [--random N] [--seed N] [--against harfrust|hb|sumie] [--method auto|ot|aat] [--jobs N] [--out <file>] [--text 文 | --texts <行ごとの文>] [--size 大きさ] [--base harfrust|hb] [--all-faces] [--direction auto|ltr|rtl|ttb] [--against-direction 向き] [--items]
                                                                         正（harfrust か手元の hb-shape）と、字形の番号・まとまり・送り・ずれを照らす（m5-plan.md §5.3）
  ot-diff [--count N] [--seed N] [--jobs N] [--gsub 型,…] [--gpos 型,…] [--kern] [--show N] [--save <dir>] [--against hb|harfrust [--confirm]] [--direction ltr|rtl|ttb] [--own sumie|harfrust|hb] [--against-direction 向き]
                                                                         乱数の GDEF・GSUB・GPOS・kern の書体で、手元の hb-shape（か harfrust）と照らす
  ot-max [--fonts system|<dir>] [--filter ファイル名の一部] [--jobs N] [--top N]
                                                                         OpenType の組版が実際の書体で使う量（歩数・字形の伸び）の最大を測る
  layout-diff [--count N] [--seed N] [--fonts embedded|system] [--svg <file>,…] [--list N] [--shrink] [--keep <dir>]   種つきの乱数の文の字の位置を Chrome の DOM と照らす（M5 の単位 L。理由の分からない違いがあれば誤り）
  box-diff <in.svg>… | --axes | --random N [--seed N] [--fonts system|<dir>] [--list N] [--keep <dir>]   text の外接矩形を Chrome の getBBox と照らす（M5 の単位 T。違いがあれば誤り）
  compare [--root corpus] [--filter …] [--limit N] [--jobs N] [--out …]   resvg と Chrome の差の一覧（HTML）と分布
  bench-sumie <file>… [--fonts none|system|<フォルダ>] [--repeat N] [--scale s] [--tile N]
                                                                         sumie の段ごとの時間と見積もり（ns／単位）
  compare-sumie [--root corpus] [--cache <dir>,…] [--filter …] [--all] [--limit N] [--jobs N] [--min-side N]
      [--fonts none|system|<フォルダ>] [--out …]
                                                                         sumie を resvg・撮影済みの Chrome の絵と比べ、絵の合否を出す（NFR-11・ADR-267。Chrome は起こさない）
  css-sweep [--out local/css-sweep]                                      CSS のどのプロパティが Chrome の絵を変えるかを洗い出し、sumie と照らす
  bench [--root corpus|local/heavy] [--filter 道の一部] [--without 道の一部,…] [--all] [--fonts system|none|<dir>] [--repeat N] [--timeout 秒]
      [--out …]                                                          resvg 単体の時間と確保の山（<dir> の書体は、総称も文字の関門と同じ）
  corpus import-resvg|fetch-w3c|fetch-real|index …                       照合の集まり（ADR-21・ADR-59。取ったものは照らしてから写す）
  gen-heavy [--small] [--out local/heavy]                                重い入力を作る（architecture.md §10。--small は文字の入力の
                                                                         小さい版だけ）
  kura-compat --kura <一覧> [--dir <SVG の根>]                           Kura の SvgCodec の結果と照らす（NFR-10）
  render [--fonts none|system|<フォルダ>] [--scale N] <in.svg> <out.png> …  sumie で描く（整数の倍率。入力と出力の組をいくつでも）
  gen-disallowed [--check]                                               crates/sumie/clippy.toml を std の文書から作る
  check-aat [--fonts system|assets|none|<フォルダ>] [--filter 名の一部] [--texts N] [--sets N] [--random N] [--seed N] [--jobs N] [--out <file>]   AAT の組版を hb-shape と harfrust で照らす（M5 の単位 K と M6 の単位 M。assets は macOS があとから落とす書体。LC_ALL=en_US.UTF-8 が要る）
  check-fonts [--fonts <フォルダ>] [--out <file>] [--repeat N] [--ranges] [--against skrifa [--jobs N]] | --hostile [--repeat N]   書体の索引を JSON の行で書き出し、FontSet::new の時間と確保を測る（M5 の単位 F。既定は macOS のシステムの書体）。--against skrifa は、名前・値・全部の字の字形を skrifa と照らし、違いがあれば誤り。--hostile は、手間を使い切ろうとする自作の書体で、1 単位が 2 ns を超えないかを見る
  check-outlines [--fonts system|<dir>] [--list <道の一覧>] [--filter 名の一部] [--jobs N] [--out <file>]
                                                                         字形の輪郭を skrifa と照らす（M5 の単位 G。既定は --fonts system --jobs 4。<dir> はフォルダの直下の ttf・otf・ttc だけ）。理由の分からない違い・壊れた字形・上限に当たる字形・読めない書体があれば誤り
  glyph-shape < 求め.tsv                                                   字の型（平坦化した輪。合成の太字も）を <path> の d に書き出す（M5 の単位 P。Chrome の <text> と絵で比べるため。欄は glyph_shape.rs の頭）
  font-pick <問い.tsv> [--fonts system|<dir>] [--add <file>,…] [--out <file>] [--svg <dir>] [--per N]   sumie と resvg が選んだ書体を表に書き、同じ問いを Chrome に見せる SVG を作る（M5 の単位 F）
  check-variations [--fonts system|<dir>] [--list <道の一覧>] [--filter 名の一部] [--jobs N] [--glyphs N] [--out <file>]
  check-variations --random <数> [--seed <種の始め>] [--jobs N] [--out <file>]
                                                                         可変の書体の座標・輪郭・送り・高さを、軸の端・間・名前つきの実体で skrifa と照らす（M5 の単位 V。引数は check-outlines と同じ。--glyphs は書体ごとに読む字形の数の上限）。理由の分からない違い・上限に当たる字形があれば誤り
  check-verticals [--fonts system|<dir>] [--list <道の一覧>] [--filter 名の一部] [--jobs N] [--out <file>]
                                                                         縦書きの送りと原点を、手元の hb-shape と、別に書いた読みに照らす（M6 の単位 V1。引数は check-outlines と同じ）。違いか、読めない書体か、壊れた縦の表があれば誤り
  check-lint-probe                                                       禁じる口が clippy で本当に拾われるかを確かめる
  gen-fonts [--check] [--python <道>]                                     AAT の試験の書体を作る・置いてあるものと照らす（tests/fonts/aat/）
  gen-unicode [--check] [--ucd <フォルダ>]                                Unicode の表を作る・元のデータと公式の試験で照らす（architecture.md §7.2）
  oracle-lock --kura <Kura の Cargo.lock> --rev <コミット>                 照合の相手の依存の版を Kura と照らして記録する
  probe [--set m1|m2|m3|m4|m5|m6] [--out tests/svg/m1-probe] [--filter 名の一部]  範囲を決める試しを resvg・Chrome で描いて表にする（m3・m4 は候補の式とも比べる。--out は表と SVG の置き場だけで、絵・頁・結果は local/ に書く。m5 の --dir は、そのフォルダの SVG を描いて測るだけ）
  wellformed [--root corpus] [--kura-fuzz <dir>] [--mutate N]            XML の整形式の厳しさを roxmltree と照らす
  sizes [--root corpus] [--out local/sizes] [--fonts none]                受ける・断ると大きさを resvg と照らす（FR-OUT-02・NFR-10）
  latency [--scale N] [--filter …]                                       敵対的な入力で、ns／単位と中止を読む間の最大を測る
  textflow <in.svg> [--font-size N]                                      描く木の text ごとの字・位置の並び・文字の値（dom と照らす）
  values [--root corpus] [--out local/values] [--fonts none|system|<フォルダ>] [--dump <in.svg>]           id のある要素の計算した値を usvg の木と照らす（ADR-63 (5)）";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let rest = &args[1..];
    let result = match cmd.as_str() {
        "oracle" => oracle_cmd(rest),
        "dom" => chrome_dom::run(rest),
        "shape-diff" => shape_diff::run(rest),
        "ot-diff" => ot_diff::run(rest),
        "ot-max" => ot_max::run(rest),
        "layout-diff" => layout_diff::run(rest),
        "box-diff" => box_diff::run(rest),
        "compare" => compare::run(rest),
        "compare-sumie" => compare_sumie::run(rest),
        "css-sweep" => css_sweep::run(rest),
        "bench" => bench::run(rest),
        "bench-one" => bench::one(rest),
        "bench-sumie" => bench_sumie::run(rest),
        "corpus" => corpus::run(rest),
        "gen-heavy" => gen_heavy::run(rest),
        "kura-compat" => kura_compat::run(rest),
        "render" => render_cmd(rest),
        "golden" => Err(format!("{cmd} はゴールデンの試験（crates/sumie/tests/golden.rs）の regenerate_* を使う")),
        "gen-disallowed" => gen_disallowed::run(rest),
        "check-aat" => check_aat::run(rest),
        "check-fonts" => check_fonts::run(rest),
        "check-outlines" => check_outlines::run(rest),
        "glyph-shape" => glyph_shape::run(rest),
        "font-pick" => font_pick::run(rest),
        "check-variations" => check_variations::run(rest),
        "check-verticals" => check_verticals::run(rest),
        "check-lint-probe" => lint_probe::run(rest),
        "gen-fonts" => gen_fonts::run(rest),
        "gen-unicode" => gen_unicode::run(rest),
        "oracle-lock" => oracle_lock::run(rest),
        "probe" => probe::run(rest),
        "wellformed" => wellformed::run(rest),
        "latency" => latency::run(rest),
        "sizes" => sizes::run(rest),
        "textflow" => text_flow::run(rest),
        "values" => values::run(rest),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("知らない命令：{other}\n{USAGE}")),
    };
    if let Err(e) = result {
        eprintln!("誤り：{e}");
        std::process::exit(1);
    }
}

/// sumie で描いて PNG に書く（乗算済みの RGBA8 をそのまま。断れば理由を書いて誤り）。
fn render_cmd(args: &[String]) -> Result<(), String> {
    corpus::check_args(args, &["--scale", "--fonts"], &[], usize::MAX)?;
    let scale = corpus::num_arg::<u32>(args, "--scale", 1)?.max(1);
    let fonts = gate_fonts::GateFonts::parse(corpus::arg(args, "--fonts").unwrap_or("none"))?;
    let with = fonts.as_ref().map_or(gate_fonts::SumieInput::no_fonts(), |f| f.sumie());
    // 引数の値を除いた、入力と出力の組の並び（書体は 1 度だけ読む）
    let mut paths = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.starts_with("--") {
            it.next();
        } else {
            paths.push(PathBuf::from(a));
        }
    }
    if paths.is_empty() || paths.len() % 2 != 0 {
        return Err("入力の SVG と出力の PNG の組".into());
    }
    let mut refused = Vec::new();
    for pair in paths.as_chunks::<2>().0 {
        let svg = std::fs::read(&pair[0]).map_err(|e| format!("{}：{e}", pair[0].display()))?;
        match compare_sumie::render_sumie_with(&svg, scale, &with) {
            compare_sumie::Drawn::Image(img, _) => {
                image::write_png(&pair[1], &img)?;
                println!("{}×{}", img.w, img.h);
            }
            compare_sumie::Drawn::Excluded(r) | compare_sumie::Drawn::Refused(r) => {
                refused.push(format!("{}：{r}", pair[0].display()));
            }
        }
    }
    if refused.is_empty() { Ok(()) } else { Err(refused.join("\n")) }
}

fn oracle_cmd(args: &[String]) -> Result<(), String> {
    corpus::check_args(args, &["--fonts", "--scale"], &[], 3)?;
    let which = args.first().map(String::as_str).unwrap_or("");
    let input = PathBuf::from(args.get(1).ok_or("入力の SVG")?);
    let output = PathBuf::from(args.get(2).ok_or("出力の PNG")?);
    let fonts = oracle::Fonts::parse(corpus::arg(args, "--fonts").unwrap_or("system"))?;
    let scale = corpus::num_arg::<f32>(args, "--scale", 1.0)?;
    if !(scale.is_finite() && scale > 0.0) {
        return Err(format!("--scale は正の有限の数（{scale}）"));
    }
    let svg = std::fs::read(&input).map_err(|e| e.to_string())?;
    // 文字のない SVG ではシステムのフォント（約 840 MB）を読まない（大きさも値もフォントに依らない）
    let has_text = corpus::features(&svg).contains(&"text");
    let resvg = || gate_fonts::resvg_for(if has_text { &fonts } else { &oracle::Fonts::None });
    match which {
        "resvg" => {
            let out = resvg()?.render(&svg, scale)?;
            image::write_png(&output, &out.img)?;
            println!("{}×{}・使った書体：{:?}", out.img.w, out.img.h, out.fonts_used);
            Ok(())
        }
        "chrome" => {
            if has_text && matches!(fonts, oracle::Fonts::None) {
                return Err(
                    "Chrome はいつもシステムの書体を見るので、文字のある文書を --fonts none では撮れない".into()
                );
            }
            if scale != 1.0 {
                return Err("oracle chrome は等倍だけ（--scale は oracle resvg に渡す）".into());
            }
            // フォルダの書体は、文字の関門と同じように注ぎ込む
            let folder = has_text && matches!(fonts, oracle::Fonts::Dir(_));
            let given = if folder { gate_fonts::GateFonts::load(&fonts).map(Some) } else { Ok(None) }?;
            // 大きさの書いていない文書は、字の幅で大きさが決まる。注ぎ込む書体と同じ書体で測る
            let tree = match &given {
                Some(g) => g.resvg.tree(&svg),
                None => resvg()?.tree(&svg),
            }?;
            let (w, h) = oracle::Resvg::size(&tree);
            let css = oracle::Resvg::css_size(&tree);
            let chrome = oracle::Chrome::find()?;
            let work = std::env::temp_dir().join(format!("sumie-chrome-{}", std::process::id()));
            let shot = match &given {
                Some(g) => g.shoot(&chrome, &svg, (w, h), css, &work).map(|(img, _, used)| (img, Some(used))),
                None => chrome.render(&input, w, h, css, &work).map(|(img, _)| (img, None)),
            };
            // 失敗しても作業のフォルダを残さない
            let _ = std::fs::remove_dir_all(&work);
            let (img, used) = shot?;
            image::write_png(&output, &img)?;
            println!("{w}×{h}（{}）", chrome.version);
            if let Some(u) = used {
                println!("使った書体：{}・渡していない書体：{}", u.given.join("・"), u.other.join("・"));
            }
            Ok(())
        }
        _ => Err("oracle resvg|chrome <in.svg> <out.png>".into()),
    }
}
