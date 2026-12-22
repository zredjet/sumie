//! 小さな JSON の読み（[`crate::chrome_dom`] が Chrome の返事と、測りの台本の結果を読むため）。testkit の `jsonl` は 1 段の
//! 値だけなので、入れ子を読むものを別に置く。道具だけのもの：深さは [`MAX_DEPTH`] まで、数は f64。

const MAX_DEPTH: usize = 64;

/// JSON の値（物の並びは書いてある順）。
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut p = Reader { s: text.as_bytes(), i: 0 };
        let v = p.value(0)?;
        p.space();
        if p.i != p.s.len() {
            return Err(format!("JSON のあとに余り（{} バイト目）", p.i));
        }
        Ok(v)
    }

    /// 物の欄（なければ `None`）。
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// 欄をたどる（`a.b.c`）。
    pub fn at(&self, path: &str) -> Option<&Json> {
        path.split('.').try_fold(self, |j, k| j.get(k))
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn arr(&self) -> &[Json] {
        match self {
            Json::Arr(v) => v,
            _ => &[],
        }
    }

    /// 数の並び（数でないものは NaN：台本が測れなかった印に使う）。
    pub fn nums(&self) -> Vec<f64> {
        self.arr().iter().map(|j| j.num().unwrap_or(f64::NAN)).collect()
    }
}

/// 文字列を JSON の文字列にする（引用符つき）。
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                o.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(|b| b" \t\r\n".contains(b)) {
            self.i += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        self.space();
        let hit = self.s.get(self.i) == Some(&b);
        self.i += usize::from(hit);
        hit
    }

    fn word(&mut self, w: &str, v: Json) -> Result<Json, String> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            return Ok(v);
        }
        Err(format!("知らない語（{} バイト目）", self.i))
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err("JSON が深すぎる".into());
        }
        self.space();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b'}') {
                    return Ok(Json::Obj(v));
                }
                loop {
                    self.space();
                    let k = self.string()?;
                    if !self.eat(b':') {
                        return Err(format!("「:」がない（{} バイト目）", self.i));
                    }
                    v.push((k, self.value(depth + 1)?));
                    if self.eat(b'}') {
                        return Ok(Json::Obj(v));
                    }
                    if !self.eat(b',') {
                        return Err(format!("「,」がない（{} バイト目）", self.i));
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b']') {
                    return Ok(Json::Arr(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    if self.eat(b']') {
                        return Ok(Json::Arr(v));
                    }
                    if !self.eat(b',') {
                        return Err(format!("「,」がない（{} バイト目）", self.i));
                    }
                }
            }
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(_) => {
                let from = self.i;
                while self.s.get(self.i).is_some_and(|b| b.is_ascii_digit() || b"+-.eE".contains(b)) {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[from..self.i])
                    .ok()
                    .and_then(|t| t.parse().ok())
                    .map(Json::Num)
                    .ok_or_else(|| format!("数でない（{from} バイト目）"))
            }
            None => Err("JSON が途中で終わる".into()),
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let h = self.s.get(self.i..self.i + 4).and_then(|h| std::str::from_utf8(h).ok()).ok_or("\\u が短い")?;
        self.i += 4;
        u32::from_str_radix(h, 16).map_err(|e| format!("\\u{h}：{e}"))
    }

    fn string(&mut self) -> Result<String, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return Err(format!("文字列でない（{} バイト目）", self.i));
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let b = *self.s.get(self.i).ok_or("文字列が閉じない")?;
            self.i += 1;
            match b {
                b'"' => return String::from_utf8(out).map_err(|e| e.to_string()),
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or("文字列が閉じない")?;
                    self.i += 1;
                    let c = match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'u' => {
                            let mut n = self.hex4()?;
                            // 2 つ組の代用符号。片割れだけなら U+FFFD（Chrome は片割れをそのまま返しうる）
                            if (0xd800..0xdc00).contains(&n) && self.s.get(self.i..self.i + 2) == Some(b"\\u") {
                                let back = self.i;
                                self.i += 2;
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    n = 0x10000 + ((n - 0xd800) << 10) + (lo - 0xdc00);
                                } else {
                                    self.i = back;
                                }
                            }
                            char::from_u32(n).unwrap_or('\u{fffd}')
                        }
                        c => c as char,
                    };
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                b => out.push(b),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_values() {
        let j = Json::parse(r#" {"a":{"b":[1,-2.5e1,null,true]},"s":"x\n\u3042\ud83d\ude00\ud83d!"} "#).unwrap();
        assert_eq!(j.at("a.b").unwrap().arr()[1].num(), Some(-25.0));
        assert_eq!(j.at("a.b").unwrap().arr()[3], Json::Bool(true));
        assert!(j.at("a.b").unwrap().nums()[2].is_nan());
        assert_eq!(j.get("s").unwrap().str(), Some("x\nあ😀\u{fffd}!"));
        assert_eq!(j.at("a.c"), None);
    }

    #[test]
    fn refuses_broken_text() {
        for bad in ["", "{", "[1,]", "{\"a\"1}", "\"x", "tru", "1 2", "\"\\u12\"", "{a:1}"] {
            assert!(Json::parse(bad).is_err(), "{bad}");
        }
        assert!(Json::parse(&"[".repeat(5000)).is_err());
    }

    #[test]
    fn quote_round_trips() {
        for s in ["", "a\"b\\c", "改行\n\u{1}\u{85}\u{2028}😀"] {
            assert_eq!(Json::parse(&quote(s)).unwrap(), Json::Str(s.to_string()));
        }
    }
}
