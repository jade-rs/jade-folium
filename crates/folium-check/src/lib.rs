//! Checks that need no model. They point at places a person should read again and change nothing.
use folium_layout::{Line, folded};
use serde::Serialize;

mod amount;
mod misread;
pub use amount::{kanji_amount, parse_amount};

type Bounds = [[f32; 2]; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Quantity times unit price differs from the row's amount.
    Row,
    /// The rows do not add up to the subtotal or total.
    Sum,
    Tax,
    /// Subtotal plus tax differs from the total.
    Total,
    /// An amount in kanji differs from the total in digits.
    Kanji,
    /// A letter that recognition often confuses, out of place among its neighbors.
    Misread,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub page: usize,
    pub kind: Kind,
    pub bounds: Bounds,
    /// The text as it is in the document.
    pub found: String,
    /// What it would be if the rest is right. A candidate, never applied by itself.
    pub expected: String,
}

/// Compare the amounts of each page that has a table with quantity, unit price and amount, or
/// lines for subtotal, tax and total.
pub fn amounts(pages: &[Vec<Line>]) -> Vec<Finding> {
    amount::check(pages)
}

/// Letters in recognized text that are likely another letter. Each finding is one whole line.
pub fn misreadings(pages: &[Vec<Line>]) -> Vec<Finding> {
    let mut out = Vec::new();
    for (page, lines) in pages.iter().enumerate() {
        for line in lines {
            let expected = misread::correct(&line.text);
            if expected != line.text {
                out.push(Finding {
                    page,
                    kind: Kind::Misread,
                    bounds: line.bounds,
                    found: line.text.clone(),
                    expected,
                });
            }
        }
    }
    out
}

/// Without spaces and in ordinary widths.
fn plain(text: &str) -> String {
    folded(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}
