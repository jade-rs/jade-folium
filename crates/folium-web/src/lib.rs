//! What web/worker.js calls. Structured values cross as JSON; PDF and PNG as bytes.
#![cfg(target_arch = "wasm32")]
use folium_engine::{Hit, Pdf};
use wasm_bindgen::prelude::*;

type Result<T> = std::result::Result<T, JsError>;

fn js(error: impl std::fmt::Display) -> JsError {
    JsError::new(&format!("{error:#}"))
}

/// Install the fonts and character maps that desktop builds carry in the executable.
#[wasm_bindgen]
pub fn install(fonts: &[u8], cmaps: &[u8]) -> bool {
    reader_core::install_web_standard_fonts(fonts) && reader_core::install_web_cmaps(cmaps)
}

#[wasm_bindgen]
pub struct Reader(Pdf);

#[wasm_bindgen]
impl Reader {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<Reader> {
        Pdf::open(bytes).map(Reader).map_err(js)
    }

    /// `[[width, height], ...]` in points.
    pub fn sizes(&self) -> Result<String> {
        Ok(serde_json::to_string(self.0.sizes())?)
    }

    pub fn audit(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0.audit().map_err(js)?)?)
    }

    /// Each page's lines, `[[{text, bounds}, ...], ...]`.
    pub fn lines(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0.index().map_err(js)?.lines)?)
    }

    pub fn page(&self, page: usize) -> Result<Vec<u8>> {
        self.0.page_image(page).map_err(js)
    }

    /// Takes `[{page, bounds}, ...]` and returns a new, inspected PDF.
    pub fn redact(&self, areas: &str) -> Result<Vec<u8>> {
        let hits: Vec<Hit> = serde_json::from_str(areas)?;
        self.0.redact(&hits).map_err(js)
    }
}
