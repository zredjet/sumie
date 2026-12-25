//! Chrome の DOM の測り（m5-plan.md の単位 A）：字の数・字ごとの始めと終わりの位置・字の箱・向き・要素の外接矩形・計算した値と、
//! Chrome が本当に使った書体（開発者向けの口の `CSS.getPlatformFontsForNode`。書体名だけでなく、注ぎ込んだ書体かどうかが
//! わかる）。
//!
//! Chrome を起動し、開発者向けの口（`--remote-debugging-pipe`：fd 3 で送り、fd 4 で受ける。1 通ごとに 0 のバイト）で SVG を
//! 開いて測る（[`measure`]）。**1 つの Chrome では 1 つの文書しか測らない**：Chrome は組んだ字の並びや大きさで形の変わる書体を
//! 文書をまたいで覚えていて、続けて測ると前の文書しだいで結果が変わる（`text-spacing-trim` の値だけが違う同じ文など）。
//! fd は `sh` の付け替えと名前つきのパイプで渡す（道具でも `unsafe` を書かない）。文書の台本は動かさず、外の名前も引かない。
//! `use` で写した文字は、Chrome の影の木をたどって書体と計算した値だけを測る（位置を測る口は、影の木に届かない）。
//! 絵は撮らない：関門の絵は `<img>` で撮る（[`crate::oracle::Chrome::render`]・[`crate::inject`]）。

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use crate::json::{Json, quote};
use crate::launch::Running;
use crate::oracle::{Chrome, file_url, remove_work};

/// 1 通の返事を待つ上限と、口がつながるのを待つ上限。
const WAIT: Duration = Duration::from_secs(60);
const OPEN: Duration = Duration::from_secs(30);

/// 口の管（`work` の `to`・`from`）を開く。相手が開くまで戻らないので、別の糸で開き、相手が来なければあきらめる（起動の錠を
/// 持ったまま固まらない。残った糸は道具の終わりと一緒に消える）。
fn connect(run: &mut Running, work: &Path, limit: Duration) -> Result<(File, File), String> {
    let (send, opened) = channel();
    let (to, from) = (work.join("to"), work.join("from"));
    std::thread::spawn(move || {
        // 台本が開く順（3 → 4）と同じ
        let to = std::fs::OpenOptions::new().write(true).open(to);
        let _ = send.send(to.and_then(|to| Ok((to, File::open(from)?))));
    });
    let start = std::time::Instant::now();
    loop {
        // 終わったのを見てから、もう 1 度だけ受けてみる
        let last = run.ended()? || start.elapsed() > limit;
        match opened.recv_timeout(Duration::from_millis(100)) {
            Ok(pipes) => return pipes.map_err(|e| format!("Chrome の口：{e}")),
            Err(_) if last => return Err("Chrome の口がつながらない".into()),
            Err(_) => {}
        }
    }
}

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
    /// その場所に描かれるか（`defs` と、`use` で写していない `symbol` の中は描かれない）
    pub drawn: bool,
    pub length: f64,
    pub bbox: [f64; 4],
    pub chars: Vec<DomChar>,
    /// 頼んだプロパティの計算した値（頼んだ順。`@spans` を頼むと、続けて、中の tspan・a・textPath（自分も祖先も
    /// `display: none` でないもの）の名前と値）
    pub styles: Vec<String>,
    /// text とその中の要素が使った書体（名前の順）
    pub fonts: Vec<DomFont>,
}

/// 文書 1 つ。
#[derive(Debug, Clone, PartialEq)]
pub struct DomDoc {
    pub texts: Vec<DomText>,
    /// `use` で写した `text`（書体と計算した値だけ。長さと箱は NaN、字は空）
    pub copies: Vec<DomText>,
    /// 注ぎ込んだ `@font-face` ごとの家の名前と状態（`loaded` のほかは描けていない）
    pub faces: Vec<(String, String)>,
    /// `image`・`feImage` に `data:` で埋め込んだ SVG のうち、文字のあるものの数（別の文書なので、書体は測れない）
    pub embedded: u64,
}

/// `props` に書くと、書体を読み終えてから `text` を作り直して測る。Chrome は、並べたあとに書体が読まれて並べ直すとき、空白を残す書き方の U+200C の
/// 前で切らなくなることがあり、同じ文でも測るたびに答えが変わる。
pub const FRESH: &str = "@fresh";

/// 台本：`text` ごとに測って JSON の文字列で返す。例外になる測り（空の文字など）は null。
const SCRIPT: &str = r#"(async props => {
  const bad = document.querySelector('parsererror');
  if (bad) return JSON.stringify({ error: bad.textContent.trim().replace(/\s+/g, ' ') });
  await document.fonts.ready;
  if (props.includes('@fresh')) for (const e of [...document.querySelectorAll('text')]) e.replaceWith(e.cloneNode(true));
  const t = f => { try { return f(); } catch (e) { return null; } };
  const n = x => Number.isFinite(x) ? x : null;
  const p = q => q ? [n(q.x), n(q.y)] : [null, null];
  const r = q => q ? [n(q.x), n(q.y), n(q.width), n(q.height)] : [null, null, null, null];
  const inline = /^(tspan|a|textPath)$/;
  const boxed = (x, e) => { for (; x !== e; x = x.parentNode)
    if (!inline.test(x.localName) || getComputedStyle(x).display === 'none') return false; return true; };
  const names = props.filter(k => k[0] !== '@');
  const spans = e => !props.includes('@spans') ? [] : [...e.querySelectorAll('tspan,a,textPath')].filter(x => boxed(x, e))
    .flatMap(x => { const c = getComputedStyle(x); return [x.localName, ...names.map(k => c.getPropertyValue(k))]; });
  const texts = [...document.querySelectorAll('text')].map(e => {
    const c = t(() => e.getNumberOfChars()) || 0, chars = [];
    for (let i = 0; i < c; i++) chars.push([...p(t(() => e.getStartPositionOfChar(i))), ...p(t(() => e.getEndPositionOfChar(i))),
      ...r(t(() => e.getExtentOfChar(i))), n(t(() => e.getRotationOfChar(i)))]);
    const s = getComputedStyle(e);
    return { text: e.textContent, length: n(t(() => e.getComputedTextLength())), bbox: r(t(() => e.getBBox())), chars,
      styles: names.map(k => s.getPropertyValue(k)).concat(spans(e)) };
  });
  const hrefs = q => [...document.querySelectorAll(q)].map(e => t(() => e.href.baseVal.trim()) || '');
  const refs = hrefs('feImage').filter(h => h[0] === '#').map(h => t(() => decodeURIComponent(h.slice(1))) || h.slice(1));
  let embedded = 0;
  for (const h of hrefs('image, feImage')) if (/^data:image\/svg/i.test(h)) {
    const b = new Uint8Array(await fetch(h).then(r => r.arrayBuffer(), () => new TextEncoder().encode('<text>').buffer));
    const utf16 = b[0] === 0xff && b[1] === 0xfe ? 'utf-16le' : b[0] === 0xfe && b[1] === 0xff ? 'utf-16be' : null;
    const svg = new TextDecoder(utf16 || 'utf-8').decode(b);
    if (/<([\w-]+:)?text[\s>]|data:image\/svg/i.test(svg)) embedded++;
  }
  return JSON.stringify({ texts, refs, embedded, faces: [...document.fonts].map(f => [f.family, f.status]) });
})"#;

/// 動いている Chrome と、その 1 つの頁。
struct Dom {
    /// 閉じると `None`
    run: Option<Running>,
    to: Option<File>,
    from: Receiver<String>,
    session: String,
    next: u64,
    work: PathBuf,
}

impl Drop for Dom {
    fn drop(&mut self) {
        // 自分で終わらせる：強制終了すると、macOS に Chrome の写しが残ることがある。口も閉じ、終わらなければ台本が止める
        if let Some(mut to) = self.to.take() {
            let _ = write!(to, "{{\"id\":{},\"method\":\"Browser.close\"}}\0", self.next + 1);
        }
        drop(self.run.take());
        remove_work(&self.work);
    }
}

impl Dom {
    /// `work` は使い捨ての作業のフォルダ（終わると消す）。
    fn open(chrome: &Chrome, work: &Path) -> Result<Dom, String> {
        let mut dom = Dom::start(chrome, work)?;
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

    /// Chrome を起こし、口をつなぐ。
    fn start(chrome: &Chrome, work: &Path) -> Result<Dom, String> {
        let err = |e: std::io::Error| format!("Chrome の口：{e}");
        let _ = std::fs::remove_dir_all(work);
        std::fs::create_dir_all(work).map_err(err)?;
        let work = work.canonicalize().map_err(err)?;
        let made = Command::new("mkfifo").args([work.join("to"), work.join("from")]).status().map_err(err)?;
        if !made.success() {
            return Err("mkfifo が失敗した".into());
        }
        // 窓は決めた大きさにする（頁は 756 × 469）：幅・高さのない文書は窓に合わせて伸び、字の大きさが変わって測りがずれる。
        // 自動テストの知らせの帯も頁を縮めるので出さない
        let mut p = chrome.program(Some(&work));
        p.args([
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-infobars",
            "--window-size=756,556",
            "--disable-background-networking",
            "--force-device-scale-factor=1",
            "--force-color-profile=srgb",
            "--allow-file-access-from-files",
            "--host-resolver-rules=MAP * ~NOTFOUND",
            "--remote-debugging-pipe",
        ])
        .arg(format!("--user-data-dir={}", work.join("profile").display()));
        let mut run = chrome.guard.launch(&p, Stdio::null)?;
        let (to, pipe) = connect(&mut run, &work, OPEN)?;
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
        Ok(Dom { run: Some(run), to: Some(to), from: recv, session: String::new(), next: 0, work })
    }

    fn receive(&mut self) -> Result<Json, String> {
        match self.from.recv_timeout(WAIT) {
            Ok(t) => Json::parse(&t),
            Err(RecvTimeoutError::Timeout) => Err(format!("Chrome の返事が {} 秒来ない", WAIT.as_secs())),
            Err(RecvTimeoutError::Disconnected) => Err("Chrome が終わった".into()),
        }
    }

    fn send(&mut self, m: &str) -> Result<(), String> {
        self.to.as_mut().ok_or("口を閉じた")?.write_all(m.as_bytes()).map_err(|e| e.to_string())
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
        self.send(&m).map_err(|e| format!("{method}：{e}"))?;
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
        self.send(&m)?;
        // 初めの about:blank の読み終わりを拾わないように、頁が移ってからの読み終わりだけを見る
        let (mut answered, mut moved, mut loaded) = (false, false, false);
        while !(answered && loaded) {
            let j = self.receive()?;
            if j.get("id").and_then(Json::num) == Some(id as f64) {
                if let Some(e) = j.at("result.errorText").and_then(Json::str) {
                    return Err(format!("{}：{e}", file.display()));
                }
                answered = true;
            }
            match j.get("method").and_then(Json::str) {
                Some("Page.frameNavigated") => {
                    let url = j.at("params.frame.url").and_then(Json::str);
                    moved |= url.is_some_and(|u| u != "about:blank");
                }
                Some("Page.loadEventFired") => loaded |= moved,
                _ => {}
            }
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
        let tree = self.call("DOM.getDocument", "{\"depth\":-1,\"pierce\":true}")?;
        let refs: Vec<&str> = j.get("refs").map(Json::arr).unwrap_or_default().iter().filter_map(Json::str).collect();
        let mut found = Vec::new();
        text_nodes(tree.get("root").ok_or("根がない")?, Place { drawn: true, copy: false }, None, &refs, &mut found);
        let (copies, own): (Vec<_>, Vec<_>) = found.into_iter().partition(|t| t.place.copy);
        if own.len() != doc.texts.len() {
            return Err(format!("text の数が合わない（{} と {}）", own.len(), doc.texts.len()));
        }
        for (t, f) in doc.texts.iter_mut().zip(own) {
            t.drawn = f.place.drawn;
            t.fonts = self.fonts(&f)?;
        }
        for f in copies {
            let r = self.call("CSS.getComputedStyleForNode", &format!("{{\"nodeId\":{}}}", f.id))?;
            let all = r.get("computedStyle").map(Json::arr).unwrap_or_default();
            let value = |k: &&str| {
                let one = all.iter().find(|s| s.get("name").and_then(Json::str) == Some(k));
                one.and_then(|s| s.get("value")).and_then(Json::str).unwrap_or("").to_string()
            };
            doc.copies.push(DomText {
                text: f.nodes.iter().map(|(_, t)| t.as_str()).collect(),
                drawn: f.place.drawn,
                length: f64::NAN,
                bbox: [f64::NAN; 4],
                chars: Vec::new(),
                styles: props.iter().map(value).collect(),
                fonts: self.fonts(&f)?,
            });
        }
        Ok(doc)
    }

    /// 使った書体。要素に聞くと、すぐ下の子の文字までしか足されない（孫は落ちる）ので、文字の節ごとに聞いて足す。
    fn fonts(&mut self, text: &TextNode) -> Result<Vec<DomFont>, String> {
        let mut list: Vec<DomFont> = Vec::new();
        for (n, _) in &text.nodes {
            let r = self.call("CSS.getPlatformFontsForNode", &format!("{{\"nodeId\":{n}}}"))?;
            let str_of = |f: &Json, k: &str| f.get(k).and_then(Json::str).unwrap_or("").to_string();
            for f in r.get("fonts").map(Json::arr).unwrap_or_default() {
                let one = DomFont {
                    family: str_of(f, "familyName"),
                    post_script: str_of(f, "postScriptName"),
                    web: f.get("isCustomFont") == Some(&Json::Bool(true)),
                    glyphs: f.get("glyphCount").and_then(Json::num).unwrap_or(0.0) as u64,
                };
                let same =
                    |l: &&mut DomFont| (&l.family, &l.post_script, l.web) == (&one.family, &one.post_script, one.web);
                match list.iter_mut().find(same) {
                    Some(l) => l.glyphs += one.glyphs,
                    None => list.push(one),
                }
            }
        }
        list.sort();
        Ok(list)
    }
}

/// Chrome を立てて `file`（SVG）を開き、`text` ごとに測る。`props` は計算した値を読むプロパティ、`work` は使い捨ての作業の
/// フォルダ（終わると消す）。XML として壊れた文書は誤り（途中までの木を測らない）。1 つの文書で 1 回起こす。誤りでもやり直さない
/// （1 日の回数を黙って使わない。[`crate::launch`]）。
pub fn measure(chrome: &Chrome, file: &Path, props: &[&str], work: &Path) -> Result<DomDoc, String> {
    Dom::open(chrome, work)?.measure(file, props)
}

/// `0..n` のそれぞれに `f`（番号と、作業のフォルダ）を順に当てる（Chrome は同時に 1 つ）。誤りはやり直さず、全体を誤りにする。
pub fn in_turn<T>(n: usize, work: &Path, f: impl Fn(usize, &Path) -> Result<T, String>) -> Result<Vec<T>, String> {
    (0..n).map(|i| f(i, work)).collect()
}

/// 木の中の場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    drawn: bool,
    /// `use` の影の木の中
    copy: bool,
}

/// 木の中の `text` 要素：要素の番号と、中の文字の節（番号と文字）。
#[derive(Debug)]
struct TextNode {
    id: f64,
    place: Place,
    nodes: Vec<(f64, String)>,
}

/// 木を文書の順にたどって `text` を集める（`text` の中の `text` の文字は、外側のすべてにも数える）。`outer` は、いまいる `text` の、
/// 文字の節の入れ先、`refs` は `feImage` が引く要素の名前（`defs` の中でも描かれるとみる。使われて
/// いない filter のものも数えるので、描かれない文字で誤りになりうるが、描かれる文字は見落とさない）。
fn text_nodes(node: &Json, place: Place, outer: Option<usize>, refs: &[&str], out: &mut Vec<TextNode>) {
    let id = node.get("nodeId").and_then(Json::num).unwrap_or(f64::NAN);
    let (mut place, mut inside) = (place, outer);
    let attributes = node.get("attributes").map(Json::arr).unwrap_or_default();
    let name = attributes.chunks(2).find(|a| a[0].str() == Some("id")).and_then(|a| a.get(1)?.str());
    place.drawn |= name.is_some_and(|n| refs.contains(&n));
    match node.get("localName").and_then(Json::str).unwrap_or("") {
        "text" => {
            inside = Some(out.len());
            out.push(TextNode { id, place, nodes: Vec::new() });
        }
        "defs" | "symbol" => place.drawn = false,
        // 使われたときに描かれる
        "clipPath" | "mask" | "pattern" | "marker" => place.drawn = true,
        _ => {}
    }
    if node.get("nodeType").and_then(Json::num) == Some(3.0)
        && let Some(t) = inside
    {
        out[t].nodes.push((id, node.get("nodeValue").and_then(Json::str).unwrap_or("").to_string()));
    }
    for c in node.get("children").map(Json::arr).unwrap_or_default() {
        text_nodes(c, place, inside, refs, out);
    }
    if inside != outer
        && let (Some(o), Some(t)) = (outer, inside)
    {
        // 内側の `text` の分を外側にも足す（内側の、さらに内側の分は、もう入っている）
        let nested = out[t].nodes.clone();
        out[o].nodes.extend(nested);
    }
    for root in node.get("shadowRoots").map(Json::arr).unwrap_or_default() {
        for c in root.get("children").map(Json::arr).unwrap_or_default() {
            // `use` が `symbol` を指すと、写しの頭の `symbol` は描かれる
            let place = Place { copy: true, ..place };
            if c.get("localName").and_then(Json::str) == Some("symbol") {
                for c in c.get("children").map(Json::arr).unwrap_or_default() {
                    text_nodes(c, place, None, refs, out);
                }
            } else {
                text_nodes(c, place, None, refs, out);
            }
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
            drawn: true,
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
    DomDoc {
        texts,
        copies: Vec::new(),
        faces: faces.iter().map(|f| (name(f, 0), name(f, 1))).collect(),
        embedded: j.get("embedded").and_then(Json::num).unwrap_or(0.0) as u64,
    }
}

/// `dom <in.svg>… [--props a,b[,@spans]] [--chars]`：測った結果を JSON の行で、渡した順に出す（調べものの台本が読む）。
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
    chrome.guard.check(files.len())?;
    let work = std::env::temp_dir().join(format!("sumie-dom-{}", std::process::id()));
    let docs = in_turn(files.len(), &work, |i, work| measure(&chrome, Path::new(files[i]), &props, work));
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

/// 文書の測りを 1 行の JSON にする（数は 1 万分の 1 に丸める）。`use` の写しは `copies` に、文字・計算した値・書体だけを書く。
pub fn doc_json(name: &str, d: &DomDoc, chars: bool) -> String {
    let list = |v: Vec<String>| format!("[{}]", v.join(","));
    let faces = d.faces.iter().map(|(f, s)| format!("[{},{}]", quote(f), quote(s))).collect();
    let styles = |t: &DomText| list(t.styles.iter().map(|s| quote(s)).collect());
    let fonts = |t: &DomText| {
        let one = |f: &DomFont| format!("[{},{},{},{}]", quote(&f.family), quote(&f.post_script), f.web, f.glyphs);
        list(t.fonts.iter().map(one).collect())
    };
    let char_json = |c: &DomChar| nums(&[&c.start[..], &c.end, &c.extent, &[c.rotation]].concat());
    let text = |t: &DomText| {
        let mut o = format!(
            "{{\"text\":{},\"drawn\":{},\"n\":{},\"length\":{},\"bbox\":{},\"styles\":{},\"fonts\":{}",
            quote(&t.text),
            t.drawn,
            t.chars.len(),
            num(t.length),
            nums(&t.bbox),
            styles(t),
            fonts(t)
        );
        if chars {
            let _ = write!(o, ",\"chars\":{}", list(t.chars.iter().map(char_json).collect()));
        }
        o + "}"
    };
    let copy = |t: &DomText| {
        let (text, drawn) = (quote(&t.text), t.drawn);
        format!("{{\"text\":{text},\"drawn\":{drawn},\"styles\":{},\"fonts\":{}}}", styles(t), fonts(t))
    };
    format!(
        "{{\"file\":{},\"faces\":{},\"embedded\":{},\"texts\":{},\"copies\":{}}}",
        quote(name),
        list(faces),
        d.embedded,
        list(d.texts.iter().map(text).collect()),
        list(d.copies.iter().map(copy).collect())
    )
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
    fn finds_the_texts_in_the_tree() {
        let t = |id: u32, s: &str| format!("{{\"nodeId\":{id},\"nodeType\":3,\"nodeValue\":\"{s}\"}}");
        let e = |id: u32, name: &str, inner: &str| {
            format!("{{\"nodeId\":{id},\"nodeType\":1,\"localName\":\"{name}\",\"children\":[{inner}]}}")
        };
        let used = |id: u32, inner: &str| {
            format!("{{\"nodeId\":{id},\"localName\":\"use\",\"shadowRoots\":[{{\"children\":[{inner}]}}]}}")
        };
        let nested =
            e(2, "text", &[t(3, "a"), e(4, "text", &[t(5, "b"), e(6, "text", &t(7, "c"))].join(","))].join(","));
        let defs =
            [e(9, "text", &t(10, "d")), e(11, "mask", &e(12, "text", "")), used(13, &e(14, "text", ""))].join(",");
        let symbol = used(15, &e(16, "symbol", &e(17, "text", &t(18, "e"))));
        let named = "{\"nodeId\":21,\"localName\":\"text\",\"attributes\":[\"x\",\"id\",\"id\",\"r\"]}";
        let hidden = e(19, "symbol", &[&e(20, "text", ""), named].join(","));
        let all = e(1, "svg", &[nested, e(8, "defs", &defs), symbol, hidden].join(","));
        let mut out = Vec::new();
        text_nodes(&Json::parse(&all).unwrap(), Place { drawn: true, copy: false }, None, &["r"], &mut out);
        let got: Vec<_> = out
            .iter()
            .map(|t| {
                let text: String = t.nodes.iter().map(|(_, t)| t.as_str()).collect();
                (t.id as u32, t.place.drawn, t.place.copy, text)
            })
            .collect();
        let want = [
            (2, true, false, "abc"),
            (4, true, false, "bc"),
            (6, true, false, "c"),
            (9, false, false, "d"),
            (12, true, false, ""),
            (14, false, true, ""),
            (17, true, true, "e"),
            (20, false, false, ""),
            // `feImage` が引く
            (21, true, false, ""),
        ];
        assert_eq!(got, want.map(|(i, d, c, t)| (i, d, c, t.to_string())));
    }

    #[test]
    fn runs_in_turn_without_retrying() {
        let w = Path::new("x");
        assert_eq!(in_turn(20, w, |i, _| Ok(i * i)).unwrap(), (0..20).map(|i| i * i).collect::<Vec<_>>());
        assert!(in_turn(0, w, |_, _| Ok(())).unwrap().is_empty());
        // 誤りはやり直さず、そこで止まる
        let tries = std::cell::Cell::new(0);
        let third = |i: usize, _: &Path| {
            tries.set(tries.get() + 1);
            if i == 3 { Err("3".to_string()) } else { Ok(i) }
        };
        assert_eq!((in_turn(20, w, third).unwrap_err().as_str(), tries.get()), ("3", 4));
    }

    #[test]
    fn asks_chrome_to_close_itself() {
        // にせの Chrome：口が閉じるまで読み、`Browser.close` を受け取っていれば、ふつうに終わる（写しを消す）
        let dir = crate::launch::fake::Dir::new("dom");
        let body = "m=$(tr '\\0' '\\n' <&3)\ncase \"$m\" in *'\"method\":\"Browser.close\"'*) ;; *) exit 9 ;; esac";
        let exe = crate::launch::fake::chrome(&dir.0, body);
        let chrome = Chrome::fake(exe, "", crate::launch::Guard::test(&dir.0, 1));
        let work = dir.0.join("work");
        let dom = Dom::start(&chrome, &work).unwrap();
        // 本物は、頁を作る返事を受けたあとに閉じる：起きる前に閉じると、待ちのうちに起き切らず、強制終了になる
        dir.wait_for_start();
        drop(dom);
        let (log, ledger) = (dir.read("log"), dir.read("home/ledger.jsonl"));
        assert!(log.contains("end"), "閉じる頼みを受けて終わっていない：{log}{ledger}");
        assert!(!dir.0.join("home/STOP").exists() && !work.exists() && !ledger.contains("強制終了"));
    }

    #[test]
    fn gives_up_when_nobody_opens_the_pipes() {
        let dir = crate::launch::fake::Dir::new("pipes");
        let made = Command::new("mkfifo").args([dir.0.join("to"), dir.0.join("from")]).status().unwrap();
        assert!(made.success());
        let guard = crate::launch::Guard::test(&dir.0, 2);
        // 管を渡さずに起こす。動いたままのときも、すぐ終わったときも、固まらない
        for body in ["exec sleep 60", ":"] {
            let exe = crate::launch::fake::chrome(&dir.0, body);
            let mut run = guard.launch(&crate::launch::Program::new(&exe, None), Stdio::null).unwrap();
            let e = connect(&mut run, &dir.0, Duration::from_millis(300)).unwrap_err();
            assert!(e.contains("つながらない"), "{e}");
            drop(run);
            let _ = std::fs::remove_file(dir.0.join("home/STOP"));
        }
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
        // `use` の写しは、写した側から受け継ぐ書体で描く。`defs` の中は、その場所には描かない
        let body = "<defs><text id=\"a\" y=\"30\">ab</text><symbol id=\"s\"><text>c</text></symbol></defs><g style=\"font-family:Courier\"><use href=\"#a\" font-size=\"9\"/></g><use href=\"#s\" font-family=\"Arial\"/><clipPath id=\"c\"><use href=\"#a\" font-family=\"Papyrus\"/></clipPath>";
        let uses = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"40\">{body}</svg>");
        std::fs::write(&f, uses).unwrap();
        let d = measure(&chrome, &f, &["font-size"], &dir.join("work")).unwrap();
        assert_eq!(d.texts.iter().map(|t| t.drawn).collect::<Vec<_>>(), [false, false]);
        let copies: Vec<_> = d
            .copies
            .iter()
            .map(|t| (t.text.as_str(), t.drawn, t.styles[0].as_str(), t.fonts[0].family.as_str()))
            .collect();
        assert_eq!(
            copies,
            [("ab", true, "9px", "Courier"), ("c", true, "16px", "Arial"), ("ab", true, "16px", "Papyrus")]
        );
        std::fs::write(&f, svg.replace("</text>", "</text><g>")).unwrap();
        assert!(measure(&chrome, &f, &[], &dir.join("work")).unwrap_err().contains("XML"));
        assert!(!dir.join("work").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
