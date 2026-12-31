use gpui::{prelude::*, *};
use std::borrow::Cow;

pub struct Icons;
impl AssetSource for Icons {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let d = match path {
            "tools" => {
                "M4 4H20Q21 4 21 5V19Q21 20 20 20H4Q3 20 3 19V5Q3 4 4 4M15 4V20M17 8H19M17 11H19"
            }
            "sidebar" => {
                "M4 4H20Q21 4 21 5V19Q21 20 20 20H4Q3 20 3 19V5Q3 4 4 4M9 4V20M5 8H7M5 11H7"
            }
            "body" => "M4 6H20M4 10H15M4 14H20M4 18H13",
            "data" => "M4 5H7V8H4ZM11 6.5H20M4 11H7V14H4ZM11 12.5H20M4 17H7V20H4ZM11 18.5H20",
            "lang" => "M2 6H14M8 3V6M12 6Q11 13 3 17M5 9Q6 12 10 14M12 21L17 9L22 21M14 17H20",
            "ink" => {
                "M4 14L14 4Q15 3 16 4L20 8Q21 9 20 10L11 19H8ZM11 7L17 13M4 19L3 21H6M15 20H21"
            }
            "folder" => "M3 18V5Q3 4 4 4H9L11 7H20Q21 7 21 8V10M3 19L6 11H22L19 19Z",
            "lock" => {
                "M6 10H18Q19 10 19 11V19Q19 20 18 20H6Q5 20 5 19V11Q5 10 6 10M8 10V7A4 4 0 0 1 16 7V10M12 14V16"
            }
            "prev" => "M14.5 6L8.5 12L14.5 18",
            "next" => "M9.5 6L15.5 12L9.5 18",
            "plus" => "M5 12H19M12 5V19",
            "minus" => "M5 12H19",
            "copy" => "M8 8H20V21H8ZM4 16V3H16",
            "check" => "M5 12L10 17L19 7",
            "close" => "M6 6L18 18M18 6L6 18",
            "scan" => "M8 4H4V8M16 4H20V8M4 16V20H8M20 16V20H16M8 10H16M8 14H14",
            "spinner" => "M20 12A8 8 0 1 1 12 4",
            "save" => "M12 3V15M7 10L12 15L17 10M4 15V20H20V15",
            "page" => "M5 3H14L19 8V21H5ZM14 3V8H19M9 12H15M9 16H14",
            "mark" => "M3 9L12 4L21 9L12 14ZM3 13L12 18L21 13M3 17L12 22L21 17",
            "undo" => "M8 5L4 9L8 13M4 9H14A5 5 0 0 1 14 19H9",
            "redo" => "M16 5L20 9L16 13M20 9H10A5 5 0 0 0 10 19H15",
            "alert" => "M12 8V13M12 16V16.5M12 3A9 9 0 1 1 11.9 3",
            _ => return Ok(None),
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" d="{d}"/></svg>"#
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
pub fn icon(name: &'static str) -> Svg {
    svg()
        .text_color(rgb(crate::theme::INK))
        .path(name)
        .size(px(16.))
        .flex_none()
}
