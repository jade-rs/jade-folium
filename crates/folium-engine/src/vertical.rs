//! Japanese text set from top to bottom, columns running right to left.
use anyhow::{Result, ensure};
use reader_ops::edit::{
    Op,
    fonts::{Align, FontSpec, TextBox, measure, vertical_metrics},
};

/// One step down a column.
#[derive(Clone, Debug, PartialEq)]
struct Cell {
    text: String,
    turned: bool,
    /// Shift from the centered position, in ems, right and up.
    shift: [f64; 2],
    /// Height in ems.
    height: f64,
}

impl Cell {
    fn plain(&self) -> bool {
        !self.turned && self.shift == [0.; 2] && self.height == 1. && self.text.chars().count() == 1
    }
}

/// Characters drawn on their side in vertical text.
fn turns(c: char) -> bool {
    matches!(
        c,
        'ー' | '－'
            | '―'
            | '—'
            | '–'
            | '-'
            | '〜'
            | '～'
            | '…'
            | '‥'
            | '＝'
            | '='
            | '：'
            | ':'
            | '；'
            | '｜'
            | '（'
            | '）'
            | '('
            | ')'
            | '「'
            | '」'
            | '『'
            | '』'
            | '【'
            | '】'
            | '〔'
            | '〕'
            | '［'
            | '］'
            | '['
            | ']'
            | '〈'
            | '〉'
            | '《'
            | '》'
            | '｛'
            | '｝'
            | '{'
            | '}'
            | '→'
            | '←'
    )
}

fn small(c: char) -> bool {
    "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ".contains(c)
}

fn cells(text: &str, font: &FontSpec) -> Result<Vec<Cell>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let latin = |c: &char| c.is_ascii_alphanumeric() || "./,%&'@+_".contains(*c);
        let run = chars[at..].iter().take_while(|c| latin(c)).count();
        let word: String = chars[at..at + run].iter().collect();
        at += run.max(1);
        out.push(match run {
            0 => Cell {
                text: c.to_string(),
                turned: turns(c),
                shift: match c {
                    '、' | '。' | '，' | '．' => [0.6, 0.6],
                    c if small(c) => [0.1, 0.1],
                    _ => [0.; 2],
                },
                height: if c == ' ' { 0.5 } else { 1. },
            },
            // One letter, or a number of two digits, stands upright in one cell.
            1 | 2 if run == 1 || word.chars().all(|c| c.is_ascii_digit()) => Cell {
                text: word,
                turned: false,
                shift: [0.; 2],
                height: 1.,
            },
            _ => Cell {
                height: measure(font, &word, 1.)?,
                text: word,
                turned: true,
                shift: [0.; 2],
            },
        });
    }
    Ok(out)
}

/// Break text into columns no taller than `height`, keeping closing marks, small letters and
/// the like off the head of a column and opening brackets off its foot (JIS X 4051 basics).
fn columns(text: &str, font: &FontSpec, size: f64, height: f64) -> Result<Vec<Vec<Cell>>> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut column: Vec<Cell> = Vec::new();
        let mut used = 0.;
        let mut from = 0;
        for (to, _) in unicode_linebreak::linebreaks(paragraph) {
            let piece = cells(&paragraph[from..to], font)?;
            from = to;
            let length: f64 = piece.iter().map(|c| c.height * size).sum();
            if used > 0. && used + length > height + 0.01 {
                out.push(std::mem::take(&mut column));
                used = 0.;
            }
            for cell in piece {
                let step = cell.height * size;
                if used > 0. && used + step > height + 0.01 {
                    out.push(std::mem::take(&mut column));
                    used = 0.;
                }
                used += step;
                column.push(cell);
            }
        }
        out.push(column);
    }
    Ok(out)
}

pub struct Look<'a> {
    pub font: &'a FontSpec,
    pub size: f64,
    /// Distance between columns in ems.
    pub leading: f64,
    pub color: [f64; 3],
}

/// Set text in `rect` (`[left, top, right, bottom]` from the top left), from its right edge.
pub fn set(page: usize, text: &str, rect: [f64; 4], look: &Look) -> Result<Vec<Op>> {
    let [left, top, right, bottom] = rect;
    let size = look.size;
    let columns = columns(text, look.font, size, bottom - top)?;
    ensure!(
        size * (1. + (columns.len() as f64 - 1.) * look.leading) <= right - left + 0.01,
        "文字が枠に収まりません。枠を広げるか、文字を小さくしてください"
    );
    let mut ops = Vec::new();
    for (k, column) in columns.iter().enumerate() {
        let center = right - size / 2. - k as f64 * look.leading * size;
        let mut y = top;
        // Upright neighbors share one text box, and so one subset of the font.
        for group in column.chunk_by(|a, b| a.plain() && b.plain()) {
            let height: f64 = group.iter().map(|cell| cell.height * size).sum();
            let text = group.iter().map(|cell| cell.text.as_str());
            let text = text.collect::<Vec<_>>().join("\n");
            if !text.trim().is_empty() {
                let cell = &group[0];
                let length = if group.len() == 1 {
                    measure(look.font, &text, size)?
                } else {
                    size
                };
                let half = length.max(size) / 2.;
                let cx = center + cell.shift[0] * size;
                let cy = y + height / 2. - cell.shift[1] * size;
                // A kanji's middle lies 0.38 em above its baseline.
                let baseline = 0.88 * size - vertical_metrics(look.font, size).0;
                let origin = cy - height.min(group.len() as f64 * size) / 2.;
                let origin = if cell.turned { cy - size / 2. } else { origin } + baseline;
                ops.push(Op::AddText {
                    page,
                    item: TextBox {
                        text,
                        rect: [
                            cx - half,
                            origin,
                            cx + half,
                            if cell.turned { 2. * cy - origin } else { 0. },
                        ],
                        font: look.font.clone(),
                        size: if cell.turned || length <= size * 1.01 {
                            size
                        } else {
                            size * size / length
                        },
                        line_height: 1.,
                        color: look.color,
                        align: Align::Center,
                        rotate_deg: if cell.turned { -90. } else { 0. },
                        ..TextBox::default()
                    },
                });
            }
            y += height;
        }
    }
    Ok(ops)
}
