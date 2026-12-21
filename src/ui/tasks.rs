use super::*;
use folium::batch::{Outcome, Task as FileTask};

impl Folium {
    pub(super) fn compare_view(&self, cx: &Context<Self>) -> Div {
        let pair = self.comparison.as_ref().unwrap();
        let before = self.book.as_ref().unwrap().document();
        let total = pair.changes.len();
        let mut root = panel()
            .flex_1()
            .min_h_0()
            .when_some(pair.ocr_note.clone(), |el, note| el.child(muted(note)))
            .when(self.review.selected_count() > 0, |el| {
                el.child(muted(
                    "墨消しの選択は反映されません。両方の PDF の原文を表示しています。",
                ))
            });
        let mut bar = row()
            .justify_between()
            .child(heading(format!("差分　{total} 件")))
            .child(
                self.control(
                    "replace",
                    "別の PDF と比較",
                    Action::Work(Work::Compare),
                    true,
                    cx,
                )
                .bg(white())
                .border_1()
                .border_color(rgb(LINE)),
            );
        let Some(change) = pair.changes.get(pair.index) else {
            return root.child(bar).child(
                panel()
                    .bg(white())
                    .rounded_lg()
                    .child(heading("ページの表示と本文に差分はありません。"))
                    .child(muted(pair.other.path.display().to_string())),
            );
        };
        let i = pair.index;
        let kind = if change.before.is_none() {
            "ページ追加"
        } else if change.after.is_none() {
            "ページ削除"
        } else if change.removed.is_empty() && change.added.is_empty() {
            "表示の変更"
        } else {
            "本文の変更"
        };
        bar = bar.child(
            row()
                .child(self.tool(
                    "prev",
                    Action::Work(Work::Change(i.saturating_sub(1))),
                    i > 0,
                    cx,
                ))
                .child(heading(format!("{} / {total}　{kind}", i + 1)))
                .child(self.tool("next", Action::Work(Work::Change(i + 1)), i + 1 < total, cx)),
        );
        root = root.child(bar);
        let mut columns = div().flex().flex_1().min_h_0().gap_4();
        for (slot, (doc, page, lines, label, color, bg)) in [
            (
                before,
                change.before,
                &change.removed,
                "変更前",
                0x963725,
                0xffeeea,
            ),
            (
                &pair.other,
                change.after,
                &change.added,
                "変更後",
                GREEN,
                PALE,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let name = doc.path.file_name().unwrap_or_default().to_string_lossy();
            let column = panel()
                .flex_1()
                .min_w_0()
                .bg(white())
                .rounded_lg()
                .border_1()
                .border_color(rgb(LINE))
                .child(
                    row()
                        .child(heading(label).text_color(rgb(color)))
                        .child(muted(name.into_owned()).truncate())
                        .when_some(page, |el, p| {
                            el.child(muted(format!("{} ページ", p + 1)).flex_none())
                        }),
                );
            let mut canvas = div()
                .flex()
                .flex_1()
                .min_h_0()
                .p_3()
                .bg(rgb(0xeff0f2))
                .justify_center()
                .items_center();
            if let Some(image) = &pair.previews[slot] {
                canvas = canvas.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
            } else if page.is_none() {
                canvas = canvas.child(muted("該当ページなし"));
            }
            let mut diff = div()
                .id(("lines", 2 * i + slot))
                .h(px(108.))
                .overflow_y_scroll();
            for text in lines {
                diff = diff.child(
                    div()
                        .mb_1()
                        .p_2()
                        .bg(rgb(bg))
                        .text_color(rgb(color))
                        .child(text.clone()),
                );
            }
            if lines.is_empty() {
                diff = diff.child(muted(if slot == 0 {
                    "削除された行なし"
                } else {
                    "追加された行なし"
                }));
            }
            columns = columns.child(column.child(canvas).child(diff));
        }
        root.child(columns)
    }

    fn file_row(&self, i: usize) -> Div {
        let queue = &self.jobs.queue;
        let path = &queue.files()[i];
        let (status, color) = match queue.results().get(i) {
            Some(Outcome::Inspected {
                pages,
                emails,
                empty_pages,
            }) => (
                format!("{pages} ページ　文字層なし {empty_pages}　メール {emails} 件"),
                GREEN,
            ),
            Some(Outcome::Recognized { pages, lines }) => {
                (format!("{pages} ページ　{lines} 行"), GREEN)
            }
            Some(Outcome::Translated { pages }) => (format!("{pages} ページを翻訳済み"), GREEN),
            Some(Outcome::Failed) => (format!("失敗　{}", self.jobs.failures[&i]), 0xa63d1a),
            None if self.batch.is_some() && i == queue.results().len() => ("処理中".into(), GREEN),
            _ => ("未処理".into(), MUTED),
        };
        row()
            .w_full()
            .h(px(46.))
            .border_b_1()
            .border_color(rgb(LINE))
            .gap_3()
            .child(muted(format!("{:03}", i + 1)))
            .child(icon("page").text_color(rgb(MUTED)))
            .child(
                div().flex_1().min_w_0().truncate().child(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
            )
            .child(
                div()
                    .max_w(relative(0.6))
                    .text_color(rgb(color))
                    .truncate()
                    .child(status),
            )
    }

    pub(super) fn files_view(&self, cx: &Context<Self>) -> Div {
        let queue = &self.jobs.queue;
        let total = queue.files().len();
        let done = queue.results().len();
        let task = queue.task();
        let saved = self.jobs.checkpoint.is_some();
        let mut tasks = row().gap_1().rounded_lg().bg(rgb(HOVER)).p_1();
        for (id, title, choice) in [
            ("inspect", "PDF 検査", FileTask::Inspect),
            ("ocr", "OCR", FileTask::Ocr),
            ("en", "英訳", FileTask::English),
            ("ja", "和訳", FileTask::Japanese),
        ] {
            let choice = choice.with_compact(task.is_compact());
            tasks = tasks.child(
                self.button(
                    id,
                    title,
                    Action::Work(Work::Task(choice)),
                    (!saved && done == 0) || task == choice,
                    cx,
                )
                .when(task == choice, |el| {
                    el.bg(white()).text_color(rgb(GREEN)).shadow_sm()
                })
                .when(task != choice && !saved && done == 0, |el| {
                    el.hover(|s| s.bg(rgb(LINE)))
                }),
            );
        }
        let choose = if saved {
            self.control(
                "discard",
                "再開データを破棄",
                Action::Work(Work::Discard),
                true,
                cx,
            )
        } else {
            self.control(
                "choose",
                if done > 0 {
                    "新しい一括処理"
                } else {
                    "PDF を選択"
                },
                Action::Work(Work::Choose),
                true,
                cx,
            )
            .child(icon("folder"))
            .border_1()
            .border_color(rgb(LINE))
        };
        let detail = match task {
            FileTask::Inspect => {
                "ページ数、文字層のないページ数、本文のメールアドレス候補数を調べます。墨消しの検証は含みません。"
            }
            FileTask::Ocr => {
                "全ページの認識結果をファイルごとにテキストで保存します。原文が含まれます。"
            }
            _ => {
                "翻訳した PDF を指定フォルダに保存します。文字層のないページは OCR します。墨消しは適用しません。"
            }
        };
        let mut rows = div().flex_1().min_h_0();
        if total == 0 {
            rows = rows.child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .items_center()
                    .justify_center()
                    .child(icon("folder").size(px(30.)).text_color(rgb(GREEN)))
                    .child(heading("PDF をここにドロップ"))
                    .child(muted("複数ファイルをまとめて選択できます。")),
            );
        } else {
            rows = rows.child(
                uniform_list(
                    "files-list",
                    total,
                    cx.processor(|app, range: std::ops::Range<usize>, _, _| {
                        range.map(|i| app.file_row(i)).collect::<Vec<_>>()
                    }),
                )
                .size_full(),
            );
        }
        let run = if saved || done > 0 {
            "続きから再開"
        } else if task == FileTask::Inspect {
            "検査を開始"
        } else {
            "出力先を選んで開始"
        };
        let bottom = row()
            .child(heading(format!("処理済み　{done} / {total} 件")))
            .child(muted(format!("失敗　{} 件", self.jobs.failures.len())))
            .child(div().flex_1())
            .when(done > 0, |el| {
                el.child(self.control(
                    "report",
                    "レポートを保存",
                    Action::Work(Work::Report),
                    true,
                    cx,
                ))
            })
            .when(done < total || total == 0, |el| {
                el.child(self.primary("run", run, Action::Work(Work::Run), total > 0, cx))
            });
        panel().flex_1().min_h_0().child(
            panel()
                .bg(white())
                .rounded_lg()
                .border_1()
                .border_color(rgb(LINE))
                .flex_1()
                .min_h_0()
                .child(row().justify_between().child(tasks).child(choose))
                .when(
                    matches!(
                        task.with_compact(false),
                        FileTask::English | FileTask::Japanese
                    ),
                    |el| {
                        let compact = task.is_compact();
                        el.child(
                            row()
                                .child(muted(if compact {
                                    "Hy-MT3 軽量  IQ3"
                                } else {
                                    "Hy-MT3 標準  Q4"
                                }))
                                .when(!saved && done == 0, |el| {
                                    el.child(self.control(
                                        "switch-model",
                                        if compact {
                                            "標準版に変更"
                                        } else {
                                            "軽量版に変更"
                                        },
                                        Action::Work(Work::Task(task.with_compact(!compact))),
                                        true,
                                        cx,
                                    ))
                                }),
                        )
                    },
                )
                .child(muted(detail))
                .child(muted(
                    "再開用にファイルのパスと進捗をこの Mac に保存し、完了時に削除します。",
                ))
                .child(rows)
                .when_some(self.jobs.directory.as_ref(), |el, dir| {
                    el.child(muted(format!("出力先　{}", dir.display())).truncate())
                })
                .child(bottom),
        )
    }
}
