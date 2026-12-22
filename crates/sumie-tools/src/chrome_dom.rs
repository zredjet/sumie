//! Chrome の DOM の測り（m5-plan.md の単位 A）：字の数・字ごとの始めと終わりの位置・字の箱・向き・要素の外接矩形・計算した値と、
//! Chrome が本当に使った書体（開発者向けの口の `CSS.getPlatformFontsForNode`。書体名だけでなく、注ぎ込んだ書体かどうかが
//! わかる）。
//!
//! Chrome を起動し、開発者向けの口（`--remote-debugging-pipe`：fd 3 で送り、fd 4 で受ける。1 通ごとに 0 のバイト）で SVG を
//! 開いて測る（[`measure`]）。**1 つの Chrome では 1 つの文書しか測らない**：Chrome は組んだ字の並びや大きさで形の変わる書体を
//! 文書をまたいで覚えていて、続けて測ると前の文書しだいで結果が変わる（`text-spacing-trim` の値だけが違う同じ文など）。
//! fd は `sh` の付け替えと名前つきのパイプで渡す（道具でも `unsafe` を書かない）。文書の台本は動かさず、外の名前も引かない。
//! 絵は撮らない：関門の絵は `<img>` で撮る（[`crate::oracle::Chrome::render`]・[`crate::inject`]）。

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use crate::json::{Json, quote};
use crate::oracle::{Chrome, chrome_slot, file_url};

/// 1 通の返事を待つ上限。
const WAIT: Duration = Duration::from_secs(60);

/// 字 1 つ（DOM の数え方：UTF-16 の単位ごと）。測れなかった数は NaN。
#[derive(Debug, Clone, PartialEq)]
pub struct DomChar {
    pub start: [f64; 2],
    pub end: [f64; 2],
    /// 字の箱（x・y・幅・高さ）
    pub extent: [f64; 4],
    pub rotation: f64,
}

/// Chrome が使った書体と、その書体で描いた字形の数。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DomFont {
    pub family: String,
    pub post_script: String,
    /// `@font-face` の書体（注ぎ込んだもの）
    pub web: bool,
    pub glyphs: u64,
}

/// `text` 要素 1 つ。
#[derive(Debug, Clone, PartialEq)]
pub struct DomText {
    pub text: String,
    pub length: f64,
    pub bbox: [f64; 4],
    pub chars: Vec<DomChar>,
    /// 頼んだプロパティの計算した値（頼んだ順）
    pub styles: Vec<String>,
    /// text とその中の要素が使った書体（名前の順）
    pub fonts: Vec<DomFont>,
}

/// 文書 1 つ。
#[derive(Debug, Clone, PartialEq)]
pub struct DomDoc {
    pub texts: Vec<DomText>,
    /// 注ぎ込んだ `@font-face` ごとの家の名前と状態（`loaded` のほかは描けていない）
    pub faces: Vec<(String, String)>,
}

/// 台本：`text` ごとに測って JSON の文字列で返す。例外になる測り（空の文字など）は null。
const SCRIPT: &str = r#"(async props => {
  const bad = document.querySelector('parsererror');
  if (bad) return JSON.stringify({ error: bad.textContent.trim().replace(/\s+/g, ' ') });
  await document.fonts.ready;
  const t = f => { try { return f(); } catch (e) { return null; } };
  const n = x => Number.isFinite(x) ? x : null;
  const p = q => q ? [n(q.x), n(q.y)] : [null, null];
  const r = q => q ? [n(q.x), n(q.y), n(q.width), n(q.height)] : [null, null, null, null];
  const texts = [...document.querySelectorAll('text')].map(e => {
    const c = t(() => e.getNumberOfChars()) || 0, chars = [];
    for (let i = 0; i < c; i++) chars.push([...p(t(() => e.getStartPositionOfChar(i))), ...p(t(() => e.getEndPositionOfChar(i))),
      ...r(t(() => e.getExtentOfChar(i))), n(t(() => e.getRotationOfChar(i)))]);
    const s = getComputedStyle(e);
    return { text: e.textContent, length: n(t(() => e.getComputedTextLength())), bbox: r(t(() => e.getBBox())), chars,
      styles: props.map(k => s.getPropertyValue(k)) };
  });
  return JSON.stringify({ texts, faces: [...document.fonts].map(f => [f.family, f.status]) });
})"#;

/// 動いている Chrome と、その 1 つの頁。
struct Dom {
    child: Child,
    to: std::fs::File,
    from: Receiver<String>,
    session: String,
    next: u64,
    work: PathBuf,
    _slot: Option<std::fs::File>,
}

impl Drop for Dom {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

impl Dom {
    /// `work` は使い捨ての作業のフォルダ（終わると消す）。
    fn open(chrome: &Chrome, work: &Path) -> Result<Dom, String> {
        let err = |e: std::io::Error| format!("Chrome の口：{e}");
        let _ = std::fs::remove_dir_all(work);
        std::fs::create_dir_all(work).map_err(err)?;
        let work = work.canonicalize().map_err(err)?;
        let (to, from) = (work.join("to"), work.join("from"));
        let made = Command::new("mkfifo").args([&to, &from]).status().map_err(err)?;
        if !made.success() {
            return Err("mkfifo が失敗した".into());
        }
        let slot = chrome_slot()?;
        // $0 は道、$1 からは Chrome とその引数。開く順（3 → 4）は、下の 2 つの open と同じ
        let child = Command::new("/bin/sh")
            .args(["-c", "exec \"$@\" 3<\"$0/to\" 4>\"$0/from\""])
            .arg(&work)
            .arg(&chrome.exe)
            .args([
                "--headless",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-background-networking",
                "--force-device-scale-factor=1",
                "--force-color-profile=srgb",
                "--allow-file-access-from-files",
                "--host-resolver-rules=MAP * ~NOTFOUND",
                "--remote-debugging-pipe",
            ])
            .arg(format!("--user-data-dir={}", work.join("profile").display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let to = std::fs::OpenOptions::new().write(true).open(&to).map_err(err)?;
        let pipe = std::fs::File::open(&from).map_err(err)?;
        let (send, recv) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(pipe);
            loop {
                let mut buf = Vec::new();
                match r.read_until(0, &mut buf) {
                    Ok(n) if n > 0 => {
                        buf.pop();
                        if send.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let mut dom = Dom { child, to, from: recv, session: String::new(), next: 0, work, _slot: slot };
        let target = dom.call("Target.createTarget", "{\"url\":\"about:blank\"}")?;
        let id = target.at("targetId").and_then(Json::str).ok_or("頁を作れない")?.to_string();
        let s = dom.call("Target.attachToTarget", &format!("{{\"targetId\":{},\"flatten\":true}}", quote(&id)))?;
        dom.session = s.at("sessionId").and_then(Json::str).ok_or("頁につなげない")?.to_string();
        for m in ["Page.enable", "DOM.enable", "CSS.enable", "Runtime.enable"] {
            dom.call(m, "{}")?;
        }
        dom.call("Emulation.setScriptExecutionDisabled", "{\"value\":true}")?;
        Ok(dom)
    }

    fn receive(&mut self) -> Result<Json, String> {
        match self.from.recv_timeout(WAIT) {
            Ok(t) => Json::parse(&t),
            Err(RecvTimeoutError::Timeout) => Err(format!("Chrome の返事が {} 秒来ない", WAIT.as_secs())),
            Err(RecvTimeoutError::Disconnected) => Err("Chrome が終わった".into()),
        }
    }

    /// 命令を 1 つ送り、その返事の `result` を返す（途中の知らせは捨てる）。
    fn call(&mut self, method: &str, params: &str) -> Result<Json, String> {
        self.next += 1;
        let id = self.next;
        let mut m = format!("{{\"id\":{id},\"method\":{},\"params\":{params}", quote(method));
        if !self.session.is_empty() {
            let _ = write!(m, ",\"sessionId\":{}", quote(&self.session));
        }
        m.push_str("}\0");
        self.to.write_all(m.as_bytes()).map_err(|e| format!("{method}：{e}"))?;
        loop {
            let j = self.receive()?;
            if j.get("id").and_then(Json::num) != Some(id as f64) {
                continue;
            }
            if let Some(e) = j.at("error.message").and_then(Json::str) {
                return Err(format!("{method}：{e}"));
            }
            return j.get("result").cloned().ok_or_else(|| format!("{method}：result がない"));
        }
    }

    /// ファイルを開き、読み終わるまで待つ。
    fn navigate(&mut self, file: &Path) -> Result<(), String> {
        let file = file.canonicalize().map_err(|e| format!("{}：{e}", file.display()))?;
        // 知らせ（loadEventFired）を捨てないように、返事と知らせを 1 つの待ちで受ける
        self.next += 1;
        let id = self.next;
        let m = format!(
            "{{\"id\":{id},\"method\":\"Page.navigate\",\"params\":{{\"url\":{}}},\"sessionId\":{}}}\0",
            quote(&file_url(&file)),
            quote(&self.session)
        );
        self.to.write_all(m.as_bytes()).map_err(|e| e.to_string())?;
        let (mut answered, mut loaded) = (false, false);
        while !(answered && loaded) {
            let j = self.receive()?;
            if j.get("id").and_then(Json::num) == Some(id as f64) {
                if let Some(e) = j.at("result.errorText").and_then(Json::str) {
                    return Err(format!("{}：{e}", file.display()));
                }
                answered = true;
            }
            loaded |= j.get("method").and_then(Json::str) == Some("Page.loadEventFired");
        }
        Ok(())
    }

    fn measure(&mut self, file: &Path, props: &[&str]) -> Result<DomDoc, String> {
        self.navigate(file)?;
        let list = props.iter().map(|p| quote(p)).collect::<Vec<_>>().join(",");
        let expr = quote(&format!("{SCRIPT}([{list}])"));
        let r = self.call(
            "Runtime.evaluate",
            &format!("{{\"expression\":{expr},\"awaitPromise\":true,\"returnByValue\":true}}"),
        )?;
        let Some(text) = r.at("result.value").and_then(Json::str) else {
            let why = r.at("exceptionDetails.exception.description").and_then(Json::str).unwrap_or("値がない");
            return Err(format!("{}：{why}", file.display()));
        };
        let j = Json::parse(text)?;
        if let Some(e) = j.get("error").and_then(Json::str) {
            return Err(format!("{}：Chrome が XML を読めない：{e}", file.display()));
        }
        let mut doc = read_doc(&j);
        let fonts = self.fonts()?;
        if fonts.len() != doc.texts.len() {
            return Err(format!("text の数が合わない（{} と {}）", fonts.len(), doc.texts.len()));
        }
        for (t, f) in doc.texts.iter_mut().zip(fonts) {
            t.fonts = f;
        }
        Ok(doc)
    }

    /// `text` ごとの、使った書体。要素に聞くと、すぐ下の子の文字までしか足されない（孫は落ちる）ので、文字の節ごとに聞いて足す。
    fn fonts(&mut self) -> Result<Vec<Vec<DomFont>>, String> {
        let doc = self.call("DOM.getDocument", "{\"depth\":-1}")?;
        let mut texts = Vec::new();
        text_nodes(doc.get("root").ok_or("根がない")?, None, &mut texts);
        let mut out = Vec::new();
        for nodes in texts {
            let mut list: Vec<DomFont> = Vec::new();
            for n in nodes {
                let r = self.call("CSS.getPlatformFontsForNode", &format!("{{\"nodeId\":{n}}}"))?;
                let str_of = |f: &Json, k: &str| f.get(k).and_then(Json::str).unwrap_or("").to_string();
                for f in r.get("fonts").map(Json::arr).unwrap_or_default() {
                    let one = DomFont {
                        family: str_of(f, "familyName"),
                        post_script: str_of(f, "postScriptName"),
                        web: f.get("isCustomFont") == Some(&Json::Bool(true)),
                        glyphs: f.get("glyphCount").and_then(Json::num).unwrap_or(0.0) as u64,
                    };
                    let same = |l: &&mut DomFont| {
                        (&l.family, &l.post_script, l.web) == (&one.family, &one.post_script, one.web)
                    };
                    match list.iter_mut().find(same) {
                        Some(l) => l.glyphs += one.glyphs,
                        None => list.push(one),
                    }
                }
            }
            list.sort();
            out.push(list);
        }
        Ok(out)
    }
}

/// Chrome を立てて `file`（SVG）を開き、`text` ごとに測る。`props` は計算した値を読むプロパティ、`work` は使い捨ての作業の
/// フォルダ（並べて回すときは別々にする。終わると消す）。XML として壊れた文書は誤り（途中までの木を測らない）。誤りは 1 度だけ
/// 測り直す（並べて回すと、まれに Chrome が途中で終わる）。
pub fn measure(chrome: &Chrome, file: &Path, props: &[&str], work: &Path) -> Result<DomDoc, String> {
    let once = || Dom::open(chrome, work)?.measure(file, props);
    once().or_else(|_| once())
}

/// 並べて走らせる Chrome の数。
const JOBS: usize = 6;

/// `0..n` のそれぞれに `f`（番号と、その働き手の作業のフォルダ）を並べて当て、番号の順の結果にする。誤りは 1 度だけ
/// やり直し（まれに Chrome が止まる）、また誤りなら全体を誤りにする。
pub fn in_parallel<T: Send>(
    n: usize,
    work: &Path,
    f: impl Fn(usize, &Path) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    let next = AtomicUsize::new(0);
    let one = |t: usize| {
        let (work, mut out) = (work.join(format!("w{t}")), Vec::new());
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return Ok(out);
            }
            match f(i, &work).or_else(|_| f(i, &work)) {
                Ok(v) => out.push((i, v)),
                Err(e) => {
                    next.store(n, Ordering::Relaxed);
                    return Err(e);
                }
            }
        }
    };
    let mut all: Vec<(usize, T)> = std::thread::scope(|s| {
        let one = &one;
        let threads: Vec<_> = (0..JOBS.min(n)).map(|t| s.spawn(move || one(t))).collect();
        let done: Vec<Result<Vec<_>, String>> =
            threads.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("働き手が落ちた".into()))).collect();
        done.into_iter().collect::<Result<Vec<_>, String>>().map(|v| v.into_iter().flatten().collect())
    })?;
    all.sort_by_key(|(i, _)| *i);
    Ok(all.into_iter().map(|(_, v)| v).collect())
}

/// 木を文書の順にたどり、`text` の要素ごとに、中の文字の節の番号を集める（`text` の中の `text` は、両方に数える）。
fn text_nodes(node: &Json, inside: Option<usize>, out: &mut Vec<Vec<f64>>) {
    let mut inside = inside;
    if node.get("localName").and_then(Json::str) == Some("text") {
        inside = Some(out.len());
        out.push(Vec::new());
    }
    if let (Some(3.0), Some(t), Some(id)) =
        (node.get("nodeType").and_then(Json::num), inside, node.get("nodeId").and_then(Json::num))
    {
        out[t].push(id);
    }
    for c in node.get("children").map(Json::arr).unwrap_or_default() {
        let before = out.len();
        text_nodes(c, inside, out);
        // 内側の `text` の分を外側にも足す
        if let Some(t) = inside {
            let nested: Vec<f64> = out[before..].concat();
            out[t].extend(nested);
        }
    }
}

/// 台本の返した JSON を読む（書体は後で足す）。
fn read_doc(j: &Json) -> DomDoc {
    fn fixed<const N: usize>(v: &[f64]) -> [f64; N] {
        std::array::from_fn(|i| v.get(i).copied().unwrap_or(f64::NAN))
    }
    let texts = j.get("texts").map(Json::arr).unwrap_or_default();
    let texts = texts
        .iter()
        .map(|t| DomText {
            text: t.get("text").and_then(Json::str).unwrap_or("").to_string(),
            length: t.get("length").and_then(Json::num).unwrap_or(f64::NAN),
            bbox: fixed(&t.get("bbox").map(Json::nums).unwrap_or_default()),
            chars: t
                .get("chars")
                .map(Json::arr)
                .unwrap_or_default()
                .iter()
                .map(|c| {
                    let v = c.nums();
                    DomChar {
                        start: fixed(&v),
                        end: fixed(v.get(2..).unwrap_or(&[])),
                        extent: fixed(v.get(4..).unwrap_or(&[])),
                        rotation: v.get(8).copied().unwrap_or(f64::NAN),
                    }
                })
                .collect(),
            styles: t
                .get("styles")
                .map(Json::arr)
                .unwrap_or_default()
                .iter()
                .map(|s| s.str().unwrap_or("").to_string())
                .collect(),
            fonts: Vec::new(),
        })
        .collect();
    let faces = j.get("faces").map(Json::arr).unwrap_or_default();
    let name = |f: &Json, i: usize| f.arr().get(i).and_then(Json::str).unwrap_or("").to_string();
    DomDoc { texts, faces: faces.iter().map(|f| (name(f, 0), name(f, 1))).collect() }
}

/// `dom <in.svg>… [--props a,b] [--chars]`：測った結果を JSON の行で、渡した順に出す（調べものの台本が読む）。
pub fn run(args: &[String]) -> Result<(), String> {
    crate::corpus::check_args(args, &["--props"], &["--chars"], usize::MAX)?;
    let props: Vec<&str> = crate::corpus::arg(args, "--props").map(|p| p.split(',').collect()).unwrap_or_default();
    let chars = args.iter().any(|a| a == "--chars");
    let mut skip = false;
    let files: Vec<&String> = args
        .iter()
        .filter(|a| {
            let value = std::mem::replace(&mut skip, *a == "--props");
            !value && !a.starts_with("--")
        })
        .collect();
    let chrome = Chrome::find()?;
    let work = std::env::temp_dir().join(format!("sumie-dom-{}", std::process::id()));
    let docs = in_parallel(files.len(), &work, |i, work| measure(&chrome, Path::new(files[i]), &props, work));
    let _ = std::fs::remove_dir_all(&work);
    for (f, d) in files.iter().zip(docs?) {
        println!("{}", doc_json(f, &d, chars));
    }
    Ok(())
}

fn num(x: f64) -> String {
    if x.is_finite() { format!("{}", (x * 1e4).round() / 1e4) } else { "null".into() }
}

fn nums(v: &[f64]) -> String {
    format!("[{}]", v.iter().map(|x| num(*x)).collect::<Vec<_>>().join(","))
}

/// 文書の測りを 1 行の JSON にする（数は 1 万分の 1 に丸める）。
pub fn doc_json(name: &str, d: &DomDoc, chars: bool) -> String {
    let mut o = format!("{{\"file\":{},\"faces\":[", quote(name));
    for (i, (f, s)) in d.faces.iter().enumerate() {
        let _ = write!(o, "{}[{},{}]", if i > 0 { "," } else { "" }, quote(f), quote(s));
    }
    o.push_str("],\"texts\":[");
    for (i, t) in d.texts.iter().enumerate() {
        let _ = write!(
            o,
            "{}{{\"text\":{},\"n\":{},\"length\":{},\"bbox\":{},\"styles\":[{}],\"fonts\":[",
            if i > 0 { "," } else { "" },
            quote(&t.text),
            t.chars.len(),
            num(t.length),
            nums(&t.bbox),
            t.styles.iter().map(|s| quote(s)).collect::<Vec<_>>().join(",")
        );
        for (k, f) in t.fonts.iter().enumerate() {
            let _ = write!(
                o,
                "{}[{},{},{},{}]",
                if k > 0 { "," } else { "" },
                quote(&f.family),
                quote(&f.post_script),
                f.web,
                f.glyphs
            );
        }
        o.push(']');
        if chars {
            o.push_str(",\"chars\":[");
            for (k, c) in t.chars.iter().enumerate() {
                let all = [
                    c.start[0],
                    c.start[1],
                    c.end[0],
                    c.end[1],
                    c.extent[0],
                    c.extent[1],
                    c.extent[2],
                    c.extent[3],
                    c.rotation,
                ];
                let _ = write!(o, "{}{}", if k > 0 { "," } else { "" }, nums(&all));
            }
            o.push(']');
        }
        o.push('}');
    }
    o.push_str("]}");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_measured_text() {
        let j = Json::parse(
            r#"{"texts":[{"text":"ab","length":12.5,"bbox":[1,2,3,4],"chars":[[0,1,2,3,4,5,6,7,8],[0,1,null,null,4,5,6,7,8]],"styles":["12px"]}],"faces":[["Noto Sans","loaded"]]}"#,
        )
        .unwrap();
        let mut d = read_doc(&j);
        assert_eq!(d.faces, [("Noto Sans".to_string(), "loaded".to_string())]);
        assert_eq!(d.texts[0].chars[0].extent, [4.0, 5.0, 6.0, 7.0]);
        assert_eq!(d.texts[0].chars[0].rotation, 8.0);
        assert!(d.texts[0].chars[1].end[0].is_nan());
        d.texts[0].fonts.push(DomFont { family: "A".into(), post_script: "A-R".into(), web: true, glyphs: 2 });
        let line = doc_json("x.svg", &d, true);
        let back = Json::parse(&line).unwrap();
        assert_eq!(back.at("texts").unwrap().arr()[0].at("chars").unwrap().arr()[1].nums()[8], 8.0);
        assert_eq!(back.at("texts").unwrap().arr()[0].at("fonts").unwrap().arr()[0].arr()[1].str(), Some("A-R"));
    }

    #[test]
    fn runs_in_parallel_in_order() {
        let w = Path::new("x");
        assert_eq!(in_parallel(20, w, |i, _| Ok(i * i)).unwrap(), (0..20).map(|i| i * i).collect::<Vec<_>>());
        assert!(in_parallel(0, w, |_, _| Ok(())).unwrap().is_empty());
        assert_eq!(in_parallel(20, w, |i, _| if i == 3 { Err("3".to_string()) } else { Ok(i) }).unwrap_err(), "3");
        // 1 度だけの誤りはやり直す
        let tries = AtomicUsize::new(0);
        let once = |i: usize, _: &Path| match tries.fetch_add(1, Ordering::Relaxed) {
            0 => Err("止まった".to_string()),
            _ => Ok(i),
        };
        assert_eq!(in_parallel(3, w, once).unwrap(), [0, 1, 2]);
    }

    /// Chrome のある macOS で手で回す：`cargo test -p sumie-tools -- --ignored dom_measures`
    #[test]
    #[ignore]
    fn dom_measures_text_and_fonts() {
        let dir = std::env::temp_dir().join(format!("sumie-dom-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.svg");
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"40\"><text x=\"8\" y=\"30\" font-size=\"20\" font-family=\"Courier\">ab<tspan font-family=\"Arial\">c<tspan font-family=\"Times\">d</tspan></tspan></text></svg>";
        std::fs::write(&f, svg).unwrap();
        let chrome = Chrome::find().unwrap();
        let d = measure(&chrome, &f, &["font-size"], &dir.join("work")).unwrap();
        let t = &d.texts[0];
        assert_eq!((t.text.as_str(), t.chars.len(), t.styles.as_slice()), ("abcd", 4, &["20px".to_string()][..]));
        assert!((t.chars[1].start[0] - 20.0).abs() < 0.01, "{:?}", t.chars);
        let fams: Vec<_> = t.fonts.iter().map(|f| (f.family.as_str(), f.web, f.glyphs)).collect();
        assert_eq!(fams, [("Arial", false, 1), ("Courier", false, 2), ("Times", false, 1)]);
        // 文書の台本は動かない・壊れた XML は誤り・作業のフォルダは残らない
        std::fs::write(&f, svg.replace("</text>", "</text><script>document.querySelector('text').remove()</script>"))
            .unwrap();
        assert_eq!(measure(&chrome, &f, &[], &dir.join("work")).unwrap().texts.len(), 1);
        std::fs::write(&f, svg.replace("</text>", "</text><g>")).unwrap();
        assert!(measure(&chrome, &f, &[], &dir.join("work")).unwrap_err().contains("XML"));
        assert!(!dir.join("work").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
