#![allow(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use super::*;
use crate::cancel::Never;
use crate::error::Stage;

fn budget() -> Budget<'static> {
    Budget::new(Stage::Build, u64::MAX, u64::MAX, &Never)
}

/// 番号の表は、素直な表と同じ番号を付ける（長さの違う鍵・前が同じ鍵・上のビットだけが違う鍵・空の鍵）。
#[test]
fn interner_matches_a_plain_table() {
    fn run<T: Plain + Eq>(what: &str, keys: &[Vec<T>])
    where
        u32: From<T>,
    {
        let b = budget();
        let mut x = Interner::new(&b);
        let mut plain: Vec<&Vec<T>> = vec![];
        for key in keys {
            let known = plain.iter().position(|k| *k == key);
            let no = known.unwrap_or(plain.len());
            assert_eq!(x.number(key).unwrap(), (u32::try_from(no).unwrap(), known.is_none()), "{what}");
            if known.is_none() {
                plain.push(key);
            }
        }
        assert_eq!(x.len(), plain.len(), "{what}");
        assert!(plain.len() > 30 && plain.len() < keys.len(), "{what}：{}", plain.len());
    }
    let mut rng = sumie_testkit::chacha::ChaCha::from_u64(0x5eed_0f23);
    let mut keys = |most: u64, pool: &[u32]| -> Vec<Vec<u32>> {
        let mut one = |n: u64| usize::try_from(rng.below(n)).unwrap();
        (0..2000).map(|_| (0..one(most + 1)).map(|_| pool[one(pool.len() as u64)]).collect()).collect()
    };
    run("語", &keys(4, &[0, 1, 2, 3, 0x8000_0000, 0xffff_ffff]));
    let small = |k: Vec<Vec<u32>>| k.iter().map(|k| k.iter().map(|&c| c as u8).collect()).collect::<Vec<Vec<u8>>>();
    run("名前", &small(keys(5, &[0, 1, 0x7f, 0xff])));
    // 塊の境をまたぐ長い鍵
    let long = |k: Vec<u32>| (0..COMPARE_CHUNK + 2).map(|i| u8::from(k.contains(&(i as u32)))).collect::<Vec<u8>>();
    run("長い", &keys(3, &[0, 1, 4094, 4095, 4096, 4097]).into_iter().take(300).map(long).collect::<Vec<_>>());
    // 番号が 2 バイトに収まらない数
    let b = budget();
    let mut x = Interner::new(&b);
    for _ in 0..2 {
        for k in 0..70_000u32 {
            assert_eq!(x.number(&[k]).unwrap().0, k);
        }
    }
}
