//! Pairs that Japanese recognition confuses because they look alike.

const KANA: [(char, char); 9] = [
    ('一', 'ー'),
    ('口', 'ロ'),
    ('力', 'カ'),
    ('夕', 'タ'),
    ('二', 'ニ'),
    ('工', 'エ'),
    ('八', 'ハ'),
    ('卜', 'ト'),
    ('千', 'チ'),
];

fn katakana(c: char) -> bool {
    ('ァ'..='ヺ').contains(&c) || c == 'ー'
}

/// The text with each out-of-place letter replaced by its look-alike.
pub fn correct(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = chars.clone();
    let near = |i: usize, test: &dyn Fn(char) -> bool| {
        let before = i > 0 && test(chars[i - 1]);
        let after = chars.get(i + 1).is_some_and(|&c| test(c));
        (before, after)
    };
    for (i, &c) in chars.iter().enumerate() {
        if let Some((_, kana)) = KANA.iter().find(|(kanji, _)| *kanji == c) {
            let (before, after) = near(i, &katakana);
            // The long vowel mark may end a word, as in サーバ一.
            let ends = c == '一' && before && chars.get(i + 1).is_none_or(|c| !c.is_alphanumeric());
            if (before && after) || ends {
                out[i] = *kana;
            }
            continue;
        }
        let digit = match c {
            'O' | 'o' | '〇' | '○' => '0',
            'l' | 'I' | '|' => '1',
            'S' => '5',
            'B' => '8',
            _ => continue,
        };
        // Letters in part numbers such as A10B2 are left alone: both neighbors must belong to
        // a number, and a separator or a currency unit must show that it is an amount.
        let number = |c: char| c.is_ascii_digit() || c == ',';
        let start = chars[..i]
            .iter()
            .rposition(|&c| !number(c) && !"OolI|SB〇○".contains(c));
        let start = start.map_or(0, |at| at + 1);
        let end = chars[i..]
            .iter()
            .position(|&c| !number(c) && !"OolI|SB〇○".contains(c));
        let end = end.map_or(chars.len(), |at| i + at);
        let amount = chars[start..end].contains(&',')
            || chars.get(end) == Some(&'円')
            || (start > 0 && matches!(chars[start - 1], '¥' | '￥'));
        if amount && chars[start..end].iter().any(char::is_ascii_digit) {
            out[i] = digit;
        }
    }
    // 120.000円: a point where the thousands separator belongs.
    for i in 1..out.len().saturating_sub(4) {
        if out[i] == '.'
            && out[i - 1].is_ascii_digit()
            && out[i + 1..i + 4].iter().all(char::is_ascii_digit)
            && out[i + 4] == '円'
        {
            out[i] = ',';
        }
    }
    out.into_iter().collect()
}
