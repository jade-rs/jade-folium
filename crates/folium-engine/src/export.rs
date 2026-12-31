//! Other file formats made from a PDF's text and tables.
use crate::Pdf;
use anyhow::{Result, ensure};
use reader_core::CancelToken;
use reader_export::{Format as Target, Options};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Word,
    Excel,
    Markdown,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Word => "docx",
            Self::Excel => "xlsx",
            Self::Markdown => "md",
        }
    }
}

impl Pdf {
    /// Convert the text layer and its tables. Scanned pages need a text layer first.
    pub fn export(&self, format: Format) -> Result<Vec<u8>> {
        let pages: Vec<usize> = (0..self.sizes().len()).collect();
        let mut readable = false;
        for &page in &pages {
            readable |= !self.doc.text_page(page)?.chars.is_empty();
        }
        ensure!(
            readable,
            "文字がありません。スキャンした文書は先に文字認識をしてください"
        );
        let options = Options {
            format: match format {
                Format::Word => Target::Docx,
                Format::Excel => Target::Xlsx,
                Format::Markdown => Target::Markdown,
            },
            ..Options::default()
        };
        let mut out = Vec::new();
        let report = reader_export::export(
            &self.doc,
            &pages,
            &options,
            None,
            &CancelToken::new(),
            &mut out,
        )?;
        ensure!(
            format != Format::Excel || !report.tables.is_empty(),
            "書き出せる表が見つかりません"
        );
        Ok(out)
    }
}
