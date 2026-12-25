//! 絵の合否（NFR-11・ADR-267 (2)）：「大きな崩れ」の線。
//!
//! - 撮影済みの Chrome の絵がある文書は、その絵で決める：大きな差の画素（[`super::big_diffs`]）が全画素の 0.1% を超えたら不合格、
//!   それ以下でも 16/255 を超える画素が 5% を超えたら人が見る。わざと違えている所は、理由と上限を [`super::KNOWN`] に書いて外す
//!   （上限を 1 つでも超えたら認めない）
//! - 絵のない文書は resvg と同じ線で比べ、超えたら（不合格にせず）人が見る。resvg とも比べられないもの（画像を含むもの・resvg だけが
//!   断るもの）も人が見る。`KNOWN` の理由は Chrome との差なので、ここには当てない
//! - sumie だけが断るもの・大きさが resvg と違うものは、1 件でも不合格
//! - 撮影済みの絵の置き場（[`super::SHOTS`]）に絵のある文書が、今回はその絵と比べられなかったら、調べた理由を [`LOST`] に書くまで
//!   不合格。置き場はいつも読むので、間の回に何があっても忘れない。絵のない文書は、前の回（`--cache` の初めのフォルダ）では比べたのに
//!   今回は比べていないことを知らせるだけ（集まりの増減は git に、外した理由は要約に出る）

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::{Cached, Known, Outcome, Refusal};
use crate::compare::Metrics;

/// 比べられなくなった文書のうち、理由を調べたもの。
pub(super) struct Settled {
    pub path: &'static str,
    /// 要約に出た「何が起きたか」の、頭からの一部。違うことが起きたら（別の理由で外れた・SVG がまた変わった）、認めない
    pub what: &'static str,
    pub reason: &'static str,
}

impl Settled {
    fn covers(&self, path: &str, what: &str) -> bool {
        self.path == path && !self.what.is_empty() && what.starts_with(self.what)
    }
}

/// SVG を直した（撮った絵と中身が違う）・消した・外すことにしたときに足す（名前を変えただけなら [`super::MOVED`]）。
pub(super) const LOST: &[Settled] = &[];

/// 1 枚の絵と線。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// 線の内
    Within,
    /// 16/255 を超える画素が全画素の 5% を超える
    See,
    /// 大きな差の画素が全画素の 0.1% を超える
    Broken,
}

/// 線に照らす数（大きな差の画素・16/255 を超える画素・全画素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Counts {
    pub big: u64,
    pub over16: u64,
    pub n_all: u64,
}

impl Counts {
    fn new(m: &Metrics, big: u64) -> Counts {
        Counts { big, over16: m.over16, n_all: m.n_all }
    }

    /// 割り算をせずに整数で比べる（ちょうど 0.1%・ちょうど 5% は線の内）。
    fn look(self) -> Look {
        if self.big.saturating_mul(1000) > self.n_all {
            Look::Broken
        } else if self.over16.saturating_mul(20) > self.n_all {
            Look::See
        } else {
            Look::Within
        }
    }

    /// 全画素に占める割合（%）。
    pub(super) fn part(self, n: u64) -> f64 {
        if self.n_all == 0 { 0.0 } else { n as f64 / self.n_all as f64 * 100.0 }
    }

    pub(super) fn text(self) -> String {
        format!("大きな差 {:.3}%（{} 画素）・16/255 超 {:.3}%", self.part(self.big), self.big, self.part(self.over16))
    }
}

/// 1 件の合否。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Judge {
    /// 比べない（外した・両方が断る）
    Out,
    Fine,
    /// 線を超えるが、理由を書いた差（[`super::KNOWN`]）の上限の内
    Known(&'static str),
    /// 人が見て決める
    See(&'static str),
    Bad(&'static str),
}

impl Judge {
    /// `report.jsonl` の `judge` の値。
    pub(super) fn name(self) -> &'static str {
        match self {
            Judge::Out => "out",
            Judge::Fine => "fine",
            Judge::Known(_) => "known",
            Judge::See(_) => "see",
            Judge::Bad(_) => "bad",
        }
    }

    /// 一覧に並べる順（大きいほど先）。
    pub(super) fn rank(self) -> i8 {
        match self {
            Judge::Bad(_) => 3,
            Judge::See(_) => 2,
            Judge::Known(_) => 1,
            Judge::Fine => 0,
            Judge::Out => -1,
        }
    }

    pub(super) fn text(self) -> String {
        match self {
            Judge::Out => "比べない".into(),
            Judge::Fine => "線の内".into(),
            Judge::Known(r) => format!("既知の差：{r}"),
            Judge::See(r) => format!("人が見る：{r}"),
            Judge::Bad(r) => format!("不合格：{r}"),
        }
    }
}

const BROKEN: &str = "Chrome の絵と、大きな差の画素が 0.1% を超える";
const MANY: &str = "Chrome の絵と、16/255 を超える画素が 5% を超える";
const RESVG: &str = "Chrome の絵がなく、resvg と線を超える";
const NO_SHOT: &str = "Chrome の絵を使えない：";
const NOTHING: &str = "Chrome の絵がなく、resvg とも比べられない";

impl Outcome {
    /// Chrome の絵と比べた数（絵がなければ None）。
    pub(super) fn chrome_counts(&self) -> Option<Counts> {
        Some(Counts::new(self.sc.as_ref()?, self.big?))
    }

    /// resvg と比べた数。画像を含むものは比べない：Kura の設定の resvg は画像を描かないので、sumie が画像を落としても合って見える。
    pub(super) fn resvg_counts(&self) -> Option<Counts> {
        if self.images || self.image_mark {
            return None;
        }
        Some(Counts::new(self.sr.as_ref()?, self.big_r?))
    }

    /// 合否を決めた相手との数。
    pub(super) fn judged(&self) -> Option<Counts> {
        self.chrome_counts().or_else(|| self.resvg_counts())
    }

    pub(super) fn judge(&self) -> Judge {
        self.judge_with(self.known_entry())
    }

    fn judge_with(&self, known: Option<&Known>) -> Judge {
        if !self.excluded.is_empty() || self.refusal == Refusal::Both {
            return Judge::Out;
        }
        if self.refusal == Refusal::SumieOnly {
            return Judge::Bad("sumie だけが断る");
        }
        if !self.size_mismatch.is_empty() {
            return Judge::Bad("大きさが resvg と違う");
        }
        if let Some(c) = self.chrome_counts() {
            let over = match c.look() {
                Look::Within => return Judge::Fine,
                Look::Broken => Judge::Bad(BROKEN),
                Look::See => Judge::See(MANY),
            };
            return known.filter(|k| k.allows(self)).map_or(over, |k| Judge::Known(k.reason));
        }
        match self.resvg_counts().map(Counts::look) {
            Some(Look::Within) => Judge::Fine,
            Some(_) => Judge::See(RESVG),
            None => Judge::See(NOTHING),
        }
    }
}

/// 今回のすべての文書の合否。
pub(super) struct Gate<'a> {
    bad: Vec<(&'a Outcome, &'static str)>,
    see: Vec<(&'a Outcome, &'static str)>,
    known: Vec<(&'a Outcome, &'static str)>,
    /// 撮影済みの絵があるのに、今回はその絵と比べられなかったもの（道 → 何が起きたか）。不合格のものは除く
    lost: BTreeMap<&'a str, String>,
    /// 置き場に絵のない文書で、前の回は比べたのに、今回は比べていないもの（報告だけ）
    dropped: BTreeMap<&'a str, String>,
    /// 絵と比べた数・絵のないもの
    with_shot: usize,
    without: Vec<&'a Outcome>,
    /// resvg と線を超えるもの（Chrome の絵と比べたもののうち。報告だけ）
    resvg_over: usize,
    cache: &'a BTreeMap<String, Vec<Cached>>,
    /// 一部か別の集まりを流した回
    partial: bool,
    settled: &'static [Settled],
}

impl<'a> Gate<'a> {
    pub(super) fn new(
        results: &'a [Outcome],
        cache: &'a BTreeMap<String, Vec<Cached>>,
        partial: bool,
        settled: &'static [Settled],
    ) -> Gate<'a> {
        let mut g = Gate {
            bad: Vec::new(),
            see: Vec::new(),
            known: Vec::new(),
            lost: BTreeMap::new(),
            dropped: BTreeMap::new(),
            with_shot: 0,
            without: Vec::new(),
            resvg_over: 0,
            cache,
            partial,
            settled,
        };
        for o in results {
            match o.judge() {
                Judge::Out | Judge::Fine => {}
                Judge::Known(r) => g.known.push((o, r)),
                Judge::See(r) => g.see.push((o, r)),
                Judge::Bad(r) => g.bad.push((o, r)),
            }
            if o.chrome_counts().is_some() {
                g.with_shot += 1;
                g.resvg_over += usize::from(o.resvg_counts().is_some_and(|c| c.look() != Look::Within));
            }
            if !o.no_shot.is_empty() {
                g.without.push(o);
            }
        }
        let now: BTreeMap<&str, &Outcome> = results.iter().map(|o| (o.path.as_str(), o)).collect();
        for (path, copies) in cache {
            let what = match now.get(path.as_str()) {
                Some(o) => lost(o),
                None if partial => None,
                None => Some("集まりにない".to_string()),
            };
            let Some(what) = what else { continue };
            if copies.iter().any(|c| c.base && c.chrome.is_some()) {
                g.lost.insert(path, what);
            } else if copies.iter().any(|c| c.prev && c.has_verdict()) && !what.starts_with(NO_SHOT) {
                g.dropped.insert(path, what);
            }
        }
        g
    }

    /// 理由を書いてあれば、その理由。
    fn reason(&self, path: &str, what: &str) -> Option<&'static str> {
        self.settled.iter().find(|s| s.covers(path, what)).map(|s| s.reason)
    }

    fn uses(&self, s: &Settled) -> bool {
        self.lost.iter().any(|(path, what)| s.covers(path, what))
    }

    fn unsettled(&self) -> usize {
        self.lost.iter().filter(|(p, what)| self.reason(p, what).is_none()).count()
    }

    fn has(&self, kind: fn(&Cached) -> bool) -> bool {
        self.cache.values().flatten().any(kind)
    }

    /// 合否の言葉。1 件でも不合格があれば、置き場がなくても不合格。
    fn verdict(&self) -> String {
        if self.partial {
            "参考（一部か別の集まりを流した。合否には使わない）".into()
        } else if !self.bad.is_empty() || self.unsettled() > 0 {
            "不合格".into()
        } else if !self.has(|c| c.base) {
            "不確か（撮影済みの Chrome の絵の置き場がない）".into()
        } else if !self.see.is_empty() {
            format!("人が見て決める（{} 件）", self.see.len())
        } else {
            "合格".into()
        }
    }

    /// 前の回の、同じ相手との数（同じ入力・同じ倍率の写しだけ）。
    fn before(&self, o: &Outcome) -> Option<Counts> {
        let same = |c: &&Cached| c.prev && c.input == o.input && c.scale == u64::from(o.scale);
        let c = self.cache.get(&o.path)?.iter().find(same)?;
        if o.chrome_counts().is_some() { c.counts } else { c.counts_r }
    }

    fn is_new(&self, o: &Outcome) -> bool {
        self.before(o).is_some_and(|c| c.look() == Look::Within)
    }

    /// 要約の合否の節。
    pub(super) fn write(&self, s: &mut String) {
        let _ = writeln!(s, "\n## 絵の合否（NFR-11・ADR-267 (2)）：{}", self.verdict());
        let prev = self.cache.values().flatten().find(|c| c.prev);
        let _ = writeln!(s, "  前の回：{}", prev.map_or("なし".into(), |c| c.dir.display().to_string()));
        let settled = match self.lost.len().saturating_sub(self.unsettled()) {
            0 => String::new(),
            n => format!("（ほかに、理由を書いたもの {n} 件）"),
        };
        let lost = if self.has(|c| c.base) {
            format!("{} 件{settled}", self.unsettled())
        } else {
            "数えられない（置き場がない）".into()
        };
        let _ = writeln!(s, "  不合格 {} 件・撮影済みの絵と比べられなくなった {lost}", self.bad.len());
        let _ = writeln!(s, "  人が見る {} 件・既知の差 {} 件", self.see.len(), self.known.len());
        let over = || self.bad.iter().chain(&self.see).filter(|(o, _)| o.judged().is_some());
        let _ = writeln!(
            s,
            "  前の回は線の内で、新しく線を超えた {} 件・線を超えたが前の回の数がない {} 件（既知の差を除く）",
            over().filter(|(o, _)| self.is_new(o)).count(),
            over().filter(|(o, _)| self.before(o).is_none()).count()
        );
        let _ = writeln!(
            s,
            "  Chrome の絵と比べた {} 件（うち resvg と線を超える {} 件。合否にしない）・絵なし {} 件（うち resvg と比べた {} 件）",
            self.with_shot,
            self.resvg_over,
            self.without.len(),
            self.without.iter().filter(|o| o.resvg_counts().is_some()).count()
        );
        for (title, list) in [("不合格", &self.bad), ("人が見る", &self.see), ("既知の差", &self.known)] {
            if list.is_empty() {
                continue;
            }
            let _ = writeln!(s, "\n### {title}");
            for (o, why) in list {
                let counts = o.judged().map(|c| format!("・{}", c.text())).unwrap_or_default();
                let before = match (o.judged(), self.before(o)) {
                    (None, _) => String::new(),
                    (Some(_), None) => "・前の回の数がない".into(),
                    (Some(c), Some(p)) if c == p => "・前の回と同じ".into(),
                    (Some(_), Some(p)) => {
                        format!("・前の回 {}{}", p.text(), if self.is_new(o) { "（新しく超えた）" } else { "" })
                    }
                };
                let error = if o.error.is_empty() { &o.size_mismatch } else { &o.error };
                let error = if error.is_empty() { String::new() } else { format!("・{error}") };
                let _ = writeln!(s, "  {}（id {}{counts}{before}）：{why}{error}", o.path, o.id);
            }
        }
        if !self.lost.is_empty() {
            let _ = writeln!(
                s,
                "\n### 撮影済みの絵と比べられなくなった（理由を調べて `LOST` に書く。名前を変えたなら `MOVED`）"
            );
            for (path, what) in &self.lost {
                let reason = self.reason(path, what).unwrap_or("理由を書いていない");
                let _ = writeln!(s, "  {path}：{what}：{reason}");
            }
        }
        let unused: Vec<&Settled> = self.settled.iter().filter(|x| !self.uses(x)).collect();
        if !unused.is_empty() && !self.partial {
            let _ = writeln!(
                s,
                "\n### 今回は起きていない理由（書体を渡す回と渡さない回のどちらでも起きなければ、`LOST` から消す）"
            );
            for x in unused {
                let _ = writeln!(s, "  {}：{}：{}", x.path, x.what, x.reason);
            }
        }
        if !self.dropped.is_empty() {
            let _ = writeln!(
                s,
                "\n### 置き場に絵のない文書で、前の回は比べたのに今回は比べていない（合否にしない。{} 件）",
                self.dropped.len()
            );
            for (path, what) in &self.dropped {
                let _ = writeln!(s, "  {path}：{what}");
            }
        }
        if !self.without.is_empty() {
            let _ = writeln!(s, "\n### 絵なし");
            for o in &self.without {
                let _ = writeln!(s, "  {}（id {}）：{}", o.path, o.id, o.no_shot);
            }
        }
    }
}

/// 比べられなかったか Chrome の絵を使えなかったなら、何が起きたか（不合格のものは、それだけで止まるので除く）。
fn lost(o: &Outcome) -> Option<String> {
    match o.judge() {
        Judge::Bad(_) => None,
        Judge::Out if o.excluded.is_empty() => Some(o.error.clone()),
        Judge::Out => Some(format!("外した：{}", o.excluded)),
        _ if o.chrome_counts().is_none() => Some(format!("{NO_SHOT}{}", o.no_shot)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::KNOWN;
    use super::*;

    fn metrics(over8: u64, over16: u64) -> Metrics {
        Metrics { n_all: 100_000, over8, over16, ..Metrics::default() }
    }

    /// Chrome の絵と比べた 1 件（全画素 100,000）。
    fn shot(path: &str, big: u64, over16: u64) -> Outcome {
        let m = metrics(over16, over16);
        Outcome {
            path: path.into(),
            sc: Some(m.clone()),
            big: Some(big),
            sr: Some(m),
            big_r: Some(0),
            ..<_>::default()
        }
    }

    /// 絵のない 1 件。
    fn bare(path: &str, big_r: u64, over16: u64) -> Outcome {
        let sr = Some(metrics(over16, over16));
        Outcome { path: path.into(), no_shot: "写しにない".into(), sr, big_r: Some(big_r), ..<_>::default() }
    }

    /// 置き場の 1 行（`--cache` を渡さない回：前の回でもある）。
    fn kept() -> Cached {
        let chrome = Some("版".into());
        Cached { chrome, sr_pass: Some(true), sc_pass: Some(false), base: true, prev: true, ..Cached::default() }
    }

    fn cache(rows: &[(&str, Cached)]) -> BTreeMap<String, Vec<Cached>> {
        let mut out: BTreeMap<String, Vec<Cached>> = BTreeMap::new();
        for (p, c) in rows {
            out.entry(p.to_string()).or_default().push(c.clone());
        }
        out
    }

    #[test]
    fn the_lines_are_a_thousandth_and_a_twentieth() {
        let look = |big, over16| Counts { big, over16, n_all: 100_000 }.look();
        assert_eq!((look(100, 0), look(101, 0)), (Look::Within, Look::Broken));
        assert_eq!((look(0, 5000), look(0, 5001)), (Look::Within, Look::See));
        assert_eq!(look(101, 90_000), Look::Broken, "崩れが先");
        // 小さい絵でも割り算の丸めに依らない
        assert_eq!(Counts { big: 1, over16: 1, n_all: 1000 }.look(), Look::Within);
        assert_eq!(Counts { big: 1, over16: 1, n_all: 999 }.look(), Look::Broken);
        assert_eq!(Counts { big: 0, over16: 0, n_all: 0 }.look(), Look::Within);
    }

    #[test]
    fn a_shot_decides_and_resvg_only_asks_a_person() {
        assert_eq!(shot("a", 100, 5000).judge(), Judge::Fine);
        assert_eq!(shot("a", 101, 0).judge(), Judge::Bad(BROKEN));
        assert_eq!(shot("a", 0, 5001).judge(), Judge::See(MANY));
        // Chrome と合えば、resvg とどれだけ違ってもよい
        assert_eq!(Outcome { big_r: Some(90_000), ..shot("a", 0, 0) }.judge(), Judge::Fine);
        // 絵がなければ、resvg と超えても不合格にしない
        assert_eq!(bare("a", 100, 5000).judge(), Judge::Fine);
        assert_eq!(bare("a", 101, 0).judge(), Judge::See(RESVG));
        assert_eq!(bare("a", 0, 5001).judge(), Judge::See(RESVG));
        // resvg とも比べられないものを、黙って通さない
        assert_eq!(Outcome { images: true, ..bare("a", 0, 0) }.judge(), Judge::See(NOTHING));
        let refused = Outcome { refusal: Refusal::ResvgOnly, sr: None, big_r: None, ..bare("a", 0, 0) };
        assert_eq!(refused.judge(), Judge::See(NOTHING));
        // 画像を落とした sumie と、画像を描かない resvg が合っても、線の内とは言わない
        assert_eq!(Outcome { image_mark: true, ..bare("a", 0, 0) }.judge(), Judge::See(NOTHING));
        assert_eq!(Outcome { image_mark: true, images: true, ..shot("a", 0, 0) }.judge(), Judge::Fine);
    }

    #[test]
    fn refusals_and_sizes_fail_and_excluded_documents_do_not_count() {
        let o = shot("a", 0, 0);
        assert!(matches!(Outcome { refusal: Refusal::SumieOnly, ..o.clone() }.judge(), Judge::Bad(_)));
        assert!(matches!(Outcome { size_mismatch: "1×1".into(), ..o.clone() }.judge(), Judge::Bad(_)));
        assert_eq!(Outcome { refusal: Refusal::Both, ..o.clone() }.judge(), Judge::Out);
        assert_eq!(Outcome { excluded: "印：ub".into(), ..o }.judge(), Judge::Out);
    }

    #[test]
    fn recorded_differences_have_limits() {
        let known = Known { path: "a", reason: "わけ", sc_max: 0.10, sr_max: 0.20, flat_max: 3, big_max: 500 };
        let judge = |o: Outcome| o.judge_with(Some(&known));
        assert_eq!(judge(shot("a", 500, 10_000)), Judge::Known("わけ"));
        assert_eq!(judge(shot("a", 0, 10_000)), Judge::Known("わけ"));
        assert_eq!(judge(shot("a", 100, 5000)), Judge::Fine, "線の内なら既知の差と数えない");
        // 上限を 1 つでも超えれば、認めない
        assert_eq!(judge(shot("a", 501, 0)), Judge::Bad(BROKEN));
        assert_eq!(judge(shot("a", 500, 10_001)), Judge::Bad(BROKEN));
        assert_eq!(judge(shot("a", 0, 10_001)), Judge::See(MANY));
        let sr = |over8| Outcome { sr: Some(metrics(over8, 0)), ..shot("a", 500, 0) };
        assert_eq!(judge(sr(20_000)), Judge::Known("わけ"));
        assert_eq!(judge(sr(20_001)), Judge::Bad(BROKEN), "Chrome との数が同じでも、resvg から離れれば別の崩れ");
        let flat = |flat_max| Outcome { sc: Some(Metrics { flat_max, ..metrics(0, 0) }), ..shot("a", 500, 0) };
        assert_eq!((judge(flat(3)), judge(flat(4))), (Judge::Known("わけ"), Judge::Bad(BROKEN)));
        // 理由は Chrome との差なので、絵がなければ、resvg との差が小さくても当てない
        assert_eq!(judge(bare("a", 101, 101)), Judge::See(RESVG));
        // 一覧は道で引く
        let k = KNOWN.iter().find(|k| k.big_max > 100).unwrap();
        assert_eq!(shot(k.path, 101, 0).judge(), Judge::Known(k.reason));
        assert_eq!(shot(k.path, k.big_max + 1, 0).judge(), Judge::Bad(BROKEN));
    }

    #[test]
    fn verdicts_need_every_document_that_has_a_shot() {
        let base = cache(&[("a", kept()), ("b", kept())]);
        let verdict = |r: &[Outcome], c: &BTreeMap<_, _>, partial| Gate::new(r, c, partial, &[]).verdict();
        let with_b = |b: Outcome| verdict(&[shot("a", 0, 0), b], &base, false);
        assert_eq!(with_b(shot("b", 0, 0)), "合格");
        assert_eq!(with_b(shot("b", 0, 5001)), "人が見て決める（1 件）");
        // 新しい文書の絵がないだけなら、合否は変わらない
        assert_eq!(verdict(&[shot("a", 0, 0), shot("b", 0, 0), bare("c", 0, 0)], &base, false), "合格");
        // 集まりから消えた・外した・両方が断る・絵を使えなくなった
        assert_eq!(verdict(&[shot("a", 0, 0)], &base, false), "不合格");
        assert_eq!(with_b(Outcome { excluded: "NotYet：Text".into(), ..shot("b", 0, 0) }), "不合格");
        assert_eq!(with_b(Outcome { refusal: Refusal::Both, ..shot("b", 0, 0) }), "不合格");
        assert_eq!(with_b(bare("b", 0, 0)), "不合格");
        // 置き場がなければ、不合格とは言えても、合格とは言わない（前の回だけでは、絵のある文書がそろっているか分からない）
        assert!(verdict(&[shot("a", 0, 0)], &BTreeMap::new(), false).starts_with("不確か"));
        let prev = cache(&[("a", Cached { base: false, ..kept() })]);
        assert!(verdict(&[shot("a", 0, 0)], &prev, false).starts_with("不確か"));
        assert_eq!(verdict(&[shot("a", 101, 0)], &prev, false), "不合格");
        // 一部の回では、流していない文書を数えず、不合格とも言わない
        let part = [shot("a", 101, 0)];
        let gate = Gate::new(&part, &base, true, &[]);
        assert!(gate.verdict().starts_with("参考") && gate.lost.is_empty() && gate.bad.len() == 1);
    }

    /// 忘れないのは、置き場に絵のある文書だけ。前の回だけが比べた文書は知らせ、絵を借りるフォルダにしかない文書は数えない。
    #[test]
    fn only_documents_with_shots_are_remembered() {
        let what = |o: &[Outcome], c: Cached| {
            let cache = cache(&[("a", c)]);
            let gate = Gate::new(o, &cache, false, &[]);
            let first = |m: &BTreeMap<&str, String>| m.values().next().cloned().unwrap_or_default();
            assert_eq!(gate.unsettled(), gate.lost.len());
            (first(&gate.lost), first(&gate.dropped))
        };
        let two = |a: &str, b: &str| (a.to_string(), b.to_string());
        let excluded = [Outcome { excluded: "印".into(), ..bare("a", 0, 0) }];
        let prev = Cached { base: false, ..kept() };
        let lent = Cached { prev: false, ..prev.clone() };
        // `compare` の行には、細かい基準の合否がない
        for c in [kept(), Cached { prev: false, ..kept() }, Cached { sr_pass: None, sc_pass: None, ..kept() }] {
            assert_eq!(what(&[], c.clone()), two("集まりにない", ""));
            assert_eq!(what(&excluded, c.clone()), two("外した：印", ""));
            assert_eq!(what(&[bare("a", 0, 0)], c), two("Chrome の絵を使えない：写しにない", ""));
        }
        // 置き場でも、絵のなかった文書は同じ扱い
        for c in [prev, Cached { chrome: None, sc_pass: None, ..kept() }] {
            assert_eq!(what(&[], c.clone()), two("", "集まりにない"));
            assert_eq!(what(&excluded, c.clone()), two("", "外した：印"));
            assert_eq!(what(&[bare("a", 0, 0)], c.clone()), two("", ""));
            assert_eq!(what(&excluded, Cached { sr_pass: None, sc_pass: None, ..c }), two("", ""));
        }
        assert_eq!((what(&[], lent.clone()), what(&excluded, lent)), (two("", ""), two("", "")));
        // 不合格のものは、2 重に数えない
        assert_eq!(what(&[Outcome { refusal: Refusal::SumieOnly, ..bare("a", 0, 0) }], kept()), two("", ""));
    }

    /// 理由は、文書と「何が起きたか」の両方が合うときだけ効く。
    #[test]
    fn a_reason_covers_only_what_happened() {
        const SETTLED: &[Settled] = &[
            Settled {
                path: "a", what: "Chrome の絵を使えない：中身が違う（いま 12", reason: "直した"
            },
            Settled { path: "b", what: "", reason: "空は効かない" },
        ];
        let base = cache(&[("a", kept())]);
        let run = |o: Outcome| {
            let o = [o];
            let gate = Gate::new(&o, &base, false, SETTLED);
            let mut s = String::new();
            gate.write(&mut s);
            (gate.verdict(), s)
        };
        let changed = |to: &str| Outcome { no_shot: format!("中身が違う（いま {to}）"), ..bare("a", 0, 0) };
        let (verdict, s) = run(changed("12"));
        assert_eq!(verdict, "合格");
        assert!(
            s.contains("比べられなくなった 0 件（ほかに、理由を書いたもの 1 件）") && s.contains("（いま 12）：直した"),
            "{s}"
        );
        let unused = |s: &str| s.split("### ").find(|x| x.starts_with("今回は起きていない理由")).unwrap().to_string();
        assert!(!unused(&s).contains("直した") && unused(&s).contains("空は効かない"), "{s}");
        let (verdict, s) = run(changed("34"));
        assert_eq!(verdict, "不合格");
        assert!(unused(&s).contains("直した"), "{s}");
        assert!(s.contains("比べられなくなった 1 件\n") && s.contains("（いま 34）：理由を書いていない"), "{s}");
        assert_eq!(run(Outcome { excluded: "NotYet：Text".into(), ..changed("12") }).0, "不合格");
        assert_eq!(run(Outcome { refusal: Refusal::Both, ..changed("12") }).0, "不合格");
        assert_eq!(run(Outcome { size_mismatch: "1×1".into(), ..changed("12") }).0, "不合格");
        assert_eq!(Gate::new(&[], &cache(&[("b", kept())]), false, SETTLED).unsettled(), 1);
        assert!(LOST.iter().all(|s| !s.what.is_empty() && !s.reason.is_empty()));
    }

    #[test]
    fn the_summary_tells_new_from_old() {
        let counts = |big, over16| Some(Counts { big, over16, n_all: 100_000 });
        let row = |counts, counts_r| Cached { counts, counts_r, scale: 1, ..kept() };
        let base = cache(&[
            ("a", row(counts(0, 0), counts(900, 0))),
            ("b", row(counts(200, 0), None)),
            ("c", row(counts(0, 6000), None)),
            ("e", Cached { chrome: None, sc_pass: None, ..row(None, counts(700, 0)) }),
        ]);
        let results: Vec<Outcome> =
            [shot("a", 200, 0), shot("b", 300, 0), shot("c", 0, 6000), bare("d", 0, 0), bare("e", 700, 0)]
                .into_iter()
                .map(|o| Outcome { scale: 1, ..o })
                .collect();
        let write = |c: &BTreeMap<_, _>| {
            let mut s = String::new();
            Gate::new(&results, c, false, &[]).write(&mut s);
            s
        };
        let s = write(&base);
        for want in [
            "ADR-267 (2)）：不合格\n  前の回：",
            "  不合格 2 件・撮影済みの絵と比べられなくなった 0 件\n  人が見る 2 件・既知の差 0 件\n",
            "新しく線を超えた 1 件・線を超えたが前の回の数がない 0 件（",
            "絵と比べた 3 件（うち resvg と線を超える 1 件。合否にしない）・絵なし 2 件（うち resvg と比べた 2 件）",
            "a（id 0・大きな差 0.200%（200 画素）・16/255 超 0.000%・前の回 大きな差 0.000%（0 画素）・16/255 超 0.000%（新しく超えた）",
            "b（id 0・大きな差 0.300%（300 画素）・16/255 超 0.000%・前の回 大きな差 0.200%（200 画素）・16/255 超 0.000%）",
            "c（id 0・大きな差 0.000%（0 画素）・16/255 超 6.000%・前の回と同じ）",
            "e（id 0・大きな差 0.700%（700 画素）・16/255 超 0.000%・前の回と同じ）",
            "d（id 0）：写しにない",
        ] {
            assert!(s.contains(want), "{want}\n{s}");
        }
        // 入力か倍率の違う写しの数とは比べない
        for other in
            [Cached { input: "x".into(), ..row(counts(0, 0), None) }, Cached { scale: 2, ..row(counts(0, 0), None) }]
        {
            let s = write(&cache(&[("a", other)]));
            assert!(s.contains("新しく線を超えた 0 件・線を超えたが前の回の数がない 4 件"), "{s}");
        }
        // 比べる相手がなければ、0 件とは書かない
        let s = write(&BTreeMap::new());
        assert!(s.contains("前の回：なし\n") && s.contains("比べられなくなった 数えられない"), "{s}");
    }
}
