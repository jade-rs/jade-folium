use folium::pdf::Review;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
enum Command {
    Open(usize),
    Toggle(usize),
    Append(usize),
}

#[test]
fn saved_selection_history() {
    let steps = tenkei::read_trace(include_str!("../specs/review.itf.json")).unwrap();
    let mut review = Review::new(0);
    let mut count = 0;
    let mut expected = Vec::new();
    let mut actual = Vec::new();

    for step in steps {
        match serde_json::from_value(step.command).unwrap() {
            Command::Open(n) => {
                count = n;
                review = Review::new(n);
            }
            Command::Append(n) => {
                count += n;
                review.extend(n);
            }
            Command::Toggle(id) => review.toggle(id),
        }
        let export = review.export();
        let visible: Vec<_> = (0..=count).filter(|&id| review.selected(id)).collect();
        assert_eq!(visible, export.as_deref().unwrap_or_default());
        expected.push(step.expected);
        actual.push(json!({ "enabled": export.is_some(), "ids": export.unwrap_or_default() }));
    }

    tenkei::compare("review.selection", &expected, &actual).unwrap();
}
