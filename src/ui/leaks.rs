//! Hidden content that the redaction tab lists above the candidates.
use super::*;
use pdf::{Audit, Finding, Leak};

#[derive(Default)]
pub(crate) enum Leaks {
    #[default]
    Unchecked,
    Checking,
    Checked(Audit),
    Failed(String),
}

/// Covered text is what a person meant to remove, so it comes first and is listed in full up to
/// this many rows. A scan with a text layer has one invisible line for every line it shows.
const COVERED: usize = 50;
const OTHERS: usize = 3;

const KINDS: [(Leak, &str); 5] = [
    (Leak::CoveredText, "覆われた文字"),
    (Leak::InvisibleText, "見えない文字"),
    (Leak::Annotation, "注釈"),
    (Leak::Property, "文書のプロパティ"),
    (Leak::Attachment, "添付ファイル"),
];

impl Folium {
    /// Look for hidden content once per document, without holding up the other controls.
    pub(crate) fn audit(&mut self, cx: &Context<Self>) {
        let Some(book) = &self.book else { return };
        if !matches!(self.leaks, Leaks::Unchecked | Leaks::Failed(_)) {
            return;
        }
        self.leaks = Leaks::Checking;
        let source = book.document().source.clone();
        let input = source.clone();
        let task = cx
            .background_executor()
            .spawn(async move { pdf::audit(&input) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let open = app.book.as_ref().map(|book| &book.document().source);
                if open.is_some_and(|open| Arc::ptr_eq(&source, open)) {
                    app.leaks = match result {
                        Ok(audit) => Leaks::Checked(audit),
                        Err(e) => Leaks::Failed(e.to_string()),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn cover_leaks(&mut self) {
        if let Leaks::Checked(audit) = &self.leaks {
            self.review.select_covered(audit);
        }
    }

    /// Where the page on screen hides something.
    pub(super) fn leak_bounds(&self, page: usize) -> Vec<[[f32; 2]; 2]> {
        let Leaks::Checked(audit) = &self.leaks else {
            return Vec::new();
        };
        let here = audit.findings.iter().filter(|f| f.page == Some(page));
        here.filter(|f| f.kind == Leak::CoveredText)
            .filter_map(|f| f.bounds)
            .collect()
    }

    pub(super) fn leaks_section(&self, cx: &Context<Self>) -> Div {
        let section = div().flex().flex_col().gap_2().pb_5().mb_3();
        let section = section.border_b_1().border_color(rgb(LINE));
        let status = |name, color, label: String| {
            row()
                .child(icon(name).text_color(rgb(color)))
                .child(heading(label).flex_1().min_w_0())
        };
        let audit = match &self.leaks {
            Leaks::Unchecked | Leaks::Checking => {
                return section.child(
                    row()
                        .child(spin())
                        .child(heading("隠れた文字を調べています")),
                );
            }
            Leaks::Failed(reason) => {
                return section
                    .child(status("alert", ALERT, "検査できませんでした".into()))
                    .child(muted(reason.clone()))
                    .child(self.secondary("audit", "もう一度調べる", Action::Audit, true, cx));
            }
            Leaks::Checked(audit) => audit,
        };
        let count = |kind| audit.findings.iter().filter(|f| f.kind == kind).count();
        let covered = count(Leak::CoveredText);
        let mut section = section.child(if covered > 0 {
            status(
                "alert",
                ALERT,
                format!("消えていない文字が {covered} か所あります"),
            )
        } else if audit.findings.is_empty() {
            status("check", GREEN, "隠れた文字は見つかりませんでした".into())
        } else {
            status("alert", MUTED, "見えない情報が残っています".into())
        });
        for (kind, label) in KINDS {
            let limit = if kind == Leak::CoveredText {
                COVERED
            } else {
                OTHERS
            };
            let found = audit.findings.iter().enumerate();
            for (i, finding) in found.filter(|(_, f)| f.kind == kind).take(limit) {
                section = section.child(leak_row(i, label, finding, cx));
            }
            let rest = count(kind).saturating_sub(limit);
            if rest > 0 {
                section = section.child(muted(format!("{label}　ほか {rest} 件")));
            }
        }
        if covered > 0 {
            section = section.child(self.secondary(
                "cover",
                "覆われた文字をすべて選ぶ",
                Action::CoverLeaks,
                !self.review.covers(audit),
                cx,
            ));
        }
        let mut note = String::new();
        let unseen = count(Leak::InvisibleText);
        if audit.findings.len() > covered + unseen {
            note += "注釈の中身、プロパティ、添付ファイルは、墨消しして保存すると除かれます。";
        }
        if unseen > 0 {
            note += "見えない文字は、選ばなければ残ります。「全ページを画像にして保存」ならすべて除かれます。";
        }
        let images = audit.image_only_pages.len();
        if images > 0 {
            note += &format!("画像だけの {images} ページでは、画像の中の文字を調べていません。");
        }
        note += "ファイルに残る以前の版は調べていません。";
        section.child(muted(note))
    }
}

fn leak_row(at: usize, label: &str, finding: &Finding, cx: &Context<Folium>) -> Stateful<Div> {
    let covered = finding.kind == Leak::CoveredText;
    let place = match finding.page {
        Some(page) => format!("{} ページ　{label}", page + 1),
        None => label.to_owned(),
    };
    let row = div()
        .id(("leak", at))
        .p_3()
        .rounded(px(10.))
        .bg(rgb(if covered { ALERT_SOFT } else { SUNKEN }))
        .child(muted(place))
        .child(heading(finding.text.clone()).truncate());
    match finding.page {
        Some(page) => row
            .cursor_pointer()
            .hover(|s| s.bg(rgb(HOVER)))
            .on_click(cx.listener(move |app, _, _, cx| app.act(Action::Turn(page), cx))),
        None => row,
    }
}
