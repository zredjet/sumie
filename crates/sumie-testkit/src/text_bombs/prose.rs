//! 実際の文に近い字の並び（種つき）。語と字の表は自作（よその頻度の表は使わない）。どの字も `tests/fonts/resvg/` の
//! Noto Sans（英文）と M PLUS 1p（和文）にある。

use crate::chacha::ChaCha;

/// 英語の語（図や地図の説明に出そうなものを自分で選び、つなぎの語を前に置いた）。
const WORDS: &str = "the of and a to in is for on with from at by as are or not this it be that an all one two each into over \
    under between across along map line river road bridge station north south east west city town park lake \
    coast hill valley border harbour island chart axis value scale label title legend figure table row column \
    total average share rate growth sales cost price month year week day spring summer autumn winter morning \
    evening early late first second third next last new old small large long short high low wide narrow red blue \
    green black white grey light dark colour shape circle square curve point edge corner centre left right upper \
    lower middle water energy power steam engine wheel motor signal sensor switch valve pump pipe tank filter \
    layer frame panel screen button window paper print ink letter word page book draw paint write read count \
    measure compare move turn open close start stop join split school market office garden kitchen library \
    museum theatre hospital airport platform ticket passenger driver teacher student children family bread fruit \
    apple orange coffee tea sugar salt rice fish bird horse forest flower stone iron copper glass wood cotton \
    wool";

/// ひらがな（よく出る字は何度も書く）。
const HIRAGANA: &str = "のののにににはははをををたたたがががでででてててとととししいいいるるるなななれれさささっっこここかかかもも\
    すすりりまままうううくくききんんあああらられだだよよえせけわそつちおめどばやみほろびべげずねぜひふぶへぎぐござじぞだてぬまむゆょゃゅ";

/// カタカナ。
const KATAKANA: &str = "ーーーンンンススルルトトリリアアイイクララテレロフドシジタマコムメキカサプバグデビニナパエオウセソダチツネノハブヘベペボポミモヤユワヴァィェォッャュョ";

/// 漢字。このリポジトリの文書（docs/ の 5 つと CLAUDE.md。`5ba2237d`）で数えた回数の多い順（同じ回数なら符号位置の順）の、
/// M PLUS 1p にある 500 字。
const KANJI: &str = "数形画素同書中大描分照入前回見文字値読線間体決段外合要目積変切位子上方直置差部域違最重単手点領身並表層度作定箱区参丸使囲色範\
    断倍全足明持計当確群端限行木出型写先既所空件通名像後長矩下透試式実絵輪面組塗版標列紙側内引関辺知験以言取算力残小頭座縁順自補\
    道軸一率節半超求改性向不太壊結返幅鎖境整指受比和含本軽微記保角次種果図開属依号曲今効根動細印規掛畳集別正対成測破元影平広接告\
    則歩除格選両戻続何終判示連拡近付継解始割飛仕具類初局有乗払捨例条転脈量白様基閉原替化高寄場時折番左径誤語口移核換項理約警宣準\
    覧枚送止際代負録窓系呼斜落塊覆展弧由万打葉門郭似副個扱縦済候問探縮反込用走注渡逆共物混消相多横深詰増満食安頂無円届未真右固幾\
    装令命複可報推立擬係査存家心旗秒鍵交等乱四坦山延生被親設認余新的双機法答弦張承束校隔傾摘者索周奨桁許片主枠致針器仮偽象異祖符\
    非利撮載事公源地句否収品役刻演案欄黙光抜穴絶越途制容二三御揃械申起崩流進減傍古孫巨極沿五勝各帯末狭黒総能追伸億完拾来辞遠離音\
    再期波雑互状視頼了守意態更冪均提配鏡凍勘考人国据業漏兄奇登称締識退失弟復必振添禁運優待景枝背布帰浮緩触質偶応挟短遅降包厳埋抑\
    挿日札現";

/// 初めの方ほど出やすい 1 つ。
fn common<T: Copy>(r: &mut ChaCha, from: &[T]) -> T {
    let n = from.len() as u64;
    let k = r.below(n).min(r.below(n)).min(r.below(n));
    from[usize::try_from(k).expect("表の番号")]
}

/// 頭から `n` 字に切る。
fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `n` 字の英文。
pub fn english(r: &mut ChaCha, n: usize) -> String {
    let words: Vec<&str> = WORDS.split_ascii_whitespace().collect();
    let mut s = String::new();
    let mut left = 0;
    while s.len() < n {
        let word = common(r, &words);
        if left == 0 {
            left = r.range(7, 16);
            s.push_str(&word[..1].to_ascii_uppercase());
            s.push_str(&word[1..]);
        } else {
            s.push_str(word);
        }
        left -= 1;
        s.push_str(match left {
            0 => ". ",
            _ if r.chance(1, 12) => ", ",
            _ => " ",
        });
    }
    cut(&s, n)
}

/// `n` 字の和文（漢字とかなの文節・カタカナの語・読点と句点）。
pub fn japanese(r: &mut ChaCha, n: usize) -> String {
    let [kana, foreign, kanji] = [HIRAGANA, KATAKANA, KANJI].map(|s| s.chars().collect::<Vec<char>>());
    let mut s = String::new();
    let mut count = 0;
    let mut left = r.range(4, 10);
    while count < n {
        let (head, tail) = if r.chance(1, 7) { (r.range(2, 5), &foreign) } else { (r.range(1, 3), &kanji) };
        let katakana = tail.len() == foreign.len();
        for _ in 0..head {
            // 続く語の途中の字は、頻度を気にせず引く
            s.push(if katakana { *r.pick(tail).expect("空でない") } else { common(r, tail) });
        }
        let ending = r.range(1, 4);
        for _ in 0..ending {
            s.push(*r.pick(&kana).expect("空でない"));
        }
        count += usize::try_from(head + ending).expect("小さい");
        left -= 1;
        if left == 0 {
            left = r.range(4, 10);
            s.push('。');
            count += 1;
        } else if r.chance(1, 5) {
            s.push('、');
            count += 1;
        }
    }
    cut(&s, n)
}

/// `n` 字の、和文に英語の語と数が混ざった文。
pub fn mixed(r: &mut ChaCha, n: usize) -> String {
    let mut s = String::new();
    let mut count = 0;
    while count < n {
        let part = match r.below(4) {
            0 => format!(" {} ", english(r, 14).trim_end_matches([' ', ',', '.'])),
            1 => format!("{}", r.below(10_000)),
            _ => japanese(r, 12),
        };
        count += part.chars().count();
        s.push_str(&part);
    }
    cut(&s, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_has_the_length_and_the_shape() {
        let mut r = ChaCha::from_u64(1);
        for f in [english, japanese, mixed] {
            for n in [1, 7, 100, 3000] {
                let s = f(&mut r, n);
                assert_eq!(s.chars().count(), n);
                // XML の中にそのまま書ける
                assert!(!s.contains(['<', '&', '>']), "{s}");
            }
        }
        // 24,000 字の和文に、かなと数百の漢字が出る
        let mut seen: Vec<char> = japanese(&mut r, 24_000).chars().collect();
        seen.sort_unstable();
        seen.dedup();
        assert!((500..800).contains(&seen.len()), "{}", seen.len());
    }
}
