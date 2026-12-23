//! 実際の文に近い字の並び（種つき）。自作の語と、よく使う字をおよそ頻度の順に並べた表から引く。どの字も `tests/fonts/resvg/` の
//! Noto Sans（英文）と M PLUS 1p（和文）にある。

use crate::chacha::ChaCha;

/// よく使う英語の語（およそ頻度の順）。
const WORDS: &str = "the of and to in is that for it as was with be by on not he his but at are this have from or had an \
    they which one you were all her she there would their we him been has when who will no more if out so up said what \
    its about than into them can only other time new some could these two may first then do any like my now over such \
    our man me even most made after also did many off before must well back through years where much your way down \
    should because long each just state those people too mr how little good world make very year still see own work men \
    day get here old life both between being under three never know same last another while us might great go come since \
    against right came take used himself few house use place during high without again home around small however found \
    mrs part school thought went say general once upon war every left does got united number hand course water until";

/// ひらがな（よく出る字は何度も書く）。
const HIRAGANA: &str = "のののにににはははをををたたたがががでででてててとととししいいいるるるなななれれさささっっこここかかかもも\
    すすりりまままうううくくききんんあああらられだだよよえせけわそつちおめどばやみほろびべげずねぜひふぶへぎぐござじぞだてぬまむゆょゃゅ";

/// カタカナ。
const KATAKANA: &str = "ーーーンンンススルルトトリリアアイイクララテレロフドシジタマコムメキカサプバグデビニナパエオウセソダチツネノハブヘベペボポミモヤユワヴァィェォッャュョ";

/// 漢字（新聞などでよく使う字を、およそ頻度の順に）。
const KANJI: &str = "日一国会人年大十二本中長出三同時政事自行社見月分議後前民生連五発間対上部東者党地合市業内相方四定今回新場金員\
    九入選立開手米力学問高代明実円関決子動京全目表戦経通外最言氏現理調体化田当八六約主題下首意法不来作性的要用制治度務強気小七成\
    期公持野協取都和統以機平総加山思家話世受区領多県続進正安設保改数記院女初北午指権心界支第産結百派点教報済書府活原先共得解名交\
    資予川向際査勝面委告軍文反元重近千考判認画海参売利組知案道信策集在件団別物側任引使求所次水半品昨論計死官増係感特情投示変打男\
    基私各始島直両朝革価式確村提運終挙果西勢減台広容必応演電歳住争談能無再位置企真流格有疑口過局少放税検藤町常校料沢裁状工建語球\
    営空職証土与急止送援供可役構木割聞身費付施切由説転食比難防補車優夫研収断井何南石足違消境神番規術護展態導鮮備宅害配副算視条幹\
    独警宮究育席輸訪楽起万着乗店述残想線率病農州武声質念待試族象銀域助労例衛然早張映限親額監環験追審商葉義伝働形景落欧担好退準賀\
    訴辺造英被株頭技低毎医復仕去姿味負閣渡失移差衆個門写評課末守若脳極種美影命含福蔵量望松非撃佐核観察整段横融型白深字答夜製票況\
    音申様財港識注呼渉達";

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
