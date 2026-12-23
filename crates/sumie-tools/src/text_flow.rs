//! 文字のたどりの出し（`sumie-tools textflow`。M5 の単位 S）：描く木の `text` ごとに、字の並び・要素の範囲と位置の並び・計算した値を JSON で
//! 出す。Chrome の DOM の測り（`dom --chars`）と台本で照らすためのもの。

use sumie::fuzzing::{FlowPart, text_flows};

use crate::json::quote;

pub fn run(args: &[String]) -> Result<(), String> {
    // ブラウザーと照らすときは、既定の文字の大きさを 16 にする（sumie の既定は 12）
    crate::corpus::check_args(args, &["--font-size"], &[], 1)?;
    let mut opts = sumie::ParseOptions::DEFAULT;
    opts.style.font_size = crate::corpus::num_arg(args, "--font-size", opts.style.font_size)?;
    let Some(path) =
        args.iter().enumerate().find(|(i, a)| !a.starts_with("--") && (*i == 0 || args[i - 1] != "--font-size"))
    else {
        return Err("使い方：textflow <in.svg> [--font-size N]".into());
    };
    let path = path.1;
    let data = std::fs::read(path).map_err(|e| format!("{path}：{e}"))?;
    let doc = sumie::parse(&data, &opts, &sumie::Never).map_err(|e| format!("{e:?}"))?;
    let nums = |v: &[f64]| format!("[{}]", v.iter().map(f64::to_string).collect::<Vec<_>>().join(","));
    // `text` ごとの（要素, 字の符号位置と要素と節の頭か, 印, 解けない長さがあったか）
    let mut texts: Vec<(Vec<String>, Vec<String>, String, bool)> = Vec::new();
    text_flows(&doc, &mut |p| {
        if matches!(p, FlowPart::Text { .. }) {
            texts.push((Vec::new(), Vec::new(), "null".into(), false));
        }
        let Some((elems, chars, later, unsure)) = texts.last_mut() else { return };
        match p {
            FlowPart::Text { .. } => {}
            FlowPart::Elem {
                parent,
                local,
                from,
                to,
                x,
                y,
                dx,
                dy,
                rotate,
                text_length,
                glyphs,
                boxless,
                boxed,
                visible,
            } => {
                let parent = parent.map_or("null".into(), |p| p.to_string());
                let lists = [("x", x), ("y", y), ("dx", dx), ("dy", dy), ("rotate", rotate)];
                let lists: String = lists.iter().map(|(k, v)| format!("\"{k}\":{},", nums(v))).collect();
                elems.push(format!(
                    "\"local\":{},\"parent\":{parent},\"from\":{from},\"to\":{to},{lists}\"textLength\":{text_length},\
                     \"glyphs\":{glyphs},\"boxless\":{boxless},\"boxed\":{boxed},\"visible\":{visible}",
                    quote(&String::from_utf8_lossy(local)),
                ));
            }
            FlowPart::Value { name, value } => {
                if let Some(e) = elems.last_mut() {
                    e.push_str(&format!(",\"{name}\":{value}"));
                }
            }
            FlowPart::Raw { name, value } => {
                if let Some(e) = elems.last_mut() {
                    e.push_str(&format!(",\"{name}\":{}", quote(&String::from_utf8_lossy(value))));
                }
            }
            FlowPart::Char { c, elem, first } => chars.push(format!("[{},{elem},{}]", c as u32, u8::from(first))),
            FlowPart::Later { what, .. } => *later = quote(&format!("{what:?}")),
            FlowPart::Unsure => *unsure = true,
        }
    })
    .map_err(|e| format!("{e:?}"))?;
    let texts: Vec<String> = texts
        .iter()
        .map(|(elems, chars, later, unsure)| {
            let elems: Vec<String> = elems.iter().map(|e| format!("{{{e}}}")).collect();
            let (n, chars) = (chars.len(), chars.join(","));
            format!(
                "{{\"n\":{n},\"later\":{later},\"unsure\":{unsure},\"elems\":[{}],\"chars\":[{chars}]}}",
                elems.join(",")
            )
        })
        .collect();
    println!("{{\"texts\":[{}]}}", texts.join(","));
    Ok(())
}
