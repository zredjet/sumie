//! 文字のたどりの出し（`sumie-tools textflow`。M5 の単位 S）：描く木の `text` ごとに、字の並び・要素の範囲と位置の並び・計算した値を JSON で
//! 出す。Chrome の DOM の測り（`dom --chars`）と台本で照らすためのもの。

use sumie::fuzzing::{FlowPart, text_flows};

use crate::json::quote;

pub fn run(args: &[String]) -> Result<(), String> {
    let [path] = args else { return Err("使い方：textflow <in.svg>".into()) };
    let data = std::fs::read(path).map_err(|e| format!("{path}：{e}"))?;
    let doc = sumie::parse(&data, &sumie::ParseOptions::DEFAULT, &sumie::Never).map_err(|e| format!("{e:?}"))?;
    let nums = |v: &[f64]| format!("[{}]", v.iter().map(f64::to_string).collect::<Vec<_>>().join(","));
    // `text` ごとの（要素, 字の符号位置と要素と節の頭か, 印）
    let mut texts: Vec<(Vec<String>, Vec<String>, String)> = Vec::new();
    text_flows(&doc, &mut |p| {
        if matches!(p, FlowPart::Text { .. }) {
            texts.push((Vec::new(), Vec::new(), "null".into()));
        }
        let Some((elems, chars, later)) = texts.last_mut() else { return };
        match p {
            FlowPart::Text { .. } => {}
            FlowPart::Elem { parent, local, from, to, x, y, dx, dy, rotate, text_length, glyphs, boxless } => {
                let parent = parent.map_or("null".into(), |p| p.to_string());
                let lists = [("x", x), ("y", y), ("dx", dx), ("dy", dy), ("rotate", rotate)];
                let lists: String = lists.iter().map(|(k, v)| format!("\"{k}\":{},", nums(v))).collect();
                elems.push(format!(
                    "\"local\":{},\"parent\":{parent},\"from\":{from},\"to\":{to},{lists}\"textLength\":{text_length},\
                     \"glyphs\":{glyphs},\"boxless\":{boxless}",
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
        }
    })
    .map_err(|e| format!("{e:?}"))?;
    let texts: Vec<String> = texts
        .iter()
        .map(|(elems, chars, later)| {
            let elems: Vec<String> = elems.iter().map(|e| format!("{{{e}}}")).collect();
            let (n, chars) = (chars.len(), chars.join(","));
            format!("{{\"n\":{n},\"later\":{later},\"elems\":[{}],\"chars\":[{chars}]}}", elems.join(","))
        })
        .collect();
    println!("{{\"texts\":[{}]}}", texts.join(","));
    Ok(())
}
