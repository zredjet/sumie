//! カスタムプロパティ（`--x`）と、`var()`・`attr()`・`env()` の展開（CSS Variables 1・CSS Values 5 §7.7・§9。M7 の前倒し）。
//!
//! どの宣言が勝つかは展開する中身に依らないので、カスケードは今のまま流し、`var()` などのある宣言は「展開を待つ」印
//! （[`WIDE_PENDING`]）で置く。このモジュールは、そのあとに文書の順で 1 度たどり、受け継いだカスタムプロパティの組の下で値を
//! 展開して、ふつうの指定の値の表にする。
//!
//! - [`Vars`]：宣言ごとに 1 度だけ読む、`var()`・`attr()`・`env()` の場所・名前の番号・代わりの値の範囲。書き方の壊れた宣言はここで落ちる
//! - [`expand`]：要素ごとに、勝ったカスタムプロパティを解き（輪は強く結ばれた組ごとに壊れた値）、待っている宣言を展開して確かめる
//! - `attr()` は宣言の効く要素の属性を引く（[`typed`]）。`type(…)` の属性の値の中も展開するので、属性もカスタムプロパティと同じ
//!   表で解く（輪も同じ）。`attr()` から来た `url()` は使えない
//! - 展開の結果がもとの文字の 1 続きの範囲なら、写さずにその範囲を指す。写すのは断片が 2 つ以上のときだけで、同じ断片の並びは 1 度
//!   だけ書く
//! - 上限：1 つの値は [`SUBST_CHARS`]（超えたら、その値だけ壊れた値。Chrome と同じ境）、写したバイトの合計は
//!   `Limits::expanded_bytes`（超えたら断る）
//! - `use` の中身は `use` の場所の値を受け継ぐ：違う値で使うたびに、参照先の部分木を展開し直す（[`copies`]）
//! - CSS のプロパティでない長さの属性は、カスケードに入れずに集めておき、節の行の後ろに展開した値を足す（[`attrs`]）
//! - 使うときに壊れた値は `unset`。sumie が読まない書き方に展開された値は、直に書いたときと同じに、次に弱い宣言へ戻る
//!
//! 再帰しない（鎖・輪・代わりの値の入れ子は積み上げでたどる）。

use crate::budget::Budget;
use crate::cost;
use crate::css::lex::{Kind, Lexer, closer, decode, ident_is};
use crate::css::select::utf8_pub;
use crate::error::{Error, Resource};
use crate::mem::{Frozen, Interner, MVec, Memo, Plain, lower_bound_try, stable_sort};
use crate::report::WarningKind;
use crate::style::cascade::{
    Acc, Board, Custom, EXPANDED, FontRec, Marks, NestedSize, ORIGIN_ATTR, ORIGIN_RULE, SRC_INPUT, SRC_SHEET,
    SRC_STORE, SRC_SUBST, Specified, UNSURE_REGISTERED, VERTICAL_SIZE, WIDE_INITIAL, WIDE_NONE, WIDE_PENDING,
    WIDE_REVERT_LAYER, WIDE_UNSET, Warn, decl_rec, first_node, wide_code,
};
use crate::style::props::{self, PropertyId, prop};
use crate::style::shadow::{ABSENT, ShadowRoot, UseRoot};
use crate::style::valid::{Ctx, Late, late, valid, wide};
use crate::values::{MathAt, Values};
use crate::xml::lex::{SUBST_NAMES, ScanMeter, Span};
use crate::xml::{NONE, NS_NONE, Node, XmlDoc};

mod attrs;
mod copies;
mod data;
mod typed;

use copies::{Plan, Tables};
use data::DataMemo;
use typed::{AttrType, ENV_NONE};

pub(crate) use attrs::{ATTR_FIRST, AttrVars, ListItems, ServerLink, attr_name};
pub(crate) use copies::{UseLink, Uses};

/// 1 つの値（カスタムプロパティの値と、展開したあとの宣言の値）の長さの上限（UTF-16 の単位。つなぎ目の `/**/` は数えない）。
/// 版に入る。Chrome と同じ境。
const SUBST_CHARS: u64 = 1 << 21;

/// 断片のつなぎ目に書く空の注釈（前後の字句が合わさらないように）。
const JOINT: &[u8] = b"/**/";

/// 宣言の読みの結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Declared {
    /// 展開する関数がない（プレゼンテーション属性だけ）
    Plain,
    /// 書き方が壊れている（宣言ごと捨てる）
    Bad,
    /// 表に入れた宣言の番号と、値の終わりの `!important`（プレゼンテーション属性だけが読む）
    Decl { no: u32, important: bool },
}

/// 表に入れた宣言。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VarDecl {
    /// 値（前後の空白と `!important` を除いた範囲）
    value: Span,
    /// 値の中の展開する関数（[`Vars::refs`] の番号の範囲）
    refs: Span,
    /// 警告の位置
    pos: u32,
    /// カスタムプロパティなら名前の番号、ほかはプロパティの番号
    id: u32,
    src: u8,
    /// 値の全体が全体の言葉（カスタムプロパティだけ。`WIDE_*`）
    wide: u8,
    /// `HAS_*`・[`WARNED`]
    flags: u8,
    pad: u8,
}

impl Plain for VarDecl {}

/// [`VarDecl::flags`]：値の自分の字に、全体の言葉がある（展開した値が全体の言葉になりうるのは、この印のある宣言だけ：カスタム
/// プロパティの値が全体の言葉になることはない）。
const HAS_WIDE: u8 = 1;
/// [`VarDecl::flags`]：値の自分の字に `revert-layer` がある。
const HAS_REVERT_LAYER: u8 = 2;
/// [`VarDecl::flags`]：値の終わりに `!important` がある。
const HAS_IMPORTANT: u8 = 4;
/// [`VarDecl::flags`]：もう警告を出した。
const WARNED: u8 = 8;

/// 値の中の `var()`・`attr()`・`env()`。書いた順（外の関数が、その代わりの値の中のものより先）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VarRef {
    /// 関数の全体の範囲
    at: Span,
    /// 代わりの値の範囲（前後の空白を除く）
    fallback: Span,
    /// 名前の番号（`env()` なら `ENV_*`）
    name: u32,
    /// この関数の後ろの、最初の展開する関数の番号（代わりの値の中を飛ばす）
    skip: u32,
    /// 代わりの値があるか（[`HAS_FALLBACK`]。`var(--x,)` の空の代わりの値も「ある」）・関数（`IS_*`）・同じ属性を引く `attr()` の代わりの
    /// 値の中か（[`IS_AGAIN`]）・`attr()` の型の番号 ＋ 1（[`TYPE_SHIFT`] から。型がなければ 0）
    how: u32,
}

impl Plain for VarRef {}

impl VarRef {
    const NONE: VarRef =
        VarRef { at: Span { start: 0, end: 0 }, fallback: Span { start: 0, end: 0 }, name: NONE, skip: NONE, how: 0 };

    fn has_fallback(&self) -> bool {
        self.how & HAS_FALLBACK != 0
    }

    fn call(&self) -> u32 {
        self.how & (IS_ATTR | IS_ENV)
    }
}

const HAS_FALLBACK: u32 = 1;
const IS_VAR: u32 = 0;
const IS_ATTR: u32 = 2;
const IS_ENV: u32 = 4;
const IS_AGAIN: u32 = 8;
const TYPE_SHIFT: u32 = 4;

/// 読んでいるかっこ。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Open {
    /// 展開する関数の番号（ほかのかっこなら NONE）
    var: u32,
    /// 閉じのかっこの種類（`css::lex::Kind`）
    closer: u8,
    /// 展開する関数の読みの段（`AT_*`）
    at: u8,
    pad: [u8; 2],
}

impl Plain for Open {}

/// [`Open::at`]：名前の前、`attr()` の名前の後ろ、`env()` の名前か番号の後ろ、`,` か閉じのかっこの前、代わりの値の頭（まだ字句が
/// ない）、代わりの値の中。
const AT_NAME: u8 = 0;
const AT_TYPE: u8 = 1;
const AT_INDEX: u8 = 2;
const AT_END: u8 = 3;
const AT_FALLBACK: u8 = 4;
const AT_VALUE: u8 = 5;

/// 何の値として読むか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Custom,
    Property,
    Attribute,
    /// `attr()` で引く属性の値
    Data,
}

/// 展開する関数のある宣言とカスタムプロパティの表。同じ宣言（置き場・範囲・名前）は 1 度だけ読んで、同じ番号を使う（影の木を照らし
/// 直すときも）。
pub(crate) struct Vars<'b> {
    budget: &'b Budget<'b>,
    names: Interner<'b, u8>,
    decls: MVec<'b, VarDecl>,
    refs: MVec<'b, VarRef>,
    /// `attr()` の型
    types: MVec<'b, AttrType>,
    /// 名前の番号ごとの、代わりの値を読んでいる `attr()` の番号（いちばん外のもの。閉じたものや古いものは、`refs` を見れば分かる）
    around: MVec<'b, u32>,
    /// 宣言の鍵 → 番号（[`NONE`] なら書き方が壊れている）
    seen: Memo<'b, u32>,
    /// `@property` で登録した名前の印（名前の番号ごと。後ろの番号はない）
    registered: MVec<'b, u8>,
    /// 一時の置き場：escape を解いた名前と、開いているかっこ
    name: MVec<'b, u8>,
    open: MVec<'b, Open>,
}

/// カスタムプロパティの鍵の印（名前の番号に足す）。
const CUSTOM_KEY: u32 = 1 << 31;
/// `attr()` で引く属性の名前の頭に付ける字（カスタムプロパティの名前と分ける）。
const ATTR_MARK: u8 = b'@';

impl<'b> Vars<'b> {
    pub(crate) fn new(budget: &'b Budget<'b>) -> Vars<'b> {
        Vars {
            budget,
            names: Interner::new(budget),
            decls: MVec::new(budget),
            refs: MVec::new(budget),
            types: MVec::new(budget),
            around: MVec::new(budget),
            seen: Memo::new(budget),
            registered: MVec::new(budget),
            name: MVec::new(budget),
            open: MVec::new(budget),
        }
    }

    /// カスタムプロパティの宣言 `no` の名前の番号。
    pub(crate) fn name(&self, no: u32) -> u32 {
        self.decls.get(no as usize).map_or(NONE, |d| d.id)
    }

    /// 展開したら `revert-layer` になりうる宣言か。
    pub(crate) fn reverts(&self, no: u32) -> bool {
        self.decls.get(no as usize).is_some_and(|d| d.flags & HAS_REVERT_LAYER != 0)
    }

    /// 名前がカスタムプロパティ（`--` で始まり、続きがある。escape は解く）なら、その番号。
    pub(crate) fn custom_name(&mut self, s: &[u8], name: Span, escaped: bool) -> Result<Option<u32>, Error> {
        self.budget.spend(cost::OP_STEP)?;
        let dashed = |n: &[u8]| n.starts_with(b"--") && n.len() > 2;
        if !escaped {
            let n = name.of(s);
            return Ok(if dashed(n) { Some(self.names.number(n)?.0) } else { None });
        }
        self.name.clear();
        self.decoded(s, name)?;
        Ok(if dashed(self.name.as_slice()) { Some(self.names.number(self.name.as_slice())?.0) } else { None })
    }

    /// 名前の escape を解いて [`Vars::name`] に足す。
    fn decoded(&mut self, s: &[u8], name: Span) -> Result<(), Error> {
        for c in decode(s, name) {
            self.budget.spend(cost::decode(1))?;
            let (utf8, n) = utf8_pub(c);
            self.name.append_slice(utf8.get(..n).unwrap_or(&[]))?;
        }
        Ok(())
    }

    /// `attr()` で引く属性の名前の番号。
    fn attr_name(&mut self, s: &[u8], name: Span) -> Result<u32, Error> {
        self.name.clear();
        self.name.push(ATTR_MARK)?;
        self.decoded(s, name)?;
        Ok(self.names.number(self.name.as_slice())?.0)
    }

    /// `attr()` で引く属性 `name`（番号）の値。
    fn data(&mut self, s: &[u8], src: u8, value: Span, name: u32, pos: u32) -> Result<Declared, Error> {
        self.enroll(s, src, value, What::Data, name, pos)
    }

    /// `@property` で登録した名前 `name` に印を付ける。
    pub(crate) fn register(&mut self, s: &[u8], name: Span, escaped: bool) -> Result<(), Error> {
        let Some(no) = self.custom_name(s, name, escaped)? else { return Ok(()) };
        let need = (no as usize).saturating_add(1);
        if self.registered.len() < need {
            self.registered.resize_to(need, 0)?;
        }
        if let Some(x) = self.registered.get_mut(no as usize) {
            *x = UNSURE_REGISTERED;
        }
        Ok(())
    }

    /// カスタムプロパティ `name`（番号）の宣言。
    pub(crate) fn custom(&mut self, s: &[u8], src: u8, value: Span, name: u32, pos: u32) -> Result<Declared, Error> {
        self.enroll(s, src, value, What::Custom, name, pos)
    }

    /// 展開する関数のあるふつうの宣言。
    pub(crate) fn property(
        &mut self,
        s: &[u8],
        src: u8,
        value: Span,
        id: PropertyId,
        pos: u32,
    ) -> Result<Declared, Error> {
        self.enroll(s, src, value, What::Property, u32::from(id), pos)
    }

    /// プレゼンテーション属性の値（展開する関数がなければ [`Declared::Plain`]）。
    pub(crate) fn attribute(
        &mut self,
        s: &[u8],
        src: u8,
        value: Span,
        id: PropertyId,
        pos: u32,
    ) -> Result<Declared, Error> {
        if !has_subst(s, value, self.budget)? {
            return Ok(Declared::Plain);
        }
        self.enroll(s, src, value, What::Attribute, u32::from(id), pos)
    }

    fn enroll(&mut self, s: &[u8], src: u8, value: Span, what: What, id: u32, pos: u32) -> Result<Declared, Error> {
        let mark = if matches!(what, What::Custom | What::Data) { CUSTOM_KEY } else { 0 };
        let known = self.seen.get(&[u32::from(src), value.start, value.end, id | mark])?;
        let no = match known {
            Some(no) => no,
            None => {
                let no = self.read_decl(s, src, value, what, id, pos)?;
                self.seen.put(no)?;
                no
            }
        };
        Ok(match self.decls.get(no as usize) {
            Some(d) => Declared::Decl { no, important: d.flags & HAS_IMPORTANT != 0 },
            None => Declared::Bad,
        })
    }

    /// 宣言を読んで表に入れ、番号を返す（書き方が壊れていれば NONE）。
    fn read_decl(&mut self, s: &[u8], src: u8, value: Span, what: What, id: u32, pos: u32) -> Result<u32, Error> {
        let from = self.refs.len();
        let whole =
            if matches!(what, What::Custom | What::Data) { wide_code(wide(s, value, self.budget)?) } else { WIDE_NONE };
        let Some((value, flags)) = self.scan_value(s, value, what)? else {
            self.refs.truncate(from);
            return Ok(NONE);
        };
        let no = u32::try_from(self.decls.len()).ok().filter(|&n| n < CUSTOM_KEY);
        let no = no.ok_or_else(|| self.budget.too_large())?;
        let refs = Span { start: from as u32, end: self.refs.len() as u32 };
        self.decls.push(VarDecl { value, refs, pos, id, src, wide: whole, flags, pad: 0 })?;
        Ok(no)
    }

    /// 値の字句を 1 度読んで、展開する関数を `refs` に足す。値の範囲（前後の空白と、属性の終わりの `!important` を除く）と印を返す。書き方
    /// が壊れていれば None：壊れた文字列と url、組の合わない閉じ、値と代わりの値の深さ 0 の `;`・`!`、展開する関数の名前と型の誤り、
    /// ふつうのプロパティの値の、ほかの字句と並んだ深さ 0 の `{…}`。終わりで閉じていないかっこは閉じているとみる。
    fn scan_value(&mut self, s: &[u8], value: Span, what: What) -> Result<Option<(Span, u8)>, Error> {
        let budget = self.budget;
        let mut lex = Lexer::over(s, value, budget);
        let mut flags = 0u8;
        // 空白でない字句の、初めの始まりと最後の終わり
        let mut first: Option<u32> = None;
        let mut end = value.start;
        // 深さ 0 の成分の数と、その中に `{…}` があるか
        let mut parts = 0u32;
        let mut braces = false;
        // 属性の終わりの `!`（1）と `important`（2）
        let mut bang = 0u8;
        self.open.clear();
        loop {
            let t = lex.next()?;
            match t.kind {
                Kind::Eof => break,
                Kind::Whitespace => continue,
                Kind::BadString | Kind::BadUrl => return Ok(None),
                _ => {}
            }
            if bang != 0 {
                if bang == 1 && t.kind == Kind::Ident && ident_is(s, t.inner, t.escaped, b"important") {
                    bang = 2;
                    continue;
                }
                return Ok(None);
            }
            let top = self.open.last().copied();
            if let Some(o) = top.filter(|o| o.var != NONE && o.at <= AT_END) {
                end = t.span.end;
                if !self.header(s, &t, o, &mut lex)? {
                    return Ok(None);
                }
                continue;
            }
            // 深さ 0（値か代わりの値の頭の段）
            let level = top.is_none_or(|o| o.var != NONE);
            if level && t.kind == Kind::Semicolon {
                return Ok(None);
            }
            if level && t.is_delim(b'!') {
                if top.is_some() || what != What::Attribute {
                    return Ok(None);
                }
                bang = 1;
                continue;
            }
            if first.is_none() {
                first = Some(t.span.start);
            }
            if matches!(t.kind, Kind::RParen | Kind::RBracket | Kind::RBrace) {
                if top.is_none_or(|o| o.closer != t.kind as u8) {
                    return Ok(None);
                }
                self.close_call(s, t.span.end, end);
                end = t.span.end;
                continue;
            }
            if let Some(o) = top.filter(|o| o.at == AT_FALLBACK && o.var != NONE) {
                if let Some(r) = self.refs.get_mut(o.var as usize) {
                    r.fallback.start = t.span.start;
                }
                if let Some(o) = self.open.last_mut() {
                    o.at = AT_VALUE;
                }
            }
            if top.is_none() {
                parts = parts.saturating_add(1);
                braces |= t.kind == Kind::LBrace;
            }
            if t.kind == Kind::Ident {
                if ident_is(s, t.inner, t.escaped, b"revert-layer") {
                    flags |= HAS_WIDE | HAS_REVERT_LAYER;
                } else if [b"inherit".as_slice(), b"initial", b"unset", b"revert"]
                    .iter()
                    .any(|w| ident_is(s, t.inner, t.escaped, w))
                {
                    flags |= HAS_WIDE;
                }
            }
            if let Some(c) = closer(t.kind) {
                let mut o = Open { var: NONE, closer: c as u8, at: AT_VALUE, pad: [0; 2] };
                if t.kind == Kind::Function
                    && let Some(how) = call_of(s, &t)
                {
                    o.var = self.refs.len() as u32;
                    o.at = AT_NAME;
                    let none = Span { start: 0, end: 0 };
                    let at = Span { start: t.span.start, end: value.end };
                    self.refs.push(VarRef { at, fallback: none, name: NONE, skip: NONE, how })?;
                }
                self.open.push(o)?;
            }
            end = t.span.end;
        }
        // 閉じていないかっこは、値の終わりで閉じる
        while let Some(o) = self.open.last().copied() {
            budget.spend(cost::OP_STEP)?;
            if o.var != NONE && o.at == AT_NAME {
                return Ok(None);
            }
            self.close_call(s, value.end, end);
        }
        if bang == 1 || (braces && parts > 1 && !matches!(what, What::Custom | What::Data)) {
            return Ok(None);
        }
        if bang == 2 {
            flags |= HAS_IMPORTANT;
        }
        let start = first.unwrap_or(value.start);
        Ok(Some((trimmed(s, start, end, false), flags)))
    }

    /// 展開する関数 `o` の、代わりの値の前の字句 `t` を読む（`type(…)` なら `lex` を後ろまで進める）。書き方の誤りなら偽。
    fn header(
        &mut self,
        s: &[u8],
        t: &crate::css::lex::Token,
        o: Open,
        lex: &mut Lexer<'_, '_>,
    ) -> Result<bool, Error> {
        let call = self.refs.get(o.var as usize).map_or(IS_VAR, VarRef::call);
        let set = |x: &mut Vars<'b>, f: &dyn Fn(&mut VarRef)| {
            if let Some(r) = x.refs.get_mut(o.var as usize) {
                f(r);
            }
        };
        let at = match (o.at, t.kind) {
            (AT_NAME, Kind::Ident) => {
                let (name, at) = match call {
                    IS_ATTR => (self.attr_name(s, t.inner)?, AT_TYPE),
                    IS_ENV => (typed::env_of(s, t), AT_INDEX),
                    _ => match self.custom_name(s, t.inner, t.escaped)? {
                        Some(name) => (name, AT_END),
                        None => return Ok(false),
                    },
                };
                let again = call == IS_ATTR && self.is_within(name);
                set(self, &|r| {
                    r.name = name;
                    r.how |= if again { IS_AGAIN } else { 0 };
                });
                at
            }
            (AT_TYPE | AT_INDEX | AT_END, Kind::Comma) => {
                set(self, &|r| {
                    r.how |= HAS_FALLBACK;
                    r.fallback = Span { start: t.span.end, end: t.span.end };
                });
                if call == IS_ATTR {
                    self.enter_fallback(o.var)?;
                }
                AT_FALLBACK
            }
            (AT_TYPE | AT_INDEX | AT_END, Kind::RParen) => {
                self.close_call(s, t.span.end, t.span.start);
                return Ok(true);
            }
            // 番号の付いた名前には、どれも値がない
            (AT_INDEX, Kind::Number) if t.flag && t.value >= 0.0 => {
                set(self, &|r| r.name = ENV_NONE);
                AT_INDEX
            }
            (AT_TYPE, _) => {
                let Some(ty) = AttrType::read(s, t, lex)? else { return Ok(false) };
                self.types.push(ty)?;
                let no = u32::try_from(self.types.len()).ok().filter(|&n| n < 1 << 28);
                let no = no.ok_or_else(|| self.budget.too_large())?;
                set(self, &|r| r.how |= no << TYPE_SHIFT);
                AT_END
            }
            _ => return Ok(false),
        };
        if let Some(o) = self.open.last_mut() {
            o.at = at;
        }
        Ok(true)
    }

    /// 属性 `name`（番号）を引く `attr()` の、代わりの値を読んでいるか。
    fn is_within(&self, name: u32) -> bool {
        let no = self.around.get(name as usize).copied().unwrap_or(NONE);
        let r = self.refs.get(no as usize);
        r.is_some_and(|r| r.name == name && r.call() == IS_ATTR && r.has_fallback() && r.skip == NONE)
    }

    /// `attr()`（番号 `no`）の代わりの値を読み始める。
    fn enter_fallback(&mut self, no: u32) -> Result<(), Error> {
        let name = self.refs.get(no as usize).map_or(NONE, |r| r.name);
        if self.is_within(name) {
            return Ok(());
        }
        let names = self.names.len();
        if self.around.len() < names {
            self.around.resize_to(names, NONE)?;
        }
        if let Some(x) = self.around.get_mut(name as usize) {
            *x = no;
        }
        Ok(())
    }

    /// `attr()` の型（書いていなければ None）。
    fn type_of(&self, r: &VarRef) -> Option<AttrType> {
        let no = (r.how >> TYPE_SHIFT).checked_sub(1)?;
        self.types.get(no as usize).copied()
    }

    /// いちばん内のかっこを `at` で閉じる（`end` は、その前の字句の終わり）。
    fn close_call(&mut self, s: &[u8], at: u32, end: u32) {
        let next = self.refs.len() as u32;
        if let Some(o) = self.open.pop()
            && let Some(r) = self.refs.get_mut(o.var as usize)
        {
            r.at.end = at;
            r.skip = next;
            if o.at == AT_VALUE {
                r.fallback = trimmed(s, r.fallback.start, end, true);
            }
        }
    }
}

/// 値か代わりの値の範囲 `start..end` の終わりから、escape の後ろの空白を落とす（`gre\65 ` の空白は字句の一部だが、値の終わりの空白でも
/// ある）。落とすのは文字のままなので、後ろに ` n` が続けば、その空白が escape に食われて `green` になる（Chrome と同じ）。空白そのものを
/// 表す `\ ` は、値では残し、代わりの値（`fallback`）では落とす（Chrome 159 で測った）。
fn trimmed(s: &[u8], start: u32, end: u32, fallback: bool) -> Span {
    let end = end.max(start);
    let at = |back: u32| end.checked_sub(back).filter(|&k| k >= start).and_then(|k| s.get(k as usize)).copied();
    // 最後の字句は空白でないので、空白で終わるのは escape だけ（後ろの改行は、CR と LF の 2 字のことがある）
    let n = match (at(2), at(1)) {
        (Some(b'\r'), Some(b'\n')) => 2,
        (Some(b'\\'), Some(b' ' | b'\t')) if !fallback => 0,
        (_, Some(b' ' | b'\t' | b'\n' | b'\r')) => 1,
        _ => 0,
    };
    Span { start, end: end.saturating_sub(n) }
}

/// 字句 `t` が展開する関数なら、その印（`IS_*`）。
fn call_of(s: &[u8], t: &crate::css::lex::Token) -> Option<u32> {
    let k = SUBST_NAMES.iter().position(|n| ident_is(s, t.inner, t.escaped, n))?;
    [IS_VAR, IS_ATTR, IS_ENV].get(k).copied()
}

/// 展開する関数のあるふつうの宣言の値の書き方が正しいか（表に入れない。`@supports` の条件が使う）。
pub(crate) fn well_formed(s: &[u8], value: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    Ok(Vars::new(budget).scan_value(s, value, What::Property)?.is_some())
}

/// カスタムプロパティの宣言の、値の書き方が正しいか（名前の escape は解く。カスタムプロパティの名前でなければ None）。
pub(crate) fn custom_well_formed(
    s: &[u8],
    d: &crate::css::decl::Decl,
    budget: &Budget<'_>,
) -> Result<Option<bool>, Error> {
    // ほかの名前では手間を払わない（カスタムプロパティのない文書の手間を変えない）
    if !crate::css::lex::dashed(s, d.name, d.name_escaped != 0) {
        return Ok(None);
    }
    let budget = budget_ref(budget);
    let mut vars = Vars::new(budget);
    if vars.custom_name(s, d.name, d.name_escaped != 0)?.is_none() {
        return Ok(None);
    }
    Ok(Some(vars.scan_value(s, d.value, What::Custom)?.is_some()))
}

/// 値 `range` に展開する関数があるか（CSS の字句で見る）。
pub(crate) fn has_subst(s: &[u8], range: Span, budget: &Budget<'_>) -> Result<bool, Error> {
    let budget = budget_ref(budget);
    let mut lex = Lexer::over(s, range, budget);
    loop {
        let t = lex.next()?;
        match t.kind {
            Kind::Eof => return Ok(false),
            Kind::Function if call_of(s, &t).is_some() => return Ok(true),
            _ => {}
        }
    }
}

fn budget_ref<'a>(b: &'a Budget<'_>) -> &'a Budget<'a> {
    b
}

/// カスタムプロパティの、ある場所での値。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VarVal {
    span: Span,
    /// 範囲の中の、つなぎ目の注釈のバイト数
    joints: u32,
    src: u8,
    /// 値があるか（書いていない・`initial`・壊れたなら 0）
    set: u8,
    /// 値の分からない条件の規則に依るか
    unsure: u8,
    /// [`HAS_URL`]・[`IS_LOOPED`]
    marks: u8,
}

impl Plain for VarVal {}

/// [`VarVal::marks`]：`attr()` から来た `url()` がある（使えない）。
const HAS_URL: u8 = 1;
/// [`VarVal::marks`]：`attr()` で引く属性の値が、属性どうしの輪で壊れた（代わりの値の中の `var()` も壊れる。Chrome と同じ）。
const IS_LOOPED: u8 = 2;

impl VarVal {
    const NONE: VarVal =
        VarVal { span: Span { start: 0, end: 0 }, joints: 0, src: SRC_INPUT, set: 0, unsure: 0, marks: 0 };
}

/// 要素に入る前の値（出るときに戻す）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Undo {
    name: u32,
    val: VarVal,
}

impl Plain for Undo {}

/// 中を見ている要素。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VarElem {
    node: u32,
    /// 入る前の、戻す記録の長さ
    undo: u32,
    /// CSS の箱のプロパティの効く印（[`Marks::bits`]）
    bits: u32,
    /// 入る前の組の番号（[`Expander::env`]）
    env: u32,
}

impl Plain for VarElem {}

/// 要素で勝ったカスタムプロパティを解く途中（`order`・`low` は Tarjan の強く結ばれた組の番号）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Local {
    name: u32,
    /// 今の宣言と、戻る候補の終わり（要素のカスタムプロパティの並びの中の位置）。`attr()` で引く属性なら、宣言の番号と [`DATA`]
    at: u32,
    end: u32,
    order: u32,
    low: u32,
    /// `IS_*`
    state: u32,
    val: VarVal,
}

impl Plain for Local {}

/// [`Local::end`]：`attr()` で引く属性。
const DATA: u32 = u32::MAX;

/// [`Local::state`]：まだ、途中（輪の組が決まるまで）、済み。
const IS_NEW: u32 = 0;
const IS_OPEN: u32 = 1;
const IS_DONE: u32 = 2;

/// 展開している値の、読んでいる所。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Frame {
    /// 解いているカスタムプロパティ（[`Local`] の番号。ふつうの宣言なら NONE）
    local: u32,
    /// 今の範囲（値の全体か代わりの値）の、次に写す位置と終わり
    pos: u32,
    end: u32,
    /// 次の `var()` と、今の範囲の `var()` の終わり
    next: u32,
    last: u32,
    /// この値の断片と、外の範囲の始まり
    parts: u32,
    outer: u32,
    /// 自分の字の置き場
    src: u8,
    /// 壊れたか（自分自身を引いた属性の値なら [`IS_LOOPED`] も）
    broken: u8,
    /// 分からない条件の規則の値か、登録した名前を使った
    unsure: u8,
    /// `attr()` の代わりの値の中か（[`HAS_URL`]：中の `url()` は使えない）・輪で壊れた属性の代わりの値の中か（[`IS_LOOPED`]：中の
    /// `var()` は壊れる）
    within: u8,
}

impl Plain for Frame {}

/// 代わりの値を読み終えたら戻る所。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Outer {
    pos: u32,
    end: u32,
    next: u32,
    last: u32,
    within: u32,
}

impl Plain for Outer {}

/// 展開した値の断片。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct VarPart {
    span: Span,
    joints: u32,
    src: u8,
    /// [`HAS_URL`]
    marks: u8,
    pad: [u8; 2],
}

impl Plain for VarPart {}

/// 断片の並びをつないだ値の覚え。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Joined {
    span: Span,
    joints: u32,
}

impl Plain for Joined {}

/// 展開する関数 1 つの答え。
enum CallValue {
    Value(VarVal),
    /// 値がない（代わりの値へ。なければ壊れた値）
    Missing,
    /// 先にこの [`Local`] を解く
    Need(u32),
    /// 輪で壊れた属性（代わりの値へ。その中の `var()` も壊れる）
    Looped,
    /// 輪（代わりの値は見ない）
    Cycle,
}

/// 展開した値の確かめの覚え。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Checked {
    /// 宣言ごとに求めるもの（[`Expander::recs`] の番号。なければ NONE）
    rec: u32,
    wide: u8,
    /// `CHECK_*`
    result: u8,
    pad: [u8; 2],
}

impl Plain for Checked {}

/// [`Checked::result`]：正しい値、壊れた値、sumie が読まない値。
const CHECK_OK: u8 = 0;
const CHECK_BAD: u8 = 1;
const CHECK_UNREAD: u8 = 2;

/// 展開を待つ行。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Wait {
    /// 宣言の番号
    decl: u32,
    /// 決める行（[`Expander::rows`] の番号）
    row: u32,
    /// 今の候補と、候補の終わり（要素の指定の値の並びの中の位置）
    at: u32,
    end: u32,
    /// ここまでに値の分からない条件に依ったか
    unsure: u32,
}

impl Plain for Wait {}

/// 宣言を展開した結果。
enum Outcome {
    /// 決まった値（`prop` は宣言のプロパティ）
    Spec(Specified, Option<FontRec>),
    /// `revert-layer`：下の層の候補へ
    RevertLayer,
    /// sumie が読まない値：次に弱い候補へ
    Unread,
}

/// 長さの属性を展開した結果。
enum AttrLength {
    Value(VarVal),
    /// 使うときに壊れた値（0）
    Broken,
    /// sumie が読まない値（直に書いたときと同じ：読む側が、書いてある属性を読めない値とみる）
    Unread(VarVal),
}

/// カスタムプロパティの値の決まり方。
enum Solved {
    Val(VarVal),
    /// 親の値
    Inherit,
    /// 下の層の宣言へ
    RevertLayer,
}

/// [`Expander::walk`] が止まった所。
enum Step {
    /// 値の終わりまで来た
    Done,
    /// 先にこのカスタムプロパティ（[`Local`] の番号）を解く
    Need(u32),
}

/// 描くと決まるまで溜めておく警告（`use` で入ったときだけ描く所の、使うときに壊れた宣言）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct Hush {
    /// 表の行（[`Table`] の番号）
    at: u32,
    decl: u32,
}

impl Plain for Hush {}

/// 展開を待つ表。
#[derive(Clone, Copy)]
struct Table<'t> {
    specs: &'t [Specified],
    levels: &'t [u32],
    index: &'t [u32],
    customs: &'t [Custom],
    custom_index: &'t [u32],
}

impl<'t> Table<'t> {
    fn of(raw: &'t Acc<'_>) -> Table<'t> {
        Table {
            specs: raw.specs.as_slice(),
            levels: raw.levels.as_slice(),
            index: raw.index.as_slice(),
            customs: raw.customs.as_slice(),
            custom_index: raw.custom_index.as_slice(),
        }
    }

    /// `at` 番目の節の、指定の値の範囲と、写しに現れない印（[`ABSENT`] か 0）。
    fn range(&self, at: usize) -> (usize, usize, u32) {
        let a = self.index.get(at).copied().unwrap_or(0);
        let b = self.index.get(at.saturating_add(1)).copied().unwrap_or(0);
        ((a & !ABSENT) as usize, (b & !ABSENT) as usize, a & ABSENT)
    }

    fn customs(&self, at: usize) -> &'t [Custom] {
        let a = self.custom_index.get(at).copied().unwrap_or(0) as usize;
        let b = self.custom_index.get(at.saturating_add(1)).copied().unwrap_or(0) as usize;
        self.customs.get(a..b).unwrap_or(&[])
    }
}

/// 展開の入力（文書と値の置き場）。
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) doc: &'a XmlDoc,
    pub(crate) input: &'a [u8],
    pub(crate) sheet: &'a [u8],
    /// `var()` のある長さの属性
    pub(crate) attrs: &'a AttrVars<'a>,
    /// 文字だけに効く値も持つか
    pub(crate) text: bool,
    /// 表示の領域の単位を読めるか
    pub(crate) viewport: bool,
    /// 写すバイトの合計の上限（`Limits::expanded_bytes`）
    pub(crate) limit: u64,
}

/// 展開を待つ影の木の表。
pub(crate) struct ShadowTable<'t, 'b> {
    /// 影の根（節の昇順）
    pub(crate) roots: &'t [ShadowRoot],
    pub(crate) raw: &'t Acc<'b>,
    /// 影の根の外の親の、CSS の箱の印（分からなければ全部の位）
    pub(crate) outer: u8,
}

/// 展開した表。
pub(crate) struct Expanded<'b> {
    pub(crate) doc: Acc<'b>,
    /// 影の木の表（影の木の計画のものと、`use` の写し）と、その根（節の昇順）・`use` ごとの影の根（文脈・節の順）
    pub(crate) shadow: Acc<'b>,
    pub(crate) roots: MVec<'b, ShadowRoot>,
    pub(crate) uses: MVec<'b, UseRoot>,
    /// `use` の写しを足したか
    pub(crate) copied: bool,
    /// 展開した文字の置き場（`SRC_SUBST`）
    pub(crate) text: MVec<'b, u8>,
}

/// 展開を待つ表 `raw`（文書）と `shadow`（影の木）を解く。影の木の中身は、参照先の書いてある場所で受け継ぐ組から始める。そのあと、
/// 違う値で使う `use` の中身を写す。
pub(crate) fn expand<'b>(
    source: Source<'_>,
    vars: Vars<'b>,
    raw: &mut Acc<'b>,
    shadow: Option<ShadowTable<'_, 'b>>,
    uses: &Uses<'_>,
    budget: &'b Budget<'b>,
) -> Result<Expanded<'b>, Error> {
    let warns = core::mem::replace(&mut raw.warns, MVec::new(budget));
    Expander::new(source, vars, budget)?.expand_all(raw, warns, shadow.as_ref(), uses)
}

/// 根の要素だけを解く（文書の大きさを先に決めるため）。表と、展開した文字を返す。
pub(crate) fn expand_root<'b>(
    source: Source<'_>,
    vars: Vars<'b>,
    raw: &Acc<'b>,
    budget: &'b Budget<'b>,
) -> Result<(Acc<'b>, MVec<'b, u8>), Error> {
    Expander::new(source, vars, budget)?.expand_first(raw)
}

/// [`Expander::hushed`] の番号：文書の表と、影の木の表。
const HUSH_DOC: usize = 0;
const HUSH_CONTENT: usize = 1;

struct Expander<'a, 'b> {
    source: Source<'a>,
    vars: Vars<'b>,
    budget: &'b Budget<'b>,
    /// 名前の番号ごとの、今の場所の値
    vals: MVec<'b, VarVal>,
    /// 戻す記録
    undo: MVec<'b, Undo>,
    /// 中を見ている要素（外から内）
    elems: MVec<'b, VarElem>,
    /// 名前の番号ごとの、今の要素の [`Local`] の番号 ＋ 1（なければ 0）
    local_of: MVec<'b, u32>,
    locals: MVec<'b, Local>,
    /// 解いている途中の [`Local`]（輪の組が決まるまで。Tarjan の積み上げ）
    pending: MVec<'b, u32>,
    frames: MVec<'b, Frame>,
    outer: MVec<'b, Outer>,
    parts: MVec<'b, VarPart>,
    /// 展開した文字の置き場と、その前に書いた断片の並びの覚え
    text: MVec<'b, u8>,
    joined: Memo<'b, Joined>,
    /// `attr()` の値の覚え
    data_memo: DataMemo<'b>,
    /// 見ている要素と、[`Expander::locals`] にある、その属性の数
    node: u32,
    /// `node` の `width`・`height` を上書きする `use`（なければ NONE）
    sizes: u32,
    data: u32,
    /// 決まった値の `0px` の置き場（まだ書いていなければ空）
    zero: Span,
    /// 読まない部分を置き換えた写し（[`late`]）
    swap: MVec<'b, u8>,
    key: MVec<'b, u32>,
    /// 長い断片の UTF-16 の長さの覚え
    units: Memo<'b, u32>,
    checked: Memo<'b, Checked>,
    recs: MVec<'b, FontRec>,
    /// まとめを長い名前に分ける欄
    board: Board<'b>,
    /// 今の要素の行（`prop` が [`DEAD`] なら書かない）
    rows: MVec<'b, Specified>,
    waits: MVec<'b, Wait>,
    later: MVec<'b, Wait>,
    /// 使うときに壊れた値の警告（宣言ごとに 1 度）
    warns: MVec<'b, Warn>,
    /// 警告を溜める所（描く所なら None：すぐに出す）と、溜めた警告（表の行の順）
    quiet: Option<usize>,
    hushed: [MVec<'b, Hush>; 2],
    /// 今の表の行と、その表（影の木の計画の根の番号か、文書の表なら NONE）
    at: u32,
    ctx: u32,
    /// 展開を待つ表（根だけを解くときはない）
    tables: Option<Tables<'a>>,
    /// 今の場所の組の番号（値が変わるたびに変わる。はじめは 0、文書の節 `i` で変われば `i + 1`、ほかは [`Expander::next_env`]）
    env: u32,
    next_env: u32,
    /// 節ごとの、[`Expander::elems`] にある数（写しを作る間だけ）
    busy: MVec<'b, u32>,
}

/// 書かない行の印（[`Expander::rows`] の `prop`）。
const DEAD: PropertyId = PropertyId::MAX;

impl<'a, 'b> Expander<'a, 'b> {
    fn new(source: Source<'a>, vars: Vars<'b>, budget: &'b Budget<'b>) -> Result<Expander<'a, 'b>, Error> {
        let names = vars.names.len();
        let mut vals = MVec::with_capacity(budget, names)?;
        vals.resize_to(names, VarVal::NONE)?;
        let mut local_of = MVec::with_capacity(budget, names)?;
        local_of.resize_to(names, 0u32)?;
        Ok(Expander {
            source,
            vars,
            budget,
            vals,
            undo: MVec::new(budget),
            elems: MVec::new(budget),
            local_of,
            locals: MVec::new(budget),
            pending: MVec::new(budget),
            frames: MVec::new(budget),
            outer: MVec::new(budget),
            parts: MVec::new(budget),
            text: MVec::new(budget),
            joined: Memo::new(budget),
            data_memo: DataMemo::new(budget),
            node: NONE,
            sizes: NONE,
            data: 0,
            zero: Span { start: 0, end: 0 },
            swap: MVec::new(budget),
            key: MVec::new(budget),
            units: Memo::new(budget),
            checked: Memo::new(budget),
            recs: MVec::new(budget),
            board: Board::new(source.text, false, budget)?,
            rows: MVec::new(budget),
            waits: MVec::new(budget),
            later: MVec::new(budget),
            warns: MVec::new(budget),
            quiet: None,
            hushed: [MVec::new(budget), MVec::new(budget)],
            at: 0,
            ctx: NONE,
            tables: None,
            env: 0,
            next_env: (source.doc.nodes.len() as u32).saturating_add(1),
            busy: MVec::new(budget),
        })
    }

    /// `parent` の中に戻る（`base` より外の要素は出ない）。出た要素の足した値を戻す。
    fn leave(&mut self, parent: u32, base: usize) -> Result<(), Error> {
        while self.elems.len() > base {
            let Some(&e) = self.elems.last() else { break };
            if e.node == parent {
                break;
            }
            self.budget.spend(cost::OP_STEP)?;
            self.elems.pop();
            self.env = e.env;
            if let Some(x) = self.busy.get_mut(e.node as usize) {
                *x = x.saturating_sub(1);
            }
            while self.undo.len() > e.undo as usize {
                self.budget.spend(cost::OP_STEP)?;
                let Some(u) = self.undo.pop() else { break };
                if let Some(v) = self.vals.get_mut(u.name as usize) {
                    *v = u.val;
                }
            }
        }
        Ok(())
    }

    /// 影の根 `r` の部分木を、今の場所の値から始めて解く。
    fn root(&mut self, r: &ShadowRoot, shadow: &ShadowTable<'_, 'b>, out: &mut Acc<'b>) -> Result<(), Error> {
        let base = self.elems.len();
        let table = Table::of(shadow.raw);
        let doc = self.source.doc;
        let nodes = doc.nodes.as_slice().get(r.node as usize..r.end as usize).unwrap_or(&[]);
        for (k, n) in nodes.iter().enumerate() {
            self.budget.spend(cost::OP_STEP)?;
            self.leave(n.parent, base)?;
            let outer = if self.elems.len() > base { 0 } else { shadow.outer };
            let at = (r.index as usize).saturating_add(k);
            self.element(r.node.saturating_add(k as u32), n, table, at, outer, None, out)?;
        }
        out.index.push(out.specs.len() as u32)?;
        self.leave(NONE, base)
    }

    /// 節 `i` に入って、勝ったカスタムプロパティ `customs` を今の値にする。値が変われば、組の番号を `env`（なければ新しい番号）に
    /// する。
    fn enter(&mut self, i: u32, customs: &[Custom], env: Option<u32>) -> Result<(), Error> {
        let before = VarElem { node: i, undo: self.undo.len() as u32, bits: 0, env: self.env };
        self.see(i)?;
        self.customs(customs)?;
        if self.undo.len() > before.undo as usize {
            self.env = env.unwrap_or(self.next_env);
            if env.is_none() {
                self.next_env = self.next_env.saturating_add(1);
            }
        }
        if let Some(x) = self.busy.get_mut(i as usize) {
            *x = x.saturating_add(1);
        }
        self.elems.push(before)
    }

    /// 節 `i`（表の `at` 番目）に入って、指定の値を解く。`outer` は影の根の外の親の箱の印（文書と、影の根の中の親は見ている
    /// 要素から引く）。
    #[allow(clippy::too_many_arguments, reason = "節の文脈をまとめて渡す")]
    fn element(
        &mut self,
        i: u32,
        n: &Node,
        table: Table<'_>,
        at: usize,
        outer: u8,
        env: Option<u32>,
        out: &mut Acc<'b>,
    ) -> Result<(), Error> {
        let (a, b, absent) = table.range(at);
        out.index.push(out.specs.len() as u32 | absent)?;
        let parent = match self.elems.last() {
            Some(e) if e.node == n.parent && outer == 0 => e.bits as u8,
            _ => outer,
        };
        self.at = at as u32;
        self.enter(i, table.customs(at), env)?;
        if a < b {
            self.properties(
                i,
                n,
                table.specs.get(a..b).unwrap_or(&[]),
                table.levels.get(a..b).unwrap_or(&[]),
                parent,
                out,
            )?;
        }
        if absent == 0 { self.lengths(i, out) } else { Ok(()) }
    }

    /// 節 `i` の指定の値 `specs`（`levels` はその層）を解いて `out` に足す（`parent` は親の箱の印）。
    fn properties(
        &mut self,
        i: u32,
        n: &Node,
        specs: &[Specified],
        levels: &[u32],
        parent: u8,
        out: &mut Acc<'b>,
    ) -> Result<(), Error> {
        self.resolve_rows(specs, levels)?;
        let mut marks = Marks::new(i, n, self.source.input, parent);
        for s in self.rows.as_slice() {
            self.budget.spend(cost::OP_STEP)?;
            if s.prop != DEAD {
                let spec = Specified { node: i, ..*s };
                out.registered |= spec.pad[1] & UNSURE_REGISTERED != 0;
                marks.add(self.board.shorthands(), &spec, &mut out.unsure, &mut out.nested);
                out.specs.push(spec)?;
            }
        }
        if let Some(w) = marks.warning(n) {
            out.warns.push(w)?;
        }
        if let Some(e) = self.elems.last_mut() {
            e.bits = u32::from(marks.bits);
        }
        Ok(())
    }

    /// [`expand_root`] の本体。
    #[inline(never)]
    fn expand_first(mut self, raw: &Acc<'b>) -> Result<(Acc<'b>, MVec<'b, u8>), Error> {
        let mut out = Acc::new(NONE, NestedSize::EMPTY, self.budget);
        if let Some(n) = self.source.doc.nodes.as_slice().first() {
            self.element(0, n, Table::of(raw), 0, 0, Some(1), &mut out)?;
        }
        out.index.push(out.specs.len() as u32)?;
        Ok((out, self.text))
    }

    /// [`expand`] の本体。`warns` はカスケードの警告（後ろに足す）。
    #[inline(never)]
    fn expand_all(
        mut self,
        raw: &'a Acc<'b>,
        warns: MVec<'b, Warn>,
        shadow: Option<&'a ShadowTable<'_, 'b>>,
        uses: &'a Uses<'_>,
    ) -> Result<Expanded<'b>, Error> {
        let budget = self.budget;
        let mut plan = Plan::new(&self.source, raw, shadow.map(|s| s.raw), uses, budget)?;
        let bases = shadow.map_or(&[][..], |s| s.roots);
        let tables = Tables { doc: Table::of(raw), content: shadow.map(|s| Table::of(s.raw)), bases, uses };
        self.tables = Some(tables);
        let mut doc = Acc { warns, ..Acc::new(raw.unsure, raw.nested, budget) };
        let mut content = Acc::new(NONE, NestedSize::EMPTY, budget);
        self.expand_doc(&mut plan, tables, shadow, &mut doc, &mut content)?;
        doc.index.push(doc.specs.len() as u32)?;
        self.quiet = None;
        let (roots, uses) = self.copies(&plan, tables, shadow.map_or(0, |s| s.outer), &mut content)?;
        doc.warns.append_slice(self.warns.as_slice())?;
        Ok(Expanded { doc, shadow: content, copied: roots.len() > bases.len(), roots, uses, text: self.text })
    }

    /// 文書の節を順に解いて `doc` に足す。影の根は、参照先の節の前に解いて `content` に足す。
    #[inline(never)]
    fn expand_doc(
        &mut self,
        plan: &mut Plan<'b>,
        t: Tables<'_>,
        shadow: Option<&ShadowTable<'_, 'b>>,
        doc: &mut Acc<'b>,
        content: &mut Acc<'b>,
    ) -> Result<(), Error> {
        let mut next = 0usize;
        for (i, n) in self.source.doc.nodes.as_slice().iter().enumerate() {
            self.budget.spend(cost::OP_STEP)?;
            self.leave(n.parent, 0)?;
            while let Some(r) = t.bases.get(next).filter(|r| r.node as usize <= i) {
                self.ctx = next as u32;
                next = next.saturating_add(1);
                if let Some(s) = shadow {
                    self.quiet = Some(HUSH_CONTENT);
                    self.root(r, s, content)?;
                }
            }
            let i = i as u32;
            self.quiet = if plan.is_shown(i) { None } else { Some(HUSH_DOC) };
            self.ctx = NONE;
            self.element(i, n, t.doc, i as usize, 0, Some(i.saturating_add(1)), doc)?;
            if plan.wanted {
                plan.env.push(self.env)?;
            }
        }
        Ok(())
    }

    /// `attr()` の引く要素を `node` にする（前の要素の属性の値を忘れる）。
    fn see(&mut self, node: u32) -> Result<(), Error> {
        self.node = node;
        self.forget()
    }

    /// 解いた属性の値を忘れる。
    fn forget(&mut self) -> Result<(), Error> {
        if self.data == 0 {
            return Ok(());
        }
        self.data = 0;
        for l in self.locals.as_slice() {
            self.budget.spend(cost::OP_STEP)?;
            if let Some(x) = self.local_of.get_mut(l.name as usize) {
                *x = 0;
            }
        }
        self.locals.clear();
        Ok(())
    }

    /// 節 `i` の、展開する関数のある長さの属性を展開して `out` に足す。`use` の幅と高さは、受け取る参照先の要素に入った組で展開する（Chrome は
    /// 参照先の写しの属性にして解く）。
    fn lengths(&mut self, i: u32, out: &mut Acc<'b>) -> Result<(), Error> {
        let attrs = self.source.attrs;
        let mut inside = false;
        for a in attrs.of(i) {
            self.budget.spend(cost::OP_STEP)?;
            if a.of_target != 0
                && !inside
                && let Some(t) = &self.tables
                && let Some((target, customs)) = t.sized(&self.source, self.ctx, i, self.budget)?
            {
                self.sizes = i;
                self.enter(target, customs, None)?;
                inside = true;
            }
            let mut unsure = 0u8;
            let (value, src, wide) = match a.decl {
                // 並びの中の、展開する関数のない項
                NONE => (a.value, a.src, WIDE_NONE),
                no => match self.length(no, &mut unsure)? {
                    AttrLength::Value(v) => (v.span, v.src, WIDE_NONE),
                    AttrLength::Broken => (Span { start: 0, end: 0 }, SRC_INPUT, WIDE_UNSET),
                    // 並びの項は、読めない値のまま渡す（読む側が並びの全体を捨てる）
                    AttrLength::Unread(v) if a.is_item() => (v.span, v.src, WIDE_NONE),
                    AttrLength::Unread(_) => continue,
                },
            };
            if unsure != 0 {
                out.unsure = first_node(out.unsure, i);
                out.registered |= unsure & UNSURE_REGISTERED != 0;
            }
            let pad = [0, unsure, EXPANDED];
            out.specs.push(Specified { node: i, value, prop: a.id as u16, src, origin: ORIGIN_ATTR, wide, pad })?;
        }
        if !inside {
            return Ok(());
        }
        self.sizes = NONE;
        self.leave(i, 0)?;
        self.see(i)
    }

    /// 長さの属性の宣言 `no` の、今の値での値。値の分からない条件に依れば `unsure` に印を足す。
    fn length(&mut self, no: u32, unsure: &mut u8) -> Result<AttrLength, Error> {
        let (val, seen) = self.substituted(no)?;
        *unsure |= seen;
        let Some(v) = val else { return Ok(AttrLength::Broken) };
        let c = self.check_value(v, Some(ATTR_FIRST), ORIGIN_ATTR)?;
        Ok(match (c.result, c.wide) {
            (CHECK_OK, WIDE_NONE) => AttrLength::Value(v),
            (CHECK_UNREAD, _) => AttrLength::Unread(v),
            _ => AttrLength::Broken,
        })
    }

    // ---- カスタムプロパティ ----

    /// 要素で勝ったカスタムプロパティ `list`（名前の番号の順。同じ名前の後ろは戻る候補）を解いて、今の値にする。
    fn customs(&mut self, list: &[Custom]) -> Result<(), Error> {
        if list.is_empty() {
            return Ok(());
        }
        self.locals.clear();
        for (k, c) in list.iter().enumerate() {
            self.budget.spend(cost::OP_STEP)?;
            let end = (k as u32).saturating_add(1);
            if let Some(l) = self.locals.last_mut().filter(|l| l.name == c.name) {
                l.end = end;
                continue;
            }
            self.locals.push(Local {
                name: c.name,
                at: k as u32,
                end,
                order: 0,
                low: 0,
                state: IS_NEW,
                val: VarVal::NONE,
            })?;
            if let Some(x) = self.local_of.get_mut(c.name as usize) {
                *x = self.locals.len() as u32;
            }
        }
        let mut order = 0u32;
        for k in 0..self.locals.len() {
            self.budget.spend(cost::OP_STEP)?;
            if self.locals.get(k).is_some_and(|l| l.state == IS_NEW) {
                self.solve(k as u32, list, &mut order)?;
            }
        }
        for k in 0..self.locals.len() {
            self.budget.spend(cost::OP_STEP)?;
            let Some(&l) = self.locals.get(k) else { continue };
            if l.end == DATA {
                continue;
            }
            if let Some(x) = self.local_of.get_mut(l.name as usize) {
                *x = 0;
            }
            let Some(v) = self.vals.get_mut(l.name as usize) else { continue };
            if *v != l.val {
                self.undo.push(Undo { name: l.name, val: *v })?;
                *v = l.val;
            }
        }
        // カスタムプロパティとの輪で壊れた属性の値も、ふつうの宣言では解き直す
        self.forget()
    }

    /// 宣言 `no` を頭から読む所。
    fn frame(&self, no: u32, local: u32, unsure: u8) -> Frame {
        let parts = self.parts.len() as u32;
        let outer = self.outer.len() as u32;
        let (src, broken, within) = (SRC_INPUT, 0, 0);
        let mut f = Frame { local, pos: 0, end: 0, next: 0, last: 0, parts, outer, src, broken, unsure, within };
        if let Some(d) = self.vars.decls.get(no as usize).filter(|d| d.wide == WIDE_NONE) {
            f = Frame { pos: d.value.start, end: d.value.end, next: d.refs.start, last: d.refs.end, src: d.src, ..f };
        }
        f
    }

    /// カスタムプロパティ `k`（[`Local`] の番号）と、それが指す名前を解く。輪（強く結ばれた組。自分を指すものも）は全部を壊れた値に
    /// する。壊れた値でも残りの `var()` を見続ける（その先の輪も輪）。
    fn solve(&mut self, k: u32, list: &[Custom], order: &mut u32) -> Result<(), Error> {
        self.open_name(k, list, order)?;
        while let Some(&f) = self.frames.last() {
            let mut f = f;
            let step = self.walk(&mut f)?;
            if let Some(x) = self.frames.last_mut() {
                *x = f;
            }
            if let Step::Need(j) = step {
                self.open_name(j, list, order)?;
                continue;
            }
            let Some(&l) = self.locals.get(f.local as usize) else { break };
            let alone = l.low == l.order && self.pending.last() == Some(&f.local);
            let mut val = VarVal { unsure: f.unsure, ..VarVal::NONE };
            if alone && f.broken == 0 {
                let decl = if l.end == DATA { l.at } else { list.get(l.at as usize).map_or(NONE, |c| c.decl) };
                match self.solved(&f, decl)? {
                    // 全体の言葉の属性の値は、壊れた値
                    Solved::Inherit | Solved::RevertLayer if l.end == DATA => {}
                    Solved::Val(v) => val = VarVal { unsure: f.unsure, ..v },
                    Solved::Inherit => val = self.inherited(l.name, f.unsure),
                    Solved::RevertLayer => {
                        let at = l.at.saturating_add(1);
                        if at < l.end
                            && let Some(c) = list.get(at as usize)
                        {
                            // 戻った先の宣言を、同じ名前の値として読み直す
                            self.parts.truncate(f.parts as usize);
                            let next = self.frame(c.decl, f.local, f.unsure | c.unsure as u8);
                            if let Some(l) = self.locals.get_mut(f.local as usize) {
                                l.at = at;
                            }
                            if let Some(x) = self.frames.last_mut() {
                                *x = next;
                            }
                            continue;
                        }
                        val = self.inherited(l.name, f.unsure);
                    }
                }
            }
            self.parts.truncate(f.parts as usize);
            self.frames.pop();
            if let Some(outer) = self.frames.last()
                && let Some(o) = self.locals.get_mut(outer.local as usize)
            {
                o.low = o.low.min(l.low);
            }
            if l.low != l.order {
                // 組の頭に着いてから決まる（値の分からない条件の印だけを渡す）
                if let Some(x) = self.locals.get_mut(f.local as usize) {
                    x.val.unsure = f.unsure;
                }
                continue;
            }
            // 組の頭：組の全部が決まる（2 つ以上なら輪で、どれも壊れた値）
            let mut unsure = val.unsure;
            let mut at = self.pending.len();
            let mut data = true;
            while let Some(k) = at.checked_sub(1)
                && let Some(&j) = self.pending.get(k)
            {
                self.budget.spend(cost::OP_STEP)?;
                at = k;
                let Some(x) = self.locals.get(j as usize) else { continue };
                unsure |= x.val.unsure;
                data &= x.end == DATA;
                if j == f.local {
                    break;
                }
            }
            let looped = f.broken & IS_LOOPED != 0 || self.pending.len().saturating_sub(at) > 1;
            if looped && data {
                val.marks = IS_LOOPED;
            }
            for k in at..self.pending.len() {
                self.budget.spend(cost::OP_STEP)?;
                let Some(&j) = self.pending.get(k) else { continue };
                if let Some(x) = self.locals.get_mut(j as usize) {
                    x.state = IS_DONE;
                    x.val = VarVal { unsure, ..val };
                }
            }
            self.pending.truncate(at);
        }
        Ok(())
    }

    /// 親から受け継ぐ値。
    fn inherited(&self, name: u32, unsure: u8) -> VarVal {
        let v = self.vals.get(name as usize).copied().unwrap_or(VarVal::NONE);
        VarVal { unsure: v.unsure | unsure, ..v }
    }

    /// カスタムプロパティ `k` を解き始める。
    fn open_name(&mut self, k: u32, list: &[Custom], order: &mut u32) -> Result<(), Error> {
        self.budget.spend(cost::OP_STEP)?;
        *order = order.saturating_add(1);
        let Some(l) = self.locals.get_mut(k as usize) else { return Ok(()) };
        l.state = IS_OPEN;
        l.order = *order;
        l.low = *order;
        let (decl, unsure) = match l.end {
            DATA => (l.at, 0),
            _ => list.get(l.at as usize).map_or((NONE, 0), |c| (c.decl, c.unsure as u8)),
        };
        self.pending.push(k)?;
        let f = self.frame(decl, k, unsure);
        self.frames.push(f)
    }

    /// 読み終えたカスタムプロパティ（か、`attr()` で引く属性）の値。`no` はその宣言の番号。
    fn solved(&mut self, f: &Frame, no: u32) -> Result<Solved, Error> {
        let Some(&d) = self.vars.decls.get(no as usize) else { return Ok(Solved::Val(VarVal::NONE)) };
        let (val, w) = if d.wide != WIDE_NONE {
            (VarVal::NONE, d.wide)
        } else {
            let Some(v) = self.glue(f.parts as usize)? else {
                self.warn(no)?;
                return Ok(Solved::Val(VarVal::NONE));
            };
            let w = if d.flags & HAS_WIDE != 0 { self.check_value(v, None, ORIGIN_RULE)?.wide } else { WIDE_NONE };
            (v, w)
        };
        Ok(match w {
            WIDE_NONE => Solved::Val(val),
            WIDE_INITIAL => Solved::Val(VarVal::NONE),
            WIDE_REVERT_LAYER => Solved::RevertLayer,
            _ => Solved::Inherit,
        })
    }

    // ---- 値の展開 ----

    /// 宣言 `no` の、今の値での値（使うときに壊れるか、長すぎれば None）と、値の分からない条件に依る印。
    fn substituted(&mut self, no: u32) -> Result<(Option<VarVal>, u8), Error> {
        let mut f = self.frame(no, NONE, 0);
        while let Step::Need(k) = self.walk(&mut f)? {
            // `attr()` で引く属性（カスタムプロパティは、要素に入るときに解いてある）
            self.solve(k, &[], &mut 0)?;
        }
        let val = if f.broken == 0 { self.glue(f.parts as usize)? } else { None };
        self.parts.truncate(f.parts as usize);
        Ok((val, f.unsure))
    }

    /// 値を、読み終えるか、まだ解いていない名前に当たるまで読んで、断片を足す。
    fn walk(&mut self, f: &mut Frame) -> Result<Step, Error> {
        loop {
            self.budget.spend(cost::OP_STEP)?;
            if f.next >= f.last {
                self.part(f, f.end)?;
                if self.outer.len() <= f.outer as usize {
                    return Ok(Step::Done);
                }
                let Some(o) = self.outer.pop() else { return Ok(Step::Done) };
                *f = Frame { pos: o.pos, end: o.end, next: o.next, last: o.last, within: o.within as u8, ..*f };
                continue;
            }
            let Some(&r) = self.vars.refs.get(f.next as usize) else {
                f.next = f.last;
                continue;
            };
            self.part(f, r.at.start)?;
            let found = match r.call() {
                IS_ATTR => self.attribute(f, &r)?,
                IS_ENV => self.environment(&r)?,
                _ => self.variable(f, &r),
            };
            match found {
                CallValue::Need(j) => return Ok(Step::Need(j)),
                CallValue::Value(val) => {
                    if val.span.start < val.span.end && f.broken == 0 {
                        self.push_part(
                            f,
                            VarPart { span: val.span, joints: val.joints, src: val.src, marks: val.marks, pad: [0; 2] },
                        )?;
                    }
                }
                CallValue::Missing | CallValue::Looped if r.has_fallback() => {
                    let looped = if matches!(found, CallValue::Looped) { IS_LOOPED } else { 0 };
                    let within = u32::from(f.within);
                    self.outer.push(Outer { pos: r.at.end, end: f.end, next: r.skip, last: f.last, within })?;
                    *f = Frame {
                        pos: r.fallback.start,
                        end: r.fallback.end,
                        next: f.next.saturating_add(1),
                        last: r.skip,
                        within: f.within | looped | if r.call() == IS_ATTR { HAS_URL } else { 0 },
                        ..*f
                    };
                    continue;
                }
                CallValue::Missing | CallValue::Looped | CallValue::Cycle => f.broken |= 1,
            }
            f.pos = r.at.end;
            f.next = r.skip;
            if f.broken != 0 && f.local == NONE {
                // ふつうの宣言は、1 つ壊れれば残りを見ない
                self.outer.truncate(f.outer as usize);
                return Ok(Step::Done);
            }
        }
    }

    /// `var()` の値。
    fn variable(&mut self, f: &mut Frame, r: &VarRef) -> CallValue {
        if f.within & IS_LOOPED != 0 {
            return CallValue::Cycle;
        }
        // 登録した名前の値（型・初期の値・受け継がない）は求めない
        f.unsure |= self.vars.registered.get(r.name as usize).copied().unwrap_or(0);
        self.local(f, r.name).unwrap_or_else(|| {
            let v = self.vals.get(r.name as usize).copied().unwrap_or(VarVal::NONE);
            f.unsure |= v.unsure;
            if v.set == 0 { CallValue::Missing } else { CallValue::Value(v) }
        })
    }

    /// 今の要素の、名前 `name` の [`Local`] の値（なければ None）。
    fn local(&mut self, f: &mut Frame, name: u32) -> Option<CallValue> {
        let j = self.local_of.get(name as usize).copied().unwrap_or(0).checked_sub(1)?;
        let l = *self.locals.get(j as usize)?;
        Some(match l.state {
            IS_NEW => CallValue::Need(j),
            IS_OPEN => {
                if let Some(own) = self.locals.get_mut(f.local as usize) {
                    own.low = own.low.min(l.order);
                }
                CallValue::Cycle
            }
            _ => {
                f.unsure |= l.val.unsure;
                if l.val.set == 0 { CallValue::Missing } else { CallValue::Value(l.val) }
            }
        })
    }

    /// 展開した文字の置き場に `more` バイト書けるか（上限を超えれば断る）。
    fn room(&self, more: u64) -> Result<(), Error> {
        let needed = (self.text.len() as u64).saturating_add(more);
        let allowed = self.source.limit.min(u64::from(u32::MAX));
        if needed > allowed {
            return Err(Error::limit(Resource::Expanded, needed, allowed, self.budget.stage()));
        }
        Ok(())
    }

    /// 自分の字の `to` までを断片にする。
    fn part(&mut self, f: &mut Frame, to: u32) -> Result<(), Error> {
        if f.pos < to && f.broken == 0 {
            let span = Span { start: f.pos, end: to };
            self.push_part(f, VarPart { span, joints: 0, src: f.src, marks: 0, pad: [0; 2] })?;
        }
        f.pos = f.pos.max(to);
        Ok(())
    }

    /// 置き場 `src` のバイト。
    fn bytes(&self, src: u8) -> &[u8] {
        match src {
            SRC_INPUT => self.source.input,
            SRC_STORE => self.source.doc.store.as_slice(),
            SRC_SHEET => self.source.sheet,
            SRC_SUBST => self.text.as_slice(),
            _ => &[],
        }
    }

    /// `from` から後ろの断片をつないだ値（長すぎれば None）。1 つなら、その範囲を指す。
    fn glue(&mut self, from: usize) -> Result<Option<VarVal>, Error> {
        let parts = self.parts.as_slice().get(from..).unwrap_or(&[]);
        let marks = parts.iter().fold(0, |t, p| t | p.marks);
        let val = |span: Span, joints: u32, src: u8| VarVal { span, joints, src, set: 1, marks, ..VarVal::NONE };
        let (one, n) = match parts {
            [] => return Ok(Some(val(Span { start: 0, end: 0 }, 0, SRC_INPUT))),
            [p, rest @ ..] => (*p, rest.len().saturating_add(1)),
        };
        let mut bytes = 0u64;
        let mut joints = 0u64;
        for p in parts {
            self.budget.spend(cost::OP_STEP)?;
            bytes = bytes.saturating_add(u64::from(p.span.end.saturating_sub(p.span.start)));
            joints = joints.saturating_add(u64::from(p.joints));
        }
        if !self.fits(from, bytes.saturating_sub(joints))? {
            return Ok(None);
        }
        if n == 1 {
            return Ok(Some(val(one.span, one.joints, one.src)));
        }
        self.key.clear();
        for k in from..self.parts.len() {
            let Some(&p) = self.parts.get(k) else { continue };
            self.key.append_slice(&[u32::from(p.src), p.span.start, p.span.end])?;
        }
        if let Some(j) = self.joined.get(self.key.as_slice())? {
            return Ok(Some(val(j.span, j.joints, SRC_SUBST)));
        }
        // 書く量を先に出し、上限を確かめてから書く
        let mut gaps = 0u64;
        let mut before = None;
        for k in from..self.parts.len() {
            self.budget.spend(cost::OP_STEP)?;
            let Some(&p) = self.parts.get(k) else { continue };
            gaps = gaps.saturating_add(u64::from(self.gap(before, p)));
            before = Some(p);
        }
        let joint = JOINT.len() as u64;
        let start = self.text.len();
        self.room(bytes.saturating_add(gaps.saturating_mul(joint)))?;
        let mut before = None;
        for k in from..self.parts.len() {
            let Some(&p) = self.parts.get(k) else { continue };
            if self.gap(before, p) {
                self.text.append_slice(JOINT)?;
            }
            let (a, b) = (p.span.start as usize, p.span.end as usize);
            let slice = match p.src {
                SRC_INPUT => self.source.input,
                SRC_STORE => self.source.doc.store.as_slice(),
                SRC_SHEET => self.source.sheet,
                _ => {
                    self.text.append_range(a, b)?;
                    before = Some(p);
                    continue;
                }
            };
            self.text.append_slice(slice.get(a..b).unwrap_or(&[]))?;
            before = Some(p);
        }
        let span = Span { start: start as u32, end: self.text.len() as u32 };
        let joints = joints.saturating_add(gaps.saturating_mul(joint)) as u32;
        self.joined.put(Joined { span, joints })?;
        Ok(Some(val(span, joints, SRC_SUBST)))
    }

    /// 断片 `before` と `p` の間に注釈を挟むか（どちらかの端が空白なら、字句は合わさらない。`\ ` の空白は名前の字）。
    fn gap(&self, before: Option<VarPart>, p: VarPart) -> bool {
        let Some(b) = before else { return false };
        let ws = |src: u8, at: u32| {
            self.bytes(src).get(at as usize).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r'))
        };
        let escaped = b.span.end.checked_sub(2).filter(|&k| k >= b.span.start);
        let escaped = escaped.is_some_and(|k| self.bytes(b.src).get(k as usize) == Some(&b'\\'));
        (escaped || !ws(b.src, b.span.end.saturating_sub(1))) && !ws(p.src, p.span.start)
    }

    /// `from` から後ろの断片（注釈を除いて `bytes` バイト）が [`SUBST_CHARS`] に収まるか。1 つの単位は 1〜3 バイトなので、数えるのは
    /// 間のときだけ（断片ごとに 1 度）。
    fn fits(&mut self, from: usize, bytes: u64) -> Result<bool, Error> {
        if bytes <= SUBST_CHARS {
            return Ok(true);
        }
        if bytes > SUBST_CHARS.saturating_mul(3) {
            return Ok(false);
        }
        let mut n = 0u64;
        for k in from..self.parts.len() {
            let Some(&p) = self.parts.get(k) else { continue };
            let units = match self.units.get(&[u32::from(p.src), p.span.start, p.span.end])? {
                Some(u) => u,
                None => {
                    let u = utf16_units(self.bytes(p.src), p.span, self.budget)?;
                    self.units.put(u)?;
                    u
                }
            };
            n = n.saturating_add(u64::from(units.saturating_sub(p.joints)));
        }
        Ok(n <= SUBST_CHARS)
    }

    /// 展開した値 `v` を、プロパティ `id` の出どころ `origin` の値として確かめる（`id` がなければ全体の言葉かだけを見る）。同じ範囲と
    /// プロパティは 1 度だけ。
    fn check_value(&mut self, v: VarVal, id: Option<PropertyId>, origin: u8) -> Result<Checked, Error> {
        if v.marks != 0 && id.is_some() {
            return Ok(Checked { rec: NONE, wide: WIDE_NONE, result: CHECK_BAD, pad: [0; 2] });
        }
        let what = id.map_or(NONE, |id| u32::from(id) | u32::from(origin) << 16);
        if let Some(c) = self.checked.get(&[u32::from(v.src), v.span.start, v.span.end, what])? {
            return Ok(c);
        }
        let budget = self.budget;
        let s = match v.src {
            SRC_INPUT => self.source.input,
            SRC_STORE => self.source.doc.store.as_slice(),
            SRC_SHEET => self.source.sheet,
            _ => self.text.as_slice(),
        };
        let mut c = Checked { rec: NONE, wide: wide_code(wide(s, v.span, budget)?), result: CHECK_OK, pad: [0; 2] };
        if let (WIDE_NONE, Some(id)) = (c.wide, id) {
            let p = prop(id);
            let (unitless, numbers) = p.map_or((false, false), |p| (p.unitless_in(origin, true), p.unitless));
            let cx = Ctx { attr: false, unitless, numbers, viewport: self.source.viewport };
            let kind = p.map(|p| p.kind);
            if reads(kind, s, v.span, cx, budget)? {
                let (short, viewport) = (self.board.shorthands(), self.source.viewport);
                if let Some(r) = decl_rec(short, self.source.text, viewport, id, s, v.span, budget)? {
                    c.rec = self.recs.len() as u32;
                    self.recs.push(r)?;
                }
            } else {
                let unread = match late(kind, s, v.span, cx.viewport, &mut self.swap, budget)? {
                    Late::No => false,
                    Late::Any => true,
                    Late::Swapped => {
                        let all = Span { start: 0, end: self.swap.len() as u32 };
                        reads(kind, self.swap.as_slice(), all, cx, budget)?
                    }
                };
                c.result = if unread { CHECK_UNREAD } else { CHECK_BAD };
            }
        }
        self.checked.put(c)?;
        Ok(c)
    }

    /// 溜めた警告のうち、表の行が `from..to` のものを出す（その所を描くと決まった）。
    fn unhush(&mut self, which: usize, from: u32, to: u32) -> Result<(), Error> {
        let row = |x: &Expander<'_, '_>, k: usize| x.hushed.get(which).and_then(|h| h.get(k)).copied();
        let rows = self.hushed.get(which).map_or(&[][..], |h| h.as_slice());
        let mut k = lower_bound_try(self.budget, rows, |h| Ok(h.at < from))?;
        while let Some(h) = row(self, k).filter(|h| h.at < to) {
            self.budget.spend(cost::OP_STEP)?;
            self.warn(h.decl)?;
            k = k.saturating_add(1);
        }
        Ok(())
    }

    /// 使うときに壊れた宣言 `no` の警告を 1 度だけ出す（描くか分からない所なら溜める）。
    fn warn(&mut self, no: u32) -> Result<(), Error> {
        if let Some(h) = self.quiet.and_then(|q| self.hushed.get_mut(q)) {
            return h.push(Hush { at: self.at, decl: no });
        }
        let Some(d) = self.vars.decls.get_mut(no as usize).filter(|d| d.flags & WARNED == 0) else { return Ok(()) };
        d.flags |= WARNED;
        self.warns.push(Warn { pos: d.pos, kind: WarningKind::InvalidValue, pad: 0 })
    }

    // ---- ふつうの宣言 ----

    /// 出どころ `origin` の宣言 `no` を、今の値で展開して確かめる。値の分からない条件に依れば `unsure` に印を足す。
    fn outcome(&mut self, no: u32, origin: u8, unsure: &mut u8) -> Result<Outcome, Error> {
        let id = self.vars.decls.get(no as usize).and_then(|d| PropertyId::try_from(d.id).ok()).unwrap_or(DEAD);
        // 展開したあとは、属性の値も規則の値と同じに読む（単位のない長さを受けない。Chrome と同じ）
        let origin = if origin == ORIGIN_ATTR { ORIGIN_RULE } else { origin };
        let (val, seen) = self.substituted(no)?;
        *unsure |= seen;
        let spec =
            |value: Span, src: u8, wide: u8| Specified { node: 0, value, prop: id, src, origin, wide, pad: [0; 3] };
        let none = Span { start: 0, end: 0 };
        let Some(v) = val else {
            self.warn(no)?;
            return Ok(Outcome::Spec(spec(none, SRC_INPUT, WIDE_UNSET), None));
        };
        let v = match v.marks {
            0 => v,
            _ => self.without_url(v, id)?,
        };
        let c = self.check_value(v, Some(id), origin)?;
        if c.result != CHECK_OK {
            self.warn(no)?;
        }
        Ok(match (c.result, c.wide) {
            (CHECK_UNREAD, _) => Outcome::Unread,
            (CHECK_BAD, _) => Outcome::Spec(spec(none, SRC_INPUT, WIDE_UNSET), None),
            (_, WIDE_REVERT_LAYER) => Outcome::RevertLayer,
            (_, WIDE_NONE) => Outcome::Spec(spec(v.span, v.src, WIDE_NONE), self.recs.get(c.rec as usize).copied()),
            (_, w) => Outcome::Spec(spec(none, SRC_INPUT, w), None),
        })
    }

    /// 要素の展開を待つ値 `specs`（勝ちの後ろに、戻る候補。`levels` はその層）を解いて `rows` に書く。
    ///
    /// 同じ宣言（まとめを分けた長い名前）は 1 度だけ展開して分け直し、その宣言が勝った長い名前だけを取る。戻った先も展開を待つ宣言
    /// なら、次の回に回す（戻るたびに候補が減るので終わる）。
    fn resolve_rows(&mut self, specs: &[Specified], levels: &[u32]) -> Result<(), Error> {
        self.rows.clear();
        self.waits.clear();
        let mut k = 0usize;
        while let Some(&s) = specs.get(k) {
            self.budget.spend(cost::OP_STEP)?;
            let mut end = k.saturating_add(1);
            while specs.get(end).is_some_and(|x| x.prop == s.prop) {
                self.budget.spend(cost::OP_STEP)?;
                end = end.saturating_add(1);
            }
            if s.wide == WIDE_PENDING {
                self.waits.push(Wait {
                    decl: s.value.start,
                    row: self.rows.len() as u32,
                    at: k as u32,
                    end: end as u32,
                    unsure: 0,
                })?;
            }
            self.rows.push(s)?;
            k = end;
        }
        while !self.waits.is_empty() {
            stable_sort(self.budget, self.waits.as_mut_slice(), |a, b| a.decl < b.decl)?;
            self.later.clear();
            let mut k = 0usize;
            while let Some(&w) = self.waits.get(k) {
                let mut end = k.saturating_add(1);
                while self.waits.get(end).is_some_and(|x| x.decl == w.decl) {
                    self.budget.spend(cost::OP_STEP)?;
                    end = end.saturating_add(1);
                }
                let origin = specs.get(w.at as usize).map_or(ORIGIN_RULE, |s| s.origin);
                let mut unsure = 0;
                let outcome = self.outcome(w.decl, origin, &mut unsure)?;
                if let Outcome::Spec(spec, rec) = &outcome {
                    self.board.split(*spec, *rec)?;
                }
                for j in k..end {
                    self.budget.spend(cost::OP_STEP)?;
                    let Some(&w) = self.waits.get(j) else { continue };
                    let w = Wait { unsure: w.unsure | u32::from(unsure), ..w };
                    match &outcome {
                        Outcome::Spec(spec, _) => self.settle(w, spec.prop, specs),
                        Outcome::RevertLayer => self.fall(w, specs, levels, true)?,
                        Outcome::Unread => self.fall(w, specs, levels, false)?,
                    }
                }
                k = end;
            }
            core::mem::swap(&mut self.waits, &mut self.later);
        }
        Ok(())
    }

    /// 分け直した欄（宣言のプロパティは `prop`）から、待っていた行の値を取る。
    fn settle(&mut self, w: Wait, prop: PropertyId, specs: &[Specified]) {
        let Some(&s) = specs.get(w.at as usize) else { return };
        let vertical = s.pad[2] & VERTICAL_SIZE;
        // 縦書きの組で決めた大きさは、宣言が自分の名前で置いた値（`all` なら行の名前の値）
        let placed = if vertical != 0 { self.board.placed(prop) } else { None };
        let placed = placed.or_else(|| self.board.placed(s.prop));
        let row = match placed {
            Some(p) => {
                let [a, _, c] = p.pad;
                let unsure = w.unsure as u8;
                Specified { prop: s.prop, pad: [a, s.pad[1] | unsure, c | EXPANDED | vertical], ..p }
            }
            None => Specified { prop: DEAD, ..s },
        };
        if let Some(r) = self.rows.get_mut(w.row as usize) {
            *r = row;
        }
    }

    /// 待っていた行を、次に弱い候補（`lower` なら、下の層の候補）に移す。
    fn fall(&mut self, w: Wait, specs: &[Specified], levels: &[u32], lower: bool) -> Result<(), Error> {
        let level = levels.get(w.at as usize).copied().unwrap_or(0);
        let mut at = w.at.saturating_add(1);
        while at < w.end && lower && levels.get(at as usize).is_some_and(|&l| l >= level) {
            self.budget.spend(cost::OP_STEP)?;
            at = at.saturating_add(1);
        }
        let next = specs.get(at as usize).copied().filter(|_| at < w.end);
        if let Some(s) = next.filter(|s| s.wide == WIDE_PENDING) {
            return self.later.push(Wait { decl: s.value.start, at, ..w });
        }
        if let Some(r) = self.rows.get_mut(w.row as usize) {
            *r = match next {
                Some(s) => {
                    let [a, b, c] = s.pad;
                    let unsure = w.unsure as u8;
                    Specified { pad: [a, b | unsure, c], ..s }
                }
                None => Specified { prop: DEAD, ..*r },
            };
        }
        Ok(())
    }
}

/// 展開した文字の置き場を、ぴったりの容量に写す。
pub(crate) fn exact(text: MVec<'_, u8>, budget: &Budget<'_>) -> Result<Frozen<u8>, Error> {
    let budget = budget_ref(budget);
    let mut out: MVec<'_, u8> = MVec::with_capacity(budget, text.len())?;
    out.append_slice(text.as_slice())?;
    Ok(out.freeze())
}

/// 展開した値が、プロパティの形 `kind`（長さの属性ならなし）の正しい値か。
fn reads(kind: Option<props::Kind>, s: &[u8], span: Span, cx: Ctx, budget: &Budget<'_>) -> Result<bool, Error> {
    if let Some(kind) = kind {
        return valid(kind, s, span, cx, budget);
    }
    let mut v = Values::new(s, span, budget_ref(budget)).with_math(MathAt::shape(cx.viewport, true));
    Ok(v.length(true)?.is_some() && v.at_end()?)
}

/// 範囲の UTF-16 の長さ（読む分を払う）。
fn utf16_units(s: &[u8], span: Span, budget: &Budget<'_>) -> Result<u32, Error> {
    let mut meter = ScanMeter::new(span.start as usize, span.end as usize);
    let mut n = 0u32;
    for (k, &b) in span.of(s).iter().enumerate() {
        meter.pay(budget, (span.start as usize).saturating_add(k))?;
        // 続きのバイトのほかで 1、4 バイトの字（サロゲートの対）は 2
        n = n.saturating_add(u32::from(b & 0xC0 != 0x80)).saturating_add(u32::from(b >= 0xF0));
    }
    Ok(n)
}

#[cfg(test)]
mod tests;
