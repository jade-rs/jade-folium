//! Shared layout coordinates for PDF, OCR and translation.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Line {
    pub text: String,
    /// [[left, bottom], [width, height]] in PDF points, origin at the lower left.
    pub bounds: [[f32; 2]; 2],
}

pub fn plain_text(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Text for matching: full-width letters and digits, half-width kana and vertical forms become
/// the ordinary ones. A PDF often returns another form than the one that was written.
pub fn folded(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    text.nfkc().collect()
}
