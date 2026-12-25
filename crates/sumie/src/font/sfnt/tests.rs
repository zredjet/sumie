//! 入れ物と表の一覧の試験：頭の形・数の嘘・重なり・範囲の外・頭打ち。
#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing
)]

use sumie_testkit::font_gen::{Be, FontBuilder, collection};

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn tables(file: &[u8], i: usize) -> Option<TableDir> {
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    Container::read(file)?.tables(&b, i).unwrap()
}

/// 表の一覧の `tag` の行の位置。
fn row(file: &[u8], tag: &[u8; 4]) -> usize {
    let n = usize::from(u16::from_be_bytes([file[4], file[5]]));
    (0..n).map(|k| 12 + 16 * k).find(|&r| &file[r..r + 4] == tag).unwrap()
}

fn put(file: &mut [u8], at: usize, v: u32) {
    file[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

#[test]
fn container_heads() {
    let f = FontBuilder::new(1000, &[(500, 0)]);
    for v in [&[0, 1, 0, 0], b"OTTO", b"true"] {
        let file = f.clone().version(v).build();
        let c = Container::read(&file).unwrap();
        assert_eq!((c.faces(), c.claimed), (1, 1));
        assert!(tables(&file, 0).is_some());
    }
    for v in [b"typ1", b"wOFF", b"wOF2", b"ttcf", &[0, 2, 0, 0]] {
        assert!(Container::read(&f.clone().version(v).build()).is_none(), "{v:?}");
    }
    for short in [&b""[..], b"OTT", b"ttcf\0\x01\0\0\0\0\0"] {
        assert!(Container::read(short).is_none(), "{short:?}");
    }
    // 頭だけで、表の一覧がない
    assert_eq!(tables(b"OTTO", 0), None);
}

#[test]
fn finds_the_tables_it_knows() {
    let file = FontBuilder::new(1000, &[(500, 0)]).table(b"GSUB", vec![1, 2, 3]).table(b"zzzz", vec![9]).build();
    let t = tables(&file, 0).unwrap();
    assert_eq!(t.get(&file, Table::Gsub), Some(&[1u8, 2, 3][..]));
    assert_eq!((t.get(&file, Table::Head).unwrap().len(), t.get(&file, Table::Maxp).unwrap().len()), (54, 32));
    assert_eq!((t.get(&file, Table::Cmap), t.get(&file, Table::Mvar)), (None, None));
}

/// 列挙・欄の数・名前の対応がずれない。
#[test]
fn every_table_has_its_own_slot() {
    let tags: [&[u8; 4]; TABLES] = [
        b"head", b"hhea", b"hmtx", b"maxp", b"cmap", b"name", b"OS/2", b"post", b"STAT", b"fvar", b"sbix", b"glyf",
        b"loca", b"CFF ", b"GDEF", b"GSUB", b"GPOS", b"kern", b"morx", b"kerx", b"ankr", b"trak", b"feat", b"ltag",
        b"avar", b"gvar", b"HVAR", b"MVAR", b"vhea", b"vmtx", b"VORG",
    ];
    for (k, tag) in tags.iter().enumerate() {
        assert_eq!(table_of(*tag).map(|t| t as usize), Some(k), "{}", String::from_utf8_lossy(*tag));
    }
    assert_eq!((table_of(b"CFF2"), table_of(b"os/2"), table_of(b"hea")), (None, None, None));
}

/// 表の位置と長さの嘘：はみ出した表は手元の範囲で切る・外を指す表と空の表はない・重なりはそのまま・同じ名前は前のもの。
#[test]
fn table_ranges_are_clipped() {
    let build = || FontBuilder::new(1000, &[(500, 0)]).table(b"GPOS", vec![1, 2]).table(b"GSUB", vec![3, 4]).build();
    let get = |file: &[u8], t| tables(file, 0).unwrap().get(file, t).map(<[u8]>::to_vec);

    let mut f = build();
    let (gsub, len) = (row(&f, b"GSUB"), u32::try_from(f.len()).unwrap());
    put(&mut f, gsub + 12, u32::MAX);
    let at = usize::try_from(u32::from_be_bytes(f[gsub + 8..gsub + 12].try_into().unwrap())).unwrap();
    assert_eq!(get(&f, Table::Gsub), Some(f[at..].to_vec()));
    for (at, l) in [(len, 1), (u32::MAX, u32::MAX), (len - 1, 0)] {
        put(&mut f, gsub + 8, at);
        put(&mut f, gsub + 12, l);
        assert_eq!(get(&f, Table::Gsub), None, "{at} {l}");
    }
    // 2 つの表が同じ所を指す
    let mut f = build();
    let gpos = row(&f, b"GPOS");
    let at = u32::from_be_bytes(f[gpos + 8..gpos + 12].try_into().unwrap());
    put(&mut f, gsub + 8, at);
    assert_eq!((get(&f, Table::Gsub), get(&f, Table::Gpos)), (Some(vec![1, 2]), Some(vec![1, 2])));
    // 同じ名前の表が 2 つ：前のもの
    f[gsub..gsub + 4].copy_from_slice(b"GPOS");
    put(&mut f, gsub + 12, 1);
    assert_eq!((get(&f, Table::Gpos), get(&f, Table::Gsub)), (Some(vec![1, 2]), None));
}

/// 表の数の嘘（一覧がファイルより長い）と、表の数の頭打ち。
#[test]
fn directory_counts() {
    let mut f = FontBuilder::new(1000, &[(500, 0)]).build();
    f[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
    let t = tables(&f, 0).unwrap();
    assert!(t.get(&f, Table::Head).is_some() && t.get(&f, Table::Maxp).is_some());
    // 257 番目の表は読まない
    let many = |extra: usize| {
        let mut b = Be::new().bytes(b"OTTO").u16(u16::try_from(extra + 1).unwrap()).zeros(6);
        for _ in 0..extra {
            b = b.bytes(b"zzzz").u32(0).u32(0).u32(4);
        }
        b.bytes(b"head").u32(0).u32(0).u32(4).0
    };
    let (in_reach, out_of_reach) = (many(255), many(256));
    assert!(tables(&in_reach, 0).unwrap().get(&in_reach, Table::Head).is_some());
    assert!(tables(&out_of_reach, 0).unwrap().get(&out_of_reach, Table::Head).is_none());
}

#[test]
fn collections() {
    let f = FontBuilder::new(1000, &[(500, 0)]);
    let file = collection(&[f.clone(), f.clone().version(b"typ1"), f.clone().version(b"OTTO")]);
    let c = Container::read(&file).unwrap();
    assert_eq!((c.faces(), c.claimed), (3, 3));
    assert!(tables(&file, 0).is_some() && tables(&file, 1).is_none() && tables(&file, 2).is_some());
    assert!(tables(&file, 3).is_none());
    // 版 2.0 も読む。3.0 は読まない
    let mut v = file.clone();
    v[5] = 2;
    assert!(Container::read(&v).is_some());
    v[5] = 3;
    assert!(Container::read(&v).is_none());
    // 位置の並びが途中で切れている：ある分だけ
    let c = Container::read(&file[..12 + 6]).unwrap();
    assert_eq!((c.faces(), c.claimed), (1, 3));
    // 書体の数の頭打ち（同じ書体を 300 回指す）
    let at = u32::try_from(12 + 4 * 300).unwrap();
    let mut b = Be::new().bytes(b"ttcf").u16(1).u16(0).u32(u32::MAX);
    for _ in 0..300 {
        b = b.u32(at);
    }
    let file = b.bytes(b"OTTO").zeros(8).0;
    let c = Container::read(&file).unwrap();
    assert_eq!((c.faces(), c.claimed), (256, u32::MAX));
    assert!(tables(&file, 255).is_some());
}

/// 払う手間：決まった分と、一覧の 1 行ごとの分。
#[test]
fn pays_for_each_row() {
    let file = FontBuilder::new(1000, &[(500, 0)]).build();
    let b = Budget::new(Stage::FontSet, u64::MAX, u64::MAX, &Never);
    Container::read(&file).unwrap().tables(&b, 0).unwrap();
    assert_eq!(b.work(), cost::FONT_FACE + 4 * cost::OP_STEP);
}
