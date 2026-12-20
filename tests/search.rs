use folium::{
    layout::Line,
    search::{Search, find},
};
use serde::Deserialize;
use serde_json::json;

fn pages() -> [Vec<Line>; 3] {
    let line = |text: &str, y| Line {
        text: text.to_owned(),
        bounds: [[10., y], [80., 16.]],
    };
    [
        vec![line("契約 PDF", 750.), line("pdf / Pdf", 710.)],
        vec![],
        vec![line("請求", 740.), line("契約 pdf", 690.)],
    ]
}

#[test]
fn results_keep_reading_order_and_line_geometry() {
    let hits = find(pages(), " pDf ");
    let lines: Vec<_> = hits
        .iter()
        .map(|h| (h.page, h.text.as_str(), h.bounds))
        .collect();
    assert_eq!(
        lines,
        [
            (0, "契約 PDF", [[10., 750.], [80., 16.]]),
            (0, "pdf / Pdf", [[10., 710.], [80., 16.]]),
            (2, "契約 pdf", [[10., 690.], [80., 16.]]),
        ]
    );
    assert!(find(pages(), ".*").is_empty());
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Command {
    Query { value: String },
    Click { index: usize },
    Move { value: Direction },
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Next,
    Previous,
}

#[test]
fn saved_search_history() {
    let steps = tenkei::read_trace(include_str!("../specs/search.itf.json")).unwrap();
    let pages = pages();
    let mut search = Search::default();
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for step in steps {
        match serde_json::from_value(step.command).unwrap() {
            Command::Query { value } => search.reset(find(&pages, &value)),
            Command::Click { index } => search.select(index),
            Command::Move {
                value: Direction::Next,
            } => search.next_match(),
            Command::Move {
                value: Direction::Previous,
            } => search.previous_match(),
        }
        expected.push(step.expected);
        actual.push(json!({
            "count": search.hits().len(),
            "position": search.current().map_or(0,|i|i+1),
            "page": search.current().map_or(0,|i|search.hits()[i].page+1),
        }));
    }
    tenkei::compare("search.navigation", &expected, &actual).unwrap();
}
