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
