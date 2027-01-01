use folium_check::{Kind, amounts, kanji_amount, misreadings, parse_amount};
use folium_layout::Line;

fn page(rows: &[&[(f32, &str)]]) -> Vec<Vec<Line>> {
    let mut lines = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (x, text) in *row {
            let width = text.chars().count() as f32 * 6.;
            lines.push(Line {
                text: text.to_string(),
                bounds: [[*x, 700. - 20. * r as f32], [width, 12.]],
            });
        }
    }
    vec![lines]
}

fn invoice(amount: &str, subtotal: &str, tax: &str, total: &str, kanji: &str) -> Vec<Vec<Line>> {
    page(&[
        &[(50., "御請求書")],
        &[(50., "ご請求金額"), (150., total)],
        &[(50., kanji)],
        &[
            (50., "品目"),
            (200., "数量"),
            (300., "単価"),
            (400., "金額"),
        ],
        &[
            (50., "設計"),
            (205., "２"),
            (292., "50,000"),
            (390., amount),
        ],
        &[
            (50., "保守"),
            (205., "1"),
            (292., "20,000"),
            (392., "20,000"),
        ],
        &[(50., "小計"), (390., subtotal)],
        &[(50., "消費税（10%）"), (390., tax)],
        &[(50., "合計"), (390., total)],
    ])
}

#[test]
fn a_consistent_invoice_has_no_findings() {
    let good = invoice(
        "100,000",
        "120,000",
        "12,000",
        "¥132,000",
        "金壱拾参万弐千円也",
    );
    assert_eq!(amounts(&good), []);
}

#[test]
fn each_wrong_amount_is_reported_with_the_value_the_rest_implies() {
    let kinds = |pages: Vec<Vec<Line>>| {
        let found = amounts(&pages).into_iter();
        found
            .map(|f| (f.kind, f.found, f.expected))
            .collect::<Vec<_>>()
    };
    let s = |v: &str| v.to_string();
    // The row disagrees with its own quantity, and so does the subtotal with the rows.
    assert_eq!(
        kinds(invoice("110,000", "120,000", "12,000", "132,000", "")),
        [
            (Kind::Row, s("110,000"), s("100,000")),
            (Kind::Sum, s("120,000"), s("130,000"))
        ]
    );
    assert_eq!(
        kinds(invoice("100,000", "120,000", "18,000", "138,000", "")),
        [(Kind::Tax, s("18,000"), s("12,000"))]
    );
    // The total appears twice on the page.
    assert_eq!(
        kinds(invoice("100,000", "120,000", "12,000", "123,000", "")),
        [
            (Kind::Total, s("123,000"), s("132,000")),
            (Kind::Total, s("123,000"), s("132,000"))
        ]
    );
    assert_eq!(
        kinds(invoice(
            "100,000",
            "120,000",
            "12,000",
            "132,000",
            "金壱拾弐万円"
        )),
        [(Kind::Kanji, s("金壱拾弐万円"), s("132,000"))]
    );
}

#[test]
fn amounts_in_digits_and_kanji() {
    for (text, value) in [
        ("￥１，２３４", Some(1234)),
        ("金1,200,000円也", Some(1_200_000)),
        ("▲500", Some(-500)),
        ("12,00", None),
        ("2026年", None),
        ("03-1234", None),
    ] {
        assert_eq!(parse_amount(text), value, "{text}");
    }
    for (text, value) in [
        ("金壱百弐拾万円也", Some(1_200_000)),
        ("一億二千三百万円", Some(123_000_000)),
        ("千五百円", Some(1500)),
        ("三円", Some(3)),
        ("金額円", None),
    ] {
        assert_eq!(kanji_amount(text), value, "{text}");
    }
}

#[test]
fn look_alikes_are_corrected_only_where_their_neighbors_decide() {
    for (text, corrected) in [
        ("サ一バ一　利用料", "サーバー　利用料"),
        ("ソフトウ工ア", "ソフトウエア"),
        ("12O,OOO円", "120,000円"),
        ("¥l2,500", "¥12,500"),
        ("120.000円", "120,000円"),
        ("第一条　東口より入口へ", "第一条　東口より入口へ"),
        ("型番 A10B2 / SO-01", "型番 A10B2 / SO-01"),
        ("一般社団法人", "一般社団法人"),
        ("カード一枚", "カード一枚"),
    ] {
        let found = misreadings(&page(&[&[(50., text)]]));
        let result = found.first().map_or(text, |f| f.expected.as_str());
        assert_eq!(result, corrected);
    }
}

fn kinds(rows: &[&[(f32, &str)]]) -> Vec<Kind> {
    amounts(&page(rows)).into_iter().map(|f| f.kind).collect()
}

const HEAD: &[(f32, &str)] = &[
    (50., "品名"),
    (200., "数量"),
    (300., "単価（税抜）"),
    (400., "金額（税抜）"),
];

#[test]
fn quantities_may_have_units_and_fractions() {
    let row = |amount: &'static str| {
        let item = [
            (50., "作業"),
            (200., "1.5人日"),
            (300., "8,000"),
            (400., amount),
        ];
        kinds(&[HEAD, &item])
    };
    assert_eq!(row("12,000"), []);
    assert_eq!(row("12,500"), [Kind::Row]);
}

#[test]
fn rows_between_the_subtotal_and_the_total_are_counted() {
    let bill = |total: &'static str| {
        kinds(&[
            HEAD,
            &[
                (50., "設計"),
                (200., "1"),
                (300., "100,000"),
                (400., "100,000"),
            ],
            &[(200., "小"), (240., "計"), (400., "100,000")],
            &[(200., "消費税（10%）"), (400., "10,000")],
            &[(200., "源泉徴収税額"), (400., "▲10,210")],
            &[(200., "今回ご請求額"), (400., total)],
        ])
    };
    assert_eq!(bill("99,790"), []);
    assert_eq!(bill("99,970"), [Kind::Total]);
}

#[test]
fn items_named_like_a_total_are_items() {
    let items = [
        HEAD,
        &[
            (50., "合計器"),
            (200., "2"),
            (300., "5,000"),
            (400., "10,000"),
        ],
        &[(50., "合計"), (400., "10,000")],
    ];
    assert_eq!(kinds(&items), []);
}

#[test]
fn a_table_may_continue_on_the_next_page() {
    let mut pages = page(&[
        HEAD,
        &[
            (50., "鋼板"),
            (200., "10"),
            (300., "3,000"),
            (400., "30,000"),
        ],
        &[(50., "次頁へ繰越"), (400., "30,000")],
    ]);
    pages.extend(page(&[
        HEAD,
        &[(50., "前頁より繰越"), (400., "30,000")],
        &[
            (50., "鋼管"),
            (200., "5"),
            (300., "2,000"),
            (400., "10,000"),
        ],
        &[(50., "合計"), (400., "40,000")],
    ]));
    assert_eq!(amounts(&pages), []);
}
