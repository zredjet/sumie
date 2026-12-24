//! `gen-chrome-props`：照合用の Chrome が知る CSS のプロパティの名前の表（`crates/sumie/src/style/chrome_props.rs`）を作る。
//! `@supports` で、sumie の読まないプロパティの名前を尋ねられたときに使う（C-8a）。
//!
//! 名前の一覧を出す口はないので、Chrome に自分で答えさせる：要素の `style` に見える名前・計算した値の並び・`computedStyleMap` の
//! 名前を集め、それぞれに知られた接頭辞（`-webkit-` など）を付けた候補も加えて、`CSS.supports(名前, "inherit")` が真のものを
//! 残す（全体の言葉は、どのプロパティも受ける）。Chrome のコードは見ない。
//!
//! `--check` は今のファイルと照らす。照合用の Chrome がなければ、飛ばしたと書いて成功にする。

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::oracle::{CHROME_VERSION, Chrome, chrome_slot, file_url, output, remove_work};

/// 生成したファイルの置き場（workspace の根から）。
const OUT: &str = "crates/sumie/src/style/chrome_props.rs";

/// 名前を集める頁。`style` に見える名前（`backgroundColor` の形）は `-` の形に直す。ほかの口に出ない名前は手で足す
/// （`CSS.supports` が偽なら残らない）。
const PAGE: &str = r#"<!DOCTYPE html><meta charset="utf-8"><body><pre id="out"></pre><script>
const names = new Set();
for (const k in document.body.style) {
  if (k.includes("-")) { names.add(k); continue; }
  let n = k.replace(/[A-Z]/g, c => "-" + c.toLowerCase());
  if (n.startsWith("webkit-")) n = "-" + n;
  names.add(n === "css-float" ? "float" : n);
}
const cs = getComputedStyle(document.body);
for (let i = 0; i < cs.length; i++) names.add(cs[i]);
for (const [k] of document.body.computedStyleMap()) names.add(k);
for (const k of ["clip", "color-profile", "enable-background", "float", "glyph-orientation-horizontal",
  "glyph-orientation-vertical", "grid-gap", "kerning", "page", "solid-color", "solid-opacity", "text-align-all",
  "word-wrap", "zoom"]) names.add(k);
const all = new Set(names);
for (const k of names) {
  const bare = k.replace(/^-[a-z]+-/, "");
  for (const p of ["", "-webkit-", "-epub-", "-apple-", "-moz-", "-ms-", "-o-", "-khtml-", "-internal-", "-alternative-"])
    all.add(p + bare);
}
const out = [...all].filter(n => CSS.supports(n, "inherit")).sort();
document.getElementById("out").textContent = out.join("\n");
</script>"#;

pub fn run(args: &[String]) -> Result<(), String> {
    crate::corpus::check_args(args, &[], &["--check"], 0)?;
    let check = args.iter().any(|a| a == "--check");
    let out = crate::corpus::workspace_root().join(OUT);
    let chrome = match Chrome::find() {
        Ok(c) => c,
        Err(e) if check => {
            println!("飛ばした：{e}");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let text = render(&names(&chrome)?)?;
    if !check {
        std::fs::write(&out, &text).map_err(|e| format!("{}: {e}", out.display()))?;
        println!("{OUT} を書いた");
        return Ok(());
    }
    let now = std::fs::read_to_string(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    if now != text {
        return Err(format!(
            "{OUT} が Chrome {CHROME_VERSION} から作り直したものと違います。`cargo run -p sumie-tools -- gen-chrome-props` で作り直して\
             ください"
        ));
    }
    println!("{OUT} は作り直したものと同じ");
    Ok(())
}

/// Chrome が知る名前（名前の順）。
fn names(chrome: &Chrome) -> Result<Vec<String>, String> {
    let work: PathBuf = std::env::temp_dir().join(format!("sumie-chrome-props-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let html = work.join("page.html");
    let dom = std::fs::write(&html, PAGE).map_err(|e| e.to_string()).and_then(|()| {
        let _slot = chrome_slot()?;
        let mut c = chrome.command(None);
        c.args([
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--dump-dom",
        ])
        .arg(format!("--user-data-dir={}", work.join("profile").display()))
        .arg(file_url(&html));
        output(c, std::time::Duration::from_secs(120))
    });
    remove_work(&work);
    let dom = String::from_utf8_lossy(&dom?.stdout).into_owned();
    let (_, rest) = dom.split_once("<pre id=\"out\">").ok_or("結果の pre がない")?;
    let (list, _) = rest.split_once("</pre>").ok_or("結果の pre が閉じない")?;
    let mut names: Vec<String> = list.lines().map(str::to_string).collect();
    names.sort();
    // 数が大きく外れたら、集め方が壊れている
    if !(600..1200).contains(&names.len()) {
        return Err(format!("名前が {} 個しかないか、多すぎる", names.len()));
    }
    Ok(names)
}

/// 生成するファイルの中身。
fn render(names: &[String]) -> Result<String, String> {
    let mut s = format!(
        "//! Chrome {CHROME_VERSION} が知る CSS のプロパティの名前（名前の順）。`cargo run -p sumie-tools -- gen-chrome-props` が、照合用の\n\
         //! Chrome に答えさせて作る。**手で変えない**（作り方は `crates/sumie-tools/src/gen_chrome_props.rs`）。\n\
         //!\n\
         //! 表が変われば `@supports` の答えが変わりうるので、作り直したら版（`sumie-render/<N>`）を見直す。\n\n\
         /// 名前の並び（{} 個）。\n\
         #[rustfmt::skip]\n\
         pub(super) const NAMES: &[&[u8]] = &[\n",
        names.len()
    );
    let mut line = String::new();
    for n in names {
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(format!("思っていない形の名前：{n:?}"));
        }
        let item = format!("b\"{n}\",");
        if line.len() + 1 + item.len() > 116 {
            let _ = writeln!(s, "   {line}");
            line.clear();
        }
        let _ = write!(line, " {item}");
    }
    let _ = writeln!(s, "   {line}");
    s.push_str("];\n");
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 照合用の Chrome の版を上げたら、表も作り直す（Chrome がなくても気づけるように、頭の版だけを照らす）。
    #[test]
    fn table_is_from_the_pinned_chrome() {
        let text = std::fs::read_to_string(crate::corpus::workspace_root().join(OUT)).unwrap();
        assert!(text.starts_with(&format!("//! Chrome {CHROME_VERSION} が知る")));
    }
}
