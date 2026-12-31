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
    while let Some(shorter) = ["-", "也", "円", "(税込)", "(税抜)"]
        .iter()
        .find_map(|suffix| rest.strip_suffix(suffix))
    {
        rest = shorter;
    }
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

/// A quantity or a unit price in thousandths, whatever unit follows it: `1.5`, `2式`, `¥8,000`.
fn measure(text: &str) -> Option<i64> {
    let text = plain(text);
    let (sign, text) = match text.strip_prefix(['-', '▲', '△', '−']) {
        Some(rest) => (-1, rest),
        None => (1, text.as_str()),
    };
    let text = text.trim_start_matches(['¥', '\\', '@']);
    let end = text.find(|c: char| !c.is_ascii_digit() && !matches!(c, ',' | '.'));
    let (number, unit) = text.split_at(end.unwrap_or(text.len()));
    if unit.chars().count() > 4 || unit.contains(|c: char| c.is_ascii_digit() || c == '%') {
        return None;
    }
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    if part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part: i64 = format!("{part:0<3}").parse().ok()?;
    let whole = parse_amount(whole)?.checked_mul(1000)?;
    Some(sign * (whole + part))
}

/// The name of a column without its spaces, unit and tax note.
fn column_name(text: &str) -> String {
    let text = plain(text);
    text.split('(').next().unwrap_or_default().to_owned()
}

#[derive(Clone, Copy)]
struct Columns {
    quantity: f32,
    price: f32,
    amount: f32,
}

impl Columns {
    fn find(row: &[&Line]) -> Option<Self> {
        let column = |names: &[&str]| {
            row.iter()
                .find(|line| names.contains(&column_name(&line.text).as_str()))
                .map(|line| center(line))
        };
        Some(Self {
            quantity: column(&["数量", "個数", "員数", "工数"])?,
            price: column(&["単価"])?,
            amount: column(&["金額", "価格", "小計"])?,
        })
    }

    fn cell<'a>(&self, row: &[&'a Line], x: f32) -> Option<&'a Line> {
        let gap = (self.price - self.quantity)
            .abs()
            .min((self.amount - self.price).abs());
        row.iter()
            .filter(|line| (center(line) - x).abs() <= gap * 0.6)
            .min_by(|a, b| (center(a) - x).abs().total_cmp(&(center(b) - x).abs()))
            .copied()
    }
}

/// What a row under the items says.
#[derive(Clone, Copy, PartialEq)]
enum Label {
    Subtotal,
    Tax,
    /// Repeats an amount that another row already holds, such as the base of one tax rate.
    Note,
    Total,
}

/// What a total is called at its end: `合計`, `御見積合計`, `今回ご請求額`.
const TOTALS: [&str; 10] = [
    "総額",
    "合計",
    "総計",
    "合計金額",
    "合計額",
    "税込金額",
    "請求金額",
    "請求額",
    "見積金額",
    "見積額",
];

impl Label {
    /// The label a text is, once its amount and notes in parentheses are taken off.
    fn of(text: &str) -> Option<Self> {
        let name = text.split(['(', ':', '¥', '\\']).next().unwrap_or_default();
        let name = name.trim_end_matches(|c: char| c.is_ascii_digit() || ",-▲△円".contains(c));
        let is = |labels: &[&str]| labels.iter().any(|label| name.ends_with(label));
        if ["対象", "うち", "内消費税", "繰越"]
            .iter()
            .any(|note| text.contains(note))
        {
            Some(Self::Note)
        } else if text.contains("消費税") && !text.contains("合計") {
            Some(Self::Tax)
        } else if is(&["小計", "税抜合計", "税抜金額"]) {
            Some(Self::Subtotal)
        } else if is(&TOTALS) {
            Some(Self::Total)
        } else {
            None
        }
    }
}

/// The amounts a row names. An amount is in the line of its label or in the last of the amounts
/// that follow it, so `合計 8 735,000` gives 735,000.
fn labelled<'a>(row: &[&'a Line]) -> Vec<(Label, Option<(&'a Line, i64)>)> {
    let mut out: Vec<(Label, Option<(&Line, i64)>)> = Vec::new();
    // A label set wide, such as `小　　計`, is read as one line for each letter.
    let mut letters = String::new();
    for line in row {
        let text = plain(&line.text);
        if let Some(n) = parse_amount(&text) {
            letters.clear();
            if let Some((_, amount)) = out.last_mut() {
                *amount = Some((line, n));
            }
            continue;
        }
        if text.chars().count() <= 2 {
            letters.push_str(&text);
        } else {
            letters.clear();
        }
        if let Some(label) = Label::of(&text) {
            let digits = text.rfind(|c: char| !c.is_ascii_digit() && !"¥\\,-▲△−円也".contains(c));
            let bare = ["(税込)", "(税抜)"]
                .iter()
                .find_map(|note| text.strip_suffix(note))
                .and_then(|text| text.find(['¥', '\\']).map(|at| &text[at..]));
            let tail = digits.map_or("", |at| {
                let after = at + text[at..].chars().next().map_or(0, char::len_utf8);
                &text[after..]
            });
            let amount = parse_amount(tail).or_else(|| parse_amount(bare?));
            out.push((label, amount.map(|n| (*line, n))));
        } else if let Some(label) = Label::of(&letters) {
            out.push((label, None));
        }
    }
    out
}

/// One bill. Its items may run over several pages.
#[derive(Default)]
struct Bill<'a> {
    columns: Option<Columns>,
    /// Whether an item has been read.
    listed: bool,
    sum: i64,
    /// The items since the last subtotal.
    section: i64,
    subtotals: Vec<i64>,
    taxes: Vec<(usize, &'a Line, i64)>,
    /// Shipping, discounts, withheld tax and whatever else is written among the totals.
    others: Vec<i64>,
    totals: Vec<(usize, &'a Line, i64)>,
    /// The totals below the items have begun.
    closing: bool,
}

impl<'a> Bill<'a> {
    fn read(&mut self, page: usize, row: &[&'a Line], out: &mut Vec<Finding>) {
        let labels = labelled(row);
        if !labels.is_empty() {
            for (label, amount) in labels {
                let Some((line, n)) = amount else { continue };
                self.closing |= self.listed && label != Label::Note;
                match label {
                    Label::Subtotal => {
                        if self.listed && n != self.section && n != self.sum {
                            out.push(finding(page, Kind::Sum, line, self.section));
                        }
                        self.section = 0;
                        self.subtotals.push(n);
                    }
                    Label::Tax => self.taxes.push((page, line, n)),
                    Label::Total => self.totals.push((page, line, n)),
                    Label::Note => (),
                }
            }
            return;
        }
        let Some(columns) = self.columns else { return };
        let Some(line) = columns.cell(row, columns.amount) else {
            return;
        };
        let Some(n) = parse_amount(&line.text) else {
            return;
        };
        let part = |x| columns.cell(row, x).and_then(|line| measure(&line.text));
        let product = part(columns.quantity)
            .zip(part(columns.price))
            .and_then(|(q, p)| q.checked_mul(p));
        if self.closing && product.is_none() {
            if row.len() > 1 {
                self.others.push(n);
            }
            return;
        }
        if let Some(product) = product {
            let low = product.div_euclid(1_000_000);
            let high = low + i64::from(product.rem_euclid(1_000_000) > 0);
            if !(low..=high).contains(&n) {
                out.push(finding(page, Kind::Row, line, low));
            }
        }
        self.listed = true;
        self.sum += n;
        self.section += n;
    }

    /// Every sum of the base and some of the other rows. Money withheld may be written without
    /// a minus sign.
    fn reachable(&self, base: i64) -> Vec<i64> {
        let mut sums = vec![base];
        for &n in &self.others {
            sums.extend(sums.clone().iter().flat_map(|sum| [sum + n, sum - n.abs()]));
        }
        sums
    }

    fn finish(self, out: &mut Vec<Finding>) {
        let base = match self.subtotals[..] {
            [one] => one,
            _ if self.listed => self.sum,
            _ => return,
        };
        // More rows than a bill ends with: something else was read as its totals.
        if self.others.len() > 6 {
            return;
        }
        let mut tax = self.taxes.iter().map(|(_, _, n)| n).sum::<i64>();
        // A total of the taxes beside the tax of each rate.
        if self.taxes.len() > 2
            && let Some((_, _, whole)) = self.taxes.iter().find(|(_, _, n)| 2 * n == tax)
        {
            tax = *whole;
        }
        let sums = self.reachable(base);
        if let Some(&(page, line, _)) = self.taxes.first() {
            // Any rounding of either rate, or of a mix of both, is accepted.
            let fits = sums.iter().any(|sum| {
                let (sum, tax) = (sum.abs(), tax.abs());
                (sum * 8 / 100..=(sum * 10 + 99) / 100).contains(&tax)
            });
            if !fits {
                out.push(finding(page, Kind::Tax, line, base / 10));
            }
        }
        let with_tax = self.reachable(base + tax);
        for &(page, line, n) in &self.totals {
            // A total may leave the tax out if it is a line of its own.
            if !sums.contains(&n) && !with_tax.contains(&n) {
                let kind = if self.taxes.is_empty() && self.subtotals.is_empty() {
                    Kind::Sum
                } else {
                    Kind::Total
                };
                out.push(finding(
                    page,
                    kind,
                    line,
                    base + tax + self.others.iter().sum::<i64>(),
                ));
            }
        }
    }
}

fn finding(page: usize, kind: Kind, line: &Line, expected: i64) -> Finding {
    Finding {
        page,
        kind,
        bounds: line.bounds,
        found: line.text.clone(),
        expected: yen(expected),
    }
}

pub fn check(pages: &[Vec<Line>]) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut bill = Bill::default();
    for (page, lines) in pages.iter().enumerate() {
        if bill.closing {
            std::mem::take(&mut bill).finish(&mut out);
        }
        let mut totals = Vec::new();
        for row in rows(lines) {
            if let Some(columns) = Columns::find(&row) {
                if bill.closing {
                    std::mem::take(&mut bill).finish(&mut out);
                }
                bill.columns = Some(columns);
                continue;
            }
            bill.read(page, &row, &mut out);
            totals.extend(
                labelled(&row)
                    .into_iter()
                    .filter(|(label, _)| *label == Label::Total)
                    .filter_map(|(_, amount)| Some(amount?.1)),
            );
        }
        if let Some(&total) = totals.first() {
            for line in lines {
                let text = plain(&line.text);
                if let Some(at) = text.find('金')
                    && (at == 0 || text.contains('也'))
                    && let Some(n) = kanji_amount(&text[at..])
                    && !totals.contains(&n)
                {
                    out.push(finding(page, Kind::Kanji, line, total));
                }
            }
        }
    }
    bill.finish(&mut out);
    out
}
