#![allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types)]

//! data: の URL の読みの試験（WHATWG の Fetch の data: URL processor の例と、壊れた形）。

use super::data_url::{Parsed, bytes_bound, is_data, parse, work_bound};
use crate::budget::Budget;
use crate::cancel::Never;
use crate::error::Stage;

fn read(v: &str) -> Option<(String, Vec<u8>)> {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    match parse(v.as_bytes(), &budget).unwrap() {
        Parsed::NotData => panic!("not data: {v}"),
        Parsed::Bad => None,
        Parsed::Data(d) => Some((String::from_utf8(d.mime.as_slice().to_vec()).unwrap(), d.body.as_slice().to_vec())),
    }
}

#[test]
fn reads_like_fetch() {
    let ok = |v: &str, mime: &str, body: &[u8]| {
        assert_eq!(read(v), Some((mime.to_string(), body.to_vec())), "{v}");
    };
    ok("data:,Hello%2C%20World%21", "text/plain", b"Hello, World!");
    ok("data:text/plain;base64,SGVsbG8sIFdvcmxkIQ==", "text/plain", b"Hello, World!");
    ok("data:image/png;base64,iVBORw0KGgo=", "image/png", b"\x89PNG\r\n\x1a\n");
    ok("  DATA:Image/PNG ; BASE64 ,iVBORw0KGgo  ", "image/png", b"\x89PNG\r\n\x1a\n");
    // 空白と改行は base64 で除く。% は戻してから解く
    ok("data:;base64,SGVs bG8\n=", "text/plain", b"Hello");
    ok("data:image/gif;base64,R0lG%4f%44", "image/gif", b"GIF8");
    // 断片は捨てる。? は本体に残る
    ok("data:,a?b#c", "text/plain", b"a?b");
    // タブと改行は URL の読みで除く（% の 2 桁の間でも）
    ok("data:image/pn\tg,%4\n1", "image/png", b"A");
    // 2 桁が続かない % はそのまま
    ok("data:,%zz%4", "text/plain", b"%zz%4");
    // 読めない MIME の型は text/plain（パラメタは捨てる）
    ok("data:png,x", "text/plain", b"x");
    ok("data:image/svg+xml;charset=utf-8,<svg/>", "image/svg+xml", b"<svg/>");
    ok("data:image/png;foo=bar;base64,QQ", "image/png", b"A");
    // base64 の言葉の前の空白は ; のあとに書ける
    ok("data:image/png;  base64,QQ==", "image/png", b"A");
    // ; のない base64 は MIME の型の一部
    ok("data:base64,QQ", "text/plain", b"QQ");
    // 余りのビットは捨てる
    ok("data:;base64,QR", "text/plain", b"A");
    ok("data:;base64,", "text/plain", b"");
}

#[test]
fn rejects_broken() {
    for v in [
        "data:image/png;base64",
        "data:",
        "data:#,x",
        "data:;base64,Q",
        "data:;base64,QQ=",
        "data:;base64,QQ===",
        "data:;base64,Q=Q=",
        "data:;base64,QQ==QQ==",
        "data:;base64,Q!Q=",
        "data:;base64,%",
    ] {
        assert_eq!(read(v), None, "{v}");
    }
}

#[test]
fn not_data() {
    let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
    for v in ["a.png", "#x", "dat:,x", " d ata:,x", ""] {
        assert!(!is_data(v.as_bytes(), &budget).unwrap(), "{v}");
        assert!(matches!(parse(v.as_bytes(), &budget).unwrap(), Parsed::NotData), "{v}");
    }
    assert!(is_data(b"\x01 data:,x \x1f", &budget).unwrap());
}

#[test]
fn work_and_bytes_within_bounds() {
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(7);
    let alphabet = b"data:;base64,ABCxyz019+/=% \t\n#,image/png";
    for _ in 0..2000 {
        let n = rng.below(300) as usize;
        let mut v = b"data:".to_vec();
        for _ in 0..n {
            v.push(alphabet[rng.below(alphabet.len() as u64) as usize]);
        }
        let budget = Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never);
        let r = parse(&v, &budget).unwrap();
        let used = budget.work();
        assert!(used <= work_bound(v.len() as u64), "{} > {} for {:?}", used, work_bound(v.len() as u64), v);
        assert!(budget.peak() <= bytes_bound(v.len() as u64), "{:?}", v);
        drop(r);
    }
}
