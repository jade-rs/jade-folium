use crate::{Finding, Kind, plain};
use folium_layout::Line;

/// A whole number of yen: `¥1,234`, `1,234円`, `金1,234円也`, `▲500`. None for anything else.
pub fn parse_amount(text: &str) -> Option<i64> {
    let text = plain(text);
    let mut rest = text.as_str();
    let mut sign = 1;
    loop {
        rest = if let Some(rest) = rest.strip_prefix(['¥', '\\', '金']) {
            rest
        } else if let Some(rest) = rest.strip_prefix(['-', '▲', '△', '−']) {
            sign = -1;
            rest
        } else {
            break;
        };
    }
    for suffix in ["-", "也", "円", "(税込)", "(税抜)"] {
        rest = rest.strip_suffix(suffix).unwrap_or(rest);
    }
    let rest = rest.strip_suffix('円').unwrap_or(rest);
    let mut groups = rest.split(',');
    let first = groups.next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let groups: Vec<_> = groups.collect();
    if !digits(first)
        || (!groups.is_empty() && first.len() > 3)
        || groups.iter().any(|g| g.len() != 3 || !digits(g))
    {
        return None;
    }
    rest.replace(',', "").parse::<i64>().ok().map(|n| sign * n)
}

/// An amount written in kanji, such as `金壱百弐拾万円也` or `百二十万円`.
pub fn kanji_amount(text: &str) -> Option<i64> {
    let text = plain(text);
    let text = text.strip_prefix('金').unwrap_or(&text);
    let text = text.split_once('円')?.0;
    let text = text.strip_suffix('也').unwrap_or(text);
    let digit = |c: char| {
        Some(match c {
            '一' | '壱' | '壹' => 1,
            '二' | '弐' | '貳' => 2,
            '三' | '参' | '參' => 3,
            '四' | '肆' => 4,
            '五' | '伍' => 5,
            '六' | '陸' => 6,
            '七' | '漆' => 7,
            '八' | '捌' => 8,
            '九' | '玖' => 9,
            _ => return None,
        })
    };
    let (mut total, mut section, mut number) = (0i64, 0i64, None);
    for c in text.chars() {
        if let Some(n) = digit(c) {
            if number.replace(n).is_some() {
                return None;
            }
            continue;
        }
        let small = match c {
            '十' | '拾' => 10,
            '百' | '佰' => 100,
            '千' | '仟' | '阡' => 1000,
            _ => 0,
        };
        if small > 0 {
            section += number.take().unwrap_or(1) * small;
            continue;
        }
        let large = match c {
            '万' | '萬' => 10_000,
            '億' => 100_000_000,
            _ => return None,
        };
        section += number.take().unwrap_or(0);
        total += section * large;
        section = 0;
    }
    let value = total + section + number.unwrap_or(0);
    (value > 0).then_some(value)
}

fn yen(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Lines side by side, from left to right.
fn rows(lines: &[Line]) -> Vec<Vec<&Line>> {
    let mut sorted: Vec<&Line> = lines.iter().collect();
    let middle = |line: &Line| line.bounds[0][1] + line.bounds[1][1] / 2.;
    sorted.sort_by(|a, b| middle(b).total_cmp(&middle(a)));
    let mut rows: Vec<Vec<&Line>> = Vec::new();
    for line in sorted {
        match rows.last_mut() {
            Some(row)
                if (middle(row[0]) - middle(line)).abs()
                    < 0.5 * row[0].bounds[1][1].min(line.bounds[1][1]) =>
            {
                row.push(line);
            }
            _ => rows.push(vec![line]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.bounds[0][0].total_cmp(&b.bounds[0][0]));
    }
    rows
}

fn center(line: &Line) -> f32 {
    line.bounds[0][0] + line.bounds[1][0] / 2.
}

/// A label and its amount, in one line or in the last amount to its right.
fn labelled<'a>(row: &[&'a Line], labels: &[&str]) -> Option<(&'a Line, i64)> {
    for (i, line) in row.iter().enumerate() {
        let text = plain(&line.text);
        let Some(label) = labels.iter().find(|label| text.starts_with(**label)) else {
            continue;
        };
        let rest = text[label.len()..].trim_start_matches([':', '(', ')', '税', '込', '抜']);
        if let Some(n) = parse_amount(rest) {
            return Some((line, n));
        }
        return row[i + 1..]
            .iter()
            .rev()
            .find_map(|line| parse_amount(&line.text).map(|n| (*line, n)));
    }
    None
}

const TOTALS: [&str; 7] = [
    "合計",
    "総合計",
    "総計",
    "ご請求金額",
    "御請求金額",
    "請求金額",
    "ご請求額",
];

pub fn check(pages: &[Vec<Line>]) -> Vec<Finding> {
    let mut out = Vec::new();
    for (page, lines) in pages.iter().enumerate() {
        let rows = rows(lines);
        let mut report = |kind, line: &Line, expected: i64| {
            out.push(Finding {
                page,
                kind,
                bounds: line.bounds,
                found: line.text.clone(),
                expected: yen(expected),
            });
        };

        // The columns of the first table that names all three.
        let header = rows.iter().enumerate().find_map(|(at, row)| {
            let column = |names: &[&str]| {
                row.iter()
                    .find(|line| names.contains(&plain(&line.text).as_str()))
                    .map(|line| center(line))
            };
            Some((
                at,
                column(&["数量"])?,
                column(&["単価"])?,
                column(&["金額", "価格", "小計"])?,
            ))
        });
        let subtotal = rows
            .iter()
            .find_map(|row| labelled(row, &["小計", "税抜合計", "税抜金額"]));
        let tax = rows
            .iter()
            .find_map(|row| labelled(row, &["消費税額", "消費税等", "消費税"]));
        let totals: Vec<_> = rows
            .iter()
            .filter_map(|row| labelled(row, &TOTALS))
            .collect();

        let mut sum = None;
        if let Some((at, quantity, price, amount)) = header {
            let reach = (price - quantity).abs().min((amount - price).abs()) * 0.6;
            for row in &rows[at + 1..] {
                if labelled(row, &["小計", "税抜", "消費税"]).is_some()
                    || labelled(row, &TOTALS).is_some()
                {
                    break;
                }
                let cell = |x: f32| {
                    row.iter()
                        .filter(|line| (center(line) - x).abs() <= reach)
                        .min_by(|a, b| (center(a) - x).abs().total_cmp(&(center(b) - x).abs()))
                        .and_then(|line| parse_amount(&line.text).map(|n| (*line, n)))
                };
                let Some((line, n)) = cell(amount) else {
                    continue;
                };
                *sum.get_or_insert(0) += n;
                if let (Some((_, q)), Some((_, p))) = (cell(quantity), cell(price))
                    && q.checked_mul(p) != Some(n)
                {
                    report(Kind::Row, line, q.saturating_mul(p));
                }
            }
        }

        if let (Some(sum), Some((line, n))) = (sum, subtotal)
            && sum != n
        {
            report(Kind::Sum, line, sum);
        }
        let base = subtotal.map(|(_, n)| n).or(sum);
        if let (Some(base), Some((line, n))) = (base, tax) {
            // Any rounding of either rate, or of a mix of both, is accepted.
            let (low, high) = (base * 8 / 100, (base * 10 + 99) / 100);
            if !(low..=high).contains(&n) {
                report(Kind::Tax, line, base / 10);
            }
        }
        if let Some(base) = base {
            for &(line, n) in &totals {
                let with_tax = base + tax.map_or(0, |(_, n)| n);
                // A total may leave the tax out if it is a line of its own.
                if n != with_tax && n != base {
                    let kind = if tax.is_some() || subtotal.is_some() {
                        Kind::Total
                    } else {
                        Kind::Sum
                    };
                    report(kind, line, with_tax);
                }
            }
        }
        if let Some(&(_, total)) = totals.first() {
            for line in lines {
                let text = plain(&line.text);
                if let Some(at) = text.find('金')
                    && let Some(n) = kanji_amount(&text[at..])
                    && totals.iter().all(|(_, other)| *other != n)
                {
                    report(Kind::Kanji, line, total);
                }
            }
        }
    }
    out
}
