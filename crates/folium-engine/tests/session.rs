#![cfg(target_os = "macos")]
use folium_engine::*;
use folium_layout::Line;

fn ink(width: f32) -> Ink {
    Ink {
        stroke: Some([0.; 3]),
        fill: None,
        width,
    }
}

fn add(session: &mut Session, page: usize, x: f32, y: f32, w: f32, text: &str, align: Align) {
    let style = Style {
        size: 11.,
        align,
        ..Style::default()
    };
    let bounds = [[x, y], [w, 16.]];
    let text = text.into();
    session
        .apply(Edit::AddText {
            page,
            bounds,
            text,
            style,
        })
        .unwrap();
}

/// An invoice with a ruled table, made with the edits themselves.
fn invoice() -> Session {
    let mut s = Session::open(blank()).unwrap();
    add(&mut s, 0, 230., 770., 140., "御請求書", Align::Center);
    let rows = [
        ["品目", "数量", "単価", "金額"],
        ["設計", "2", "50,000", "100,000"],
        ["保守", "1", "20,000", "20,000"],
        ["合計", "", "", "120,000"],
    ];
    let columns = [60., 240., 320., 420., 535.];
    for (r, row) in rows.iter().enumerate() {
        let y = 660. - 24. * r as f32;
        for (c, text) in row.iter().enumerate() {
            let (x, w) = (columns[c], columns[c + 1] - columns[c]);
            let shape = Shape::Rect([[x, y], [w, 24.]]);
            s.apply(Edit::Draw {
                page: 0,
                shape,
                ink: ink(0.7),
            })
            .unwrap();
            if !text.is_empty() {
                let align = if c == 0 { Align::Left } else { Align::Right };
                add(&mut s, 0, x + 4., y + 5., w - 8., text, align);
            }
        }
    }
    s
}

fn blank() -> Vec<u8> {
    objects_to_pdf(&[
        "<</Type/Catalog/Pages 2 0 R>>",
        "<</Type/Pages/Count 1/Kids[3 0 R]>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>",
    ])
}

fn objects_to_pdf(objects: &[&str]) -> Vec<u8> {
    let count = objects.len() + 1;
    let mut out = String::from("%PDF-1.7\n");
    let mut xref = format!("xref\n0 {count}\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let at = out.len();
    out += &format!("{xref}trailer<</Size {count}/Root 1 0 R>>\nstartxref\n{at}\n%%EOF");
    out.into_bytes()
}

fn text(session: &Session, page: usize) -> String {
    session.view().index().unwrap().texts[page].clone()
}

fn run(session: &Session, page: usize, text: &str) -> TextRun {
    let mut runs = session.runs(page).unwrap().into_iter();
    runs.find(|run| run.text.contains(text)).unwrap()
}

const TERMS: &str = "本契約は、甲及び乙が相互に協力し、「秘密情報」（以下「本情報」という。）の取扱いについて定めるものとする。乙は、甲の事前の書面による承諾を得ることなく、本情報を第三者に開示してはならない。";

#[test]
fn a_table_is_exported_with_its_cells() {
    let session = invoice();
    let markdown = session.view().export(Format::Markdown).unwrap();
    let markdown = String::from_utf8(markdown).unwrap();
    assert!(
        markdown.contains("| 設計 | 2 | 50,000 | 100,000 |"),
        "{markdown}"
    );
    for format in [Format::Word, Format::Excel] {
        assert!(session.view().export(format).unwrap().starts_with(b"PK"));
    }
    let empty = Session::open(blank()).unwrap();
    assert!(empty.view().export(Format::Word).is_err());
}

#[test]
fn a_table_cell_is_rewritten_between_its_rules() {
    let mut s = invoice();
    let old = run(&s, 0, "100,000");
    let cell = [[424., old.bounds[0][1]], [107., old.bounds[1][1]]];
    let color = s.ink(0, old.bounds).unwrap();
    assert_eq!(color, [0.; 3]);
    let style = Style {
        font: Font::like(&old.font),
        size: old.size,
        color,
        align: Align::Right,
        vertical: false,
    };
    s.apply(Edit::Rewrite {
        page: 0,
        areas: vec![cell],
        text: "1,500,000".into(),
        style,
    })
    .unwrap();
    let new = run(&s, 0, "1,500,000");
    let right = |b: Bounds| b[0][0] + b[1][0];
    assert!(
        (right(new.bounds) - right(old.bounds)).abs() < 1.,
        "stays aligned"
    );
    assert!(!text(&s, 0).contains("100,000\n20"), "{}", text(&s, 0));
    let markdown = String::from_utf8(s.view().export(Format::Markdown).unwrap()).unwrap();
    assert!(
        markdown.contains("| 設計 | 2 | 50,000 | 1,500,000 |"),
        "{markdown}"
    );

    // A line with blank paper to its right may grow past its box.
    let title = run(&s, 0, "請求書");
    let longer = "請求書（二〇二六年十二月分）";
    s.apply(Edit::Rewrite {
        page: 0,
        areas: vec![title.bounds],
        text: longer.into(),
        style: Style {
            size: title.size,
            ..Style::default()
        },
    })
    .unwrap();
    let new = run(&s, 0, longer);
    assert!(new.bounds[1][0] > title.bounds[1][0] * 2.);
    assert!(
        (new.bounds[0][1] - title.bounds[0][1]).abs() < 0.5,
        "keeps its baseline"
    );

    // Too long for the cell: nothing changes.
    let before = s.file().clone();
    let long = Edit::Rewrite {
        page: 0,
        areas: vec![cell],
        text: "1,500,000,000,000,000,000,000".into(),
        style: Style::default(),
    };
    assert!(s.apply(long).is_err());
    assert_eq!(*s.file(), before);
}

#[test]
fn a_japanese_paragraph_is_broken_again_by_the_rules_of_the_language() {
    let mut s = Session::open(blank()).unwrap();
    let style = Style {
        size: 11.,
        font: Font::Mincho,
        color: [0.1, 0.2, 0.6],
        ..Style::default()
    };
    let bounds = [[60., 600.], [300., 100.]];
    s.apply(Edit::AddText {
        page: 0,
        bounds,
        text: TERMS.into(),
        style: style.clone(),
    })
    .unwrap();
    let (lines, found) = s.paragraphs(0).unwrap().remove(0);
    assert_eq!(found, TERMS, "lines are joined without spaces");

    let longer = found.replace(
        "協力し、",
        "協力し、誠意をもって協議のうえ、必要に応じて書面を取り交わし、",
    );
    s.apply(Edit::SetParagraph {
        page: 0,
        lines: lines.clone(),
        text: longer.clone(),
    })
    .unwrap();
    let mut found = s.paragraphs(0).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let (more, found) = found.remove(0);
    assert_eq!(found, longer);
    assert!(more.len() > lines.len());
    for line in text(&s, 0).lines() {
        assert!(!line.starts_with(['、', '。', '」', '）', 'っ']), "{line}");
        assert!(!line.ends_with(['「', '（']), "{line}");
    }
    let runs = s.runs(0).unwrap();
    let fonts: Vec<_> = runs
        .iter()
        .filter(|r| !r.text.is_empty())
        .map(|r| &r.font)
        .collect();
    assert!(fonts.iter().all(|font| font.contains("Min")), "{fonts:?}");
    let color = s.ink(0, more[more.len() - 1]).unwrap();
    assert!(
        color[2] > color[0] + 0.3,
        "added lines take the color: {color:?}"
    );

    // Shorter again: no line is left behind.
    s.apply(Edit::SetParagraph {
        page: 0,
        lines: more,
        text: "本契約は終了した。".into(),
    })
    .unwrap();
    assert_eq!(text(&s, 0), "本契約は終了した。");

    // With something right below, a paragraph may not grow over it.
    let mut s = Session::open(blank()).unwrap();
    let body = Edit::AddText {
        page: 0,
        bounds,
        text: TERMS.into(),
        style,
    };
    s.apply(body).unwrap();
    let (lines, _) = s.paragraphs(0).unwrap().remove(0);
    let bottom = lines.last().unwrap()[0][1];
    let shape = Shape::Rect([[60., bottom - 30.], [200., 20.]]);
    s.apply(Edit::Draw {
        page: 0,
        shape,
        ink: ink(1.),
    })
    .unwrap();
    let grown = Edit::SetParagraph {
        page: 0,
        lines,
        text: longer,
    };
    let error = s.apply(grown).unwrap_err().to_string();
    assert!(error.contains("余白"), "{error}");
}

#[test]
fn a_name_spread_over_its_field_is_found() {
    let mut s = Session::open(blank()).unwrap();
    for (x, text) in [
        (100., "氏名"),
        (200., "山"),
        (236., "田"),
        (272., "太"),
        (308., "郎"),
    ] {
        s.apply(Edit::AddText {
            page: 0,
            bounds: [[x, 500.], [40., 20.]],
            text: text.into(),
            style: Style {
                size: 12.,
                ..Style::default()
            },
        })
        .unwrap();
    }
    let found = s.view().find("山田太郎").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].areas.len(), 4);
}

fn placed(texts: &[(Bounds, &str, bool)]) -> Session {
    let mut s = Session::open(blank()).unwrap();
    for &(bounds, text, vertical) in texts {
        s.apply(Edit::AddText {
            page: 0,
            bounds,
            text: text.into(),
            style: Style {
                size: 12.,
                vertical,
                ..Style::default()
            },
        })
        .unwrap();
    }
    s
}

#[test]
fn a_word_goes_on_in_the_next_line_only_when_it_is_close() {
    let s = placed(&[
        // A note in two short lines, the second of which starts further left.
        ([[130., 700.], [60., 20.]], "所管は内閣", false),
        ([[100., 685.], [60., 20.]], "府の一課", false),
        ([[100., 500.], [60., 20.]], "所管は財務", false),
        ([[100., 300.], [60., 20.]], "省の一課", false),
    ]);
    assert_eq!(s.view().find("内閣府").unwrap().len(), 1);
    assert!(s.view().find("財務省").unwrap().is_empty());
}

/// Two columns whose font says its characters are 1.45 em high, so their boxes overlap.
#[test]
fn a_word_is_found_in_a_column_of_characters_with_high_boxes() {
    let mut content = String::from("BT /F 9 Tf ");
    for (x, column) in [(100, "所管は内閣府の担当課"), (90, "別の列がすぐ横に続く")]
    {
        for (row, c) in column.chars().enumerate() {
            let y = 700 - 9 * row;
            content += &format!("1 0 0 1 {x} {y} Tm <{:04x}> Tj ", u32::from(c));
        }
    }
    content += "ET";
    let stream = format!(
        "<< /Length {} >> stream\n{content}\nendstream",
        content.len()
    );
    let bytes = objects_to_pdf(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 800] /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>",
        &stream,
        "<< /Type /Font /Subtype /Type0 /BaseFont /Tall /Encoding /UniJIS-UCS2-H /DescendantFonts [6 0 R] >>",
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /Tall /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 2 >> /DW 1000 /FontDescriptor 7 0 R >>",
        "<< /Type /FontDescriptor /FontName /Tall /Flags 4 /FontBBox [0 -350 1000 1100] /ItalicAngle 0 /Ascent 1100 /Descent -350 /CapHeight 700 /StemV 80 >>",
    ]);
    let found = Pdf::open(bytes).unwrap().find("内閣府").unwrap();
    assert_eq!(found.len(), 1);
}

#[test]
fn a_white_box_has_no_line_around_it_and_a_small_one_no_label() {
    let pdf = Pdf::open(blank()).unwrap();
    let hit = |side: f32| Hit {
        page: 0,
        text: String::new(),
        bounds: [[100., 500.], [side, side]],
    };
    let look = Look {
        fill: Fill::White,
        label: "非開示".into(),
    };
    let done = pdf.redact_with(&[hit(4.)], false, &look).unwrap();
    assert_eq!((done.method, done.labels), (Method::Removed, 0));
    let plain = Look {
        label: String::new(),
        ..look
    };
    let done = pdf.redact_with(&[hit(50.)], false, &plain).unwrap();
    let saved = Pdf::open(done.bytes).unwrap();
    assert!(saved.page_image(0).unwrap() == pdf.page_image(0).unwrap());
}

#[test]
fn boxes_have_a_color_and_a_reason_and_nothing_else() {
    let s = placed(&[
        (
            [[100., 700.], [300., 20.]],
            "担当者の山田太郎が確認した",
            false,
        ),
        ([[440., 520.], [14., 160.]], "代表取締役見本山花子", true),
        ([[100., 500.], [300., 20.]], "この行は残る", false),
    ]);
    let pdf = s.view();
    let hits: Vec<_> = ["山田太郎", "見本山花子"]
        .iter()
        .flat_map(|name| pdf.find(name).unwrap())
        .flat_map(|found| found.areas)
        .map(|bounds| Hit {
            page: 0,
            text: String::new(),
            bounds,
        })
        .collect();
    for fill in [Fill::Black, Fill::Gray, Fill::White] {
        for as_images in [false, true] {
            let look = Look {
                fill,
                label: "非開示".into(),
            };
            let done = pdf.redact_with(&hits, as_images, &look).unwrap();
            assert_eq!((done.reason, done.labels), (None, 2));
            let text = Pdf::open(done.bytes)
                .unwrap()
                .index()
                .unwrap()
                .texts
                .remove(0);
            assert_eq!(text.matches("非開示").count(), 2, "{text}");
            assert!(!text.contains("太郎") && !text.contains("花子"), "{text}");
            assert_eq!(text.contains("この行は残る"), !as_images, "{text}");
        }
    }
    let long = Look {
        label: "理由".repeat(20),
        ..Look::default()
    };
    assert!(pdf.redact_with(&hits, false, &long).is_err());
}

/// The columns are so close that characters side by side look like lines.
#[test]
fn a_name_in_columns_that_stand_close_together_is_found() {
    let mut s = Session::open(blank()).unwrap();
    let columns = [
        "東京都見本市架空町一",
        "代表取締役見本山花子",
        "左記のとおりであります",
    ];
    for (x, text) in [440., 427.9, 415.8].into_iter().zip(columns) {
        s.apply(Edit::AddText {
            page: 0,
            bounds: [[x, 520.], [14., 160.]],
            text: text.into(),
            style: Style {
                size: 12.,
                vertical: true,
                ..Style::default()
            },
        })
        .unwrap();
    }
    let lines = s.view().index().unwrap().lines.remove(0);
    let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(texts, columns);
    let found = s.view().find("見本山花子").unwrap();
    assert_eq!(found.len(), 1);
    let [[_, _], [w, h]] = found[0].areas[0];
    assert!(w < 14. && h > 50., "one column: {:?}", found[0].areas);
    let hit = Hit {
        page: 0,
        text: String::new(),
        bounds: found[0].areas[0],
    };
    let done = s.view().redact(&[hit]).unwrap();
    assert_eq!((done.method, done.reason), (Method::Removed, None));
}

#[test]
fn vertical_text_is_set_found_and_changed_as_columns() {
    let mut s = Session::open(blank()).unwrap();
    let style = Style {
        size: 12.,
        font: Font::Mincho,
        vertical: true,
        ..Style::default()
    };
    let bounds = [[440., 520.], [100., 260.]];
    s.apply(Edit::AddText {
        page: 0,
        bounds,
        text: TERMS.into(),
        style: style.clone(),
    })
    .unwrap();
    let index = s.view().index().unwrap();
    let lines = &index.lines[0];
    let joined: String = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(joined, TERMS);
    assert!(lines.len() < 6 && lines.iter().all(|l| l.bounds[1][1] > l.bounds[1][0]));
    assert!(
        lines
            .windows(2)
            .all(|w| w[0].bounds[0][0] > w[1].bounds[0][0]),
        "right to left"
    );

    let areas: Vec<_> = lines.iter().map(|line| line.bounds).collect();
    let changed = TERMS.replace("書面", "電子メール");
    let shorter = changed.replace("相互に", "");
    s.apply(Edit::Rewrite {
        page: 0,
        areas,
        text: shorter.clone(),
        style,
    })
    .unwrap();
    let joined = text(&s, 0).replace('\n', "");
    assert_eq!(joined, shorter);
}

#[test]
fn words_in_a_scan_are_replaced_in_the_picture_itself() {
    let source = invoice();
    let picture = source.view().page_image(0).unwrap();
    let mut s = Session::open(blank()).unwrap();
    let full = [[0., 0.], [595., 842.]];
    s.apply(Edit::AddImage {
        page: 0,
        bounds: full,
        image: picture.into(),
    })
    .unwrap();
    assert_eq!(text(&s, 0), "");
    let lines: Vec<Line> = source.view().index().unwrap().lines[0].clone();
    s.apply(Edit::TextLayer { page: 0, lines }).unwrap();
    assert!(text(&s, 0).contains("100,000"));

    let index = s.view().index().unwrap();
    let old = index.lines[0]
        .iter()
        .find(|l| l.text == "100,000")
        .unwrap()
        .bounds;
    let area = [[424., old[0][1] - 1.], [109., 14.]];
    let style = Style {
        size: 11.,
        align: Align::Right,
        ..Style::default()
    };
    s.apply(Edit::Rewrite {
        page: 0,
        areas: vec![area],
        text: "150,000".into(),
        style,
    })
    .unwrap();
    let now = text(&s, 0);
    assert!(
        now.contains("150,000") && !now.contains("\n100,000"),
        "{now}"
    );
    // Without the new words the picture itself is blank there.
    let index = s
        .runs(0)
        .unwrap()
        .iter()
        .find(|r| r.text == "150,000")
        .unwrap()
        .index;
    let gone = Edit::SetText {
        page: 0,
        run: index,
        text: String::new(),
    };
    s.apply(gone).unwrap();
    assert_eq!(s.ink(0, area).unwrap(), [1.; 3]);
}

#[test]
fn pictures_shapes_and_marks() {
    let mut s = invoice();
    let picture: Blob = invoice().view().thumbnail(0, 80.).unwrap().into();
    let bounds = [[60., 200.], [60., 84.]];
    s.apply(Edit::AddImage {
        page: 0,
        bounds,
        image: picture.clone(),
    })
    .unwrap();
    let near =
        |a: Bounds, b: Bounds| (0..2).all(|i| (0..2).all(|j| (a[i][j] - b[i][j]).abs() < 0.5));
    let placed = s.images(0).unwrap();
    assert!(placed.len() == 1 && near(placed[0].bounds, bounds));
    let moved = [[300., 100.], [120., 168.]];
    let index = placed[0].index;
    s.apply(Edit::MoveImage {
        page: 0,
        index,
        bounds: moved,
    })
    .unwrap();
    assert!(near(s.images(0).unwrap()[0].bounds, moved));
    s.apply(Edit::ReplaceImage {
        page: 0,
        index,
        image: picture,
    })
    .unwrap();
    s.apply(Edit::RemoveImage { page: 0, index }).unwrap();
    assert!(s.images(0).unwrap().is_empty());

    let title = run(&s, 0, "御請求書").bounds;
    let mark = Mark::Highlight(vec![title]);
    s.apply(Edit::mark(0, mark, [1., 0.9, 0.], "宛名を確認"))
        .unwrap();
    s.apply(Edit::mark(
        0,
        Mark::Note([500., 800.]),
        [1., 0.8, 0.],
        "メモ",
    ))
    .unwrap();
    let from = [100., 400.];
    let arrow = Mark::Arrow {
        from,
        to: [200., 450.],
    };
    s.apply(Edit::mark(0, arrow, [1., 0., 0.], "")).unwrap();
    let notes = s.notes(0).unwrap();
    let texts: Vec<_> = notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(texts, ["宛名を確認", "メモ", ""]);
    s.apply(Edit::RemoveMark { page: 0, index: 1 }).unwrap();
    assert_eq!(s.notes(0).unwrap().len(), 2);

    // Taking out marked text would take the mark along, so it is refused.
    let edit = Edit::Rewrite {
        page: 0,
        areas: vec![title],
        text: "請求書".into(),
        style: Style::default(),
    };
    assert!(s.apply(edit).unwrap_err().to_string().contains("注釈"));

    let outside = Edit::Draw {
        page: 0,
        shape: Shape::Rect([[500., 100.], [200., 20.]]),
        ink: ink(1.),
    };
    assert!(s.apply(outside).is_err());
}

#[test]
fn pages_and_contents_share_a_history_that_can_be_repeated_from_a_file() {
    let mut s = invoice();
    let start = s.edits().count();
    let edits = [
        Edit::InsertPdf {
            at: 1,
            file: blank().into(),
        },
        Edit::InsertBlank {
            at: 0,
            size: [420., 595.],
        },
        Edit::Rotate {
            page: 1,
            degrees: 90,
        },
        // Coordinates follow the page as shown, here lying on its side.
        Edit::AddText {
            page: 1,
            bounds: [[600., 40.], [200., 20.]],
            text: "回転したページ".into(),
            style: Style::default(),
        },
        Edit::ReplaceAll {
            find: "保守".into(),
            with: "運用".into(),
        },
        Edit::Crop {
            page: 1,
            bounds: [[0., 0.], [842., 400.]],
        },
        Edit::Arrange(vec![1, 1, 0, 2]),
        Edit::HeaderFooter {
            text: "{page} / {pages} ページ".into(),
            footer: true,
            align: Align::Center,
            size: 9.,
            skip_first: true,
        },
        Edit::Seal {
            page: 2,
            center: [300., 300.],
            diameter: 50.,
            name: "山田".into(),
        },
        Edit::mark(3, Mark::Note([100., 700.]), [1., 0.8, 0.], "確認"),
    ];
    for edit in edits.clone() {
        s.apply(edit.clone())
            .unwrap_or_else(|e| panic!("{edit:?}: {e:#}"));
    }
    assert_eq!(
        s.view().sizes(),
        [[842., 400.], [842., 400.], [420., 595.], [595., 842.]]
    );
    let origins: Vec<_> = s.pages().iter().map(|place| place.origin).collect();
    assert_eq!(origins, [Some(0), Some(0), None, None]);
    assert!(text(&s, 0).contains("回転したページ"));
    assert!(!text(&s, 0).contains("ページ\n1 / 4") && text(&s, 3).contains("4 / 4 ページ"));

    let shown = |s: &Session| -> Vec<_> {
        let pages = 0..s.view().sizes().len();
        pages
            .map(|page| s.view().page_image(page).unwrap())
            .collect()
    };
    let end = shown(&s);
    for _ in &edits {
        assert!(s.undo().unwrap());
    }
    assert_eq!(s.edits().count(), start);
    assert_eq!(shown(&s), shown(&invoice()));
    for _ in &edits {
        assert!(s.redo().unwrap());
    }
    assert!(!s.redo().unwrap());
    assert_eq!(shown(&s), end);

    let record = serde_json::to_string(&s.edits().collect::<Vec<_>>()).unwrap();
    let repeated = Session::restore(blank(), serde_json::from_str(&record).unwrap()).unwrap();
    assert_eq!(shown(&repeated), end);
}

#[test]
fn form_fields_are_filled_in_and_fixed() {
    let form = objects_to_pdf(&[
        "<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[4 0 R 5 0 R 6 0 R]/DR<</Font<</Helv 7 0 R>>>>/DA(/Helv 12 Tf 0 g)>>>>",
        "<</Type/Pages/Count 1/Kids[3 0 R]>>",
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Annots[4 0 R 5 0 R 6 0 R]>>",
        "<</Type/Annot/Subtype/Widget/FT/Tx/T(name)/F 4/P 3 0 R/Rect[60 700 260 720]/DA(/Helv 12 Tf 0 g)>>",
        "<</Type/Annot/Subtype/Widget/FT/Btn/T(agree)/F 4/P 3 0 R/Rect[60 660 76 676]/AS/Off/AP<</N<</Yes 8 0 R/Off 9 0 R>>>>>>",
        "<</Type/Annot/Subtype/Widget/FT/Ch/Ff 131072/T(plan)/F 4/P 3 0 R/Rect[60 620 200 640]/Opt[[(a)(Basic)][(b)(Full)]]/DA(/Helv 12 Tf 0 g)>>",
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>",
        "<</Type/XObject/Subtype/Form/BBox[0 0 16 16]/Length 27>>stream\n0 g 5 5 6 6 re f            \nendstream",
        "<</Type/XObject/Subtype/Form/BBox[0 0 16 16]/Length 0>>stream\n\nendstream",
    ]);
    let mut s = Session::open(form).unwrap();
    let names: Vec<_> = s.fields().into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["name", "agree", "plan"]);
    let set = |name: &str, value| Edit::SetField {
        name: name.into(),
        value,
    };
    s.apply(set("name", FieldValue::Text("山田 花子".into())))
        .unwrap();
    s.apply(set("agree", FieldValue::Checked(true))).unwrap();
    s.apply(set("plan", FieldValue::Choice("Full".into())))
        .unwrap();
    let values: Vec<_> = s.fields().into_iter().map(|f| f.value).collect();
    assert_eq!(values, ["山田 花子", "Yes", "Full"]);
    assert_ne!(s.ink(0, [[62., 662.], [12., 12.]]).unwrap(), [1.; 3]);
    assert!(
        s.apply(set("plan", FieldValue::Choice("None".into())))
            .is_err()
    );
    assert!(s.apply(set("name", FieldValue::Checked(true))).is_err());
    s.apply(Edit::FlattenForm).unwrap();
    assert!(s.fields().is_empty());
    assert!(
        text(&s, 0).replace(' ', "").contains("山田花子"),
        "{}",
        text(&s, 0)
    );
}

#[test]
fn added_lines_run_on_below_only_over_blank_paper() {
    let old = [[72., 700.], [200., 12.]];
    let typed = |text: &str| Edit::Rewrite {
        page: 0,
        areas: vec![old],
        text: text.into(),
        style: Style::default(),
    };
    let add = Edit::AddText {
        page: 0,
        bounds: old,
        text: "契約の期間".into(),
        style: Style::default(),
    };
    let mut s = Session::open(blank()).unwrap();
    s.apply(add.clone()).unwrap();
    s.apply(typed("契約の期間\n一年とする\n更新しない"))
        .unwrap();
    assert_eq!(text(&s, 0), "契約の期間\n一年とする\n更新しない");

    let mut s = Session::open(blank()).unwrap();
    s.apply(add).unwrap();
    s.apply(Edit::Draw {
        page: 0,
        shape: Shape::Rect([[70., 670.], [200., 20.]]),
        ink: ink(1.),
    })
    .unwrap();
    let error = s.apply(typed("契約の期間\n一年とする")).unwrap_err();
    assert!(error.to_string().contains("収まりません"), "{error}");
    assert_eq!(text(&s, 0), "契約の期間");
}

#[test]
fn a_line_too_long_for_the_page_goes_on_below() {
    let old = [[72., 700.], [60., 12.]];
    let mut s = Session::open(blank()).unwrap();
    let words = "契約の期間は一年とし、期間の満了までに申し出がないときは、さらに一年間更新する。";
    s.apply(Edit::Rewrite {
        page: 0,
        areas: vec![old],
        text: words.repeat(2),
        style: Style::default(),
    })
    .unwrap();
    let lines = s.view().lines(0).unwrap();
    assert!(lines.len() > 1);
    let width = s.view().sizes()[0][0];
    for line in lines.iter() {
        let [[x, _], [w, _]] = line.bounds;
        assert!(x + w <= width - MARGIN + 1., "{line:?}");
    }
    assert_eq!(text(&s, 0).replace('\n', ""), words.repeat(2));
}

#[test]
fn only_a_font_with_japanese_letters_can_be_supplied() {
    for file in [b"not a font".to_vec(), blank()] {
        assert!(Font::supply(file.into()).is_err());
    }
}

/// A picture of the page with the words a recognizer would read on it: no spaces, and with
/// `misread` in place of what is there.
fn scanned(source: &Session, misread: &[(&str, &str)]) -> Session {
    let picture = source.view().page_image(0).unwrap();
    let mut s = Session::open(blank()).unwrap();
    s.apply(Edit::AddImage {
        page: 0,
        bounds: [[0., 0.], [595., 842.]],
        image: picture.into(),
    })
    .unwrap();
    let mut lines: Vec<Line> = source.view().index().unwrap().lines[0].clone();
    for line in &mut lines {
        line.text.retain(|c| !c.is_whitespace());
        for (there, read) in misread {
            line.text = line.text.replace(there, read);
        }
    }
    s.apply(Edit::TextLayer { page: 0, lines }).unwrap();
    s
}

/// The area of these words on the scan covers them on the original, and little else.
fn assert_on_picture(source: &Session, scan: &Session, words: &str) {
    let place = |s: &Session| {
        let found = s.view().find(words).unwrap();
        assert_eq!(found.len(), 1, "{words}: {}", text(s, 0));
        assert_eq!(found[0].areas.len(), 1, "{words}");
        let [[x, y], [w, h]] = found[0].areas[0];
        if h > w { [y, y + h] } else { [x, x + w] }
    };
    let (there, found) = (place(source), place(scan));
    let bare = (found[0] - there[0]).max(there[1] - found[1]);
    assert!(bare < 3.5, "{words} sticks out by {bare} pt");
    // Half of a space beside the words may be covered with them.
    let beyond = (there[0] - found[0]).max(found[1] - there[1]);
    assert!(beyond < 8., "{words} is covered {beyond} pt too far");
}

/// The lines of a page without their spaces.
fn tight(s: &Session) -> Vec<String> {
    let lines = &s.view().index().unwrap().lines[0];
    let tight = |line: &Line| line.text.split_whitespace().collect();
    lines.iter().map(tight).collect()
}

#[test]
fn recognized_characters_lie_on_their_picture() {
    let mut source = Session::open(blank()).unwrap();
    let lines = [
        "委託料は、月額120,000円（消費税別）とし、翌月末日までに支払う。",
        "契約期間は、2026年4月1日から2027年3月31日までとする。",
        "連絡先　03-0000-0000　sample@example.com",
        "ご請求金額　143,000円　（内消費税　13,000円）",
        "振込先　見本銀行　本店　普通　1111111",
        "管理番号　No.1117-11　令和11年11月11日",
        "氏名　見本　一二三　　様",
        "代表者　見　本　太　郎",
    ];
    for (i, line) in lines.iter().enumerate() {
        let y = 700. - 40. * i as f32;
        add(&mut source, 0, 60., y, 480., line, Align::Left);
    }
    let scan = scanned(&source, &[("03-0000-0000", "03-000-0000")]);
    for words in [
        "120,000円",
        "消費税別",
        "支払う",
        "2026年4月1日",
        "2027年3月31日",
        "143,000円",
        "13,000円",
        "見本銀行",
        "1111111",
        "1117-11",
        "令和11年11月11日",
        "見本一二三",
    ] {
        assert_on_picture(&source, &scan, words);
    }
    // Gaps between the characters must not become spaces: a number or a name with a space in it
    // is detected only in part.
    let lines: Vec<String> = scan.view().index().unwrap().lines[0]
        .iter()
        .map(|line| line.text.clone())
        .collect();
    assert_eq!(
        lines,
        tight(&source)
            .iter()
            .map(|line| line.replace("03-0000-0000", "03-000-0000"))
            .collect::<Vec<_>>()
    );
    // The line with a digit that was not read is covered as a whole.
    let number = scan.view().find("03-000-0000").unwrap()[0].areas[0];
    let real = source.view().find("03-0000-0000").unwrap()[0].areas[0];
    let ends = |[[x, _], [w, _]]: [[f32; 2]; 2]| (x, x + w);
    let ((from, to), (start, end)) = (ends(number), ends(real));
    assert!(from < start + 2. && to > end - 2., "{number:?} {real:?}");
    let first = source.view().find("連絡先").unwrap()[0].areas[0];
    assert!(from < ends(first).0 + 2., "{number:?} {first:?}");
}

#[test]
fn recognized_characters_of_a_column_lie_on_their_picture() {
    let mut source = Session::open(blank()).unwrap();
    let style = Style {
        size: 14.,
        vertical: true,
        ..Style::default()
    };
    source
        .apply(Edit::AddText {
            page: 0,
            bounds: [[300., 200.], [24., 560.]],
            text: "甲は、一切の秘密を、第三者に開示し、又は漏えいしてはならない。".into(),
            style,
        })
        .unwrap();
    let scan = scanned(&source, &[]);
    for words in ["秘密", "第三者", "漏えい"] {
        assert_on_picture(&source, &scan, words);
    }
    // With a character that was not read, the whole column is covered.
    let scan = scanned(&source, &[("一切の", "一の")]);
    let area = |s: &Session, words: &str| s.view().find(words).unwrap()[0].areas[0];
    let ([[_, y], [_, h]], all) = (area(&scan, "秘密"), area(&source, "甲は"));
    assert!(y + h > all[0][1] + all[1][1] - 2. && y < area(&source, "ならない")[0][1] + 2.);
}

#[test]
fn a_line_with_unread_characters_is_covered_whole() {
    let mut source = Session::open(blank()).unwrap();
    for (i, line) in [
        "口座番号　0123456　名義　見本太郎",
        "委託料は、月額120,000円（消費税別）とし、翌月末日までに支払う。",
        "連絡先　03-0000-0000",
    ]
    .iter()
    .enumerate()
    {
        add(
            &mut source,
            0,
            60.,
            700. - 40. * i as f32,
            480.,
            line,
            Align::Left,
        );
    }
    let scan = scanned(&source, &[("123", ""), ("消費税別", "")]);
    let side = |s: &Session, words: &str| {
        let found = s.view().find(words).unwrap();
        assert_eq!(found.len(), 1, "{words}: {}", text(s, 0));
        let [[x, _], [w, _]] = found[0].areas[0];
        [x, x + w]
    };
    for (words, first, last) in [
        ("0456", "口座番号", "見本太郎"),
        ("支払う", "委託料", "支払う"),
    ] {
        let [from, to] = side(&scan, words);
        let (start, end) = (side(&source, first)[0], side(&source, last)[1]);
        assert!(
            from < start + 2. && to > end - 3.5,
            "{words} {from} {to} {start} {end}"
        );
    }
    // With more characters missing, the line falls apart into pieces.
    let torn = scanned(&source, &[("012", "")]);
    for words in ["3456", "口座番号"] {
        let [from, to] = side(&torn, words);
        let (start, end) = (side(&source, "口座番号")[0], side(&source, "見本太郎")[1]);
        assert!(
            from < start + 2. && to > end - 3.5,
            "{words} {from} {to} {start} {end}"
        );
    }
    // A line that was read in full keeps its words apart.
    let [from, _] = side(&scan, "03-0000-0000");
    assert!(from > side(&source, "連絡先")[1]);
    // The suggestions are covered in the same way, and the numbers leave the picture.
    let hits: Vec<Hit> = scan
        .view()
        .find("0456")
        .unwrap()
        .into_iter()
        .map(|found| Hit {
            page: 0,
            text: String::new(),
            bounds: found.areas[0],
        })
        .collect();
    let done = scan.view().redact(&hits).unwrap();
    let saved = Pdf::open(done.bytes).unwrap();
    assert!(!saved.index().unwrap().texts[0].contains("口座番号"));
}
