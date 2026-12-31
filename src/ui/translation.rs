use super::*;
use folium::Known;

impl Folium {
    /// Ask for the earlier original and its translated copy, then translate only what changed.
    pub(crate) fn retranslate(&mut self, cx: &mut Context<Self>) {
        let ask = |prompt: &'static str| PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        };
        let original = cx.prompt_for_paths(ask("前の版の原本を選択"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(original))) = original.await else {
                return;
            };
            let Ok(translated) =
                cx.update(|cx| cx.prompt_for_paths(ask("前の版の翻訳済み PDF を選択")))
            else {
                return;
            };
            let Ok(Ok(Some(translated))) = translated.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                let Some(mut book) = app.book.clone().filter(|_| app.busy.is_none()) else {
                    return;
                };
                let lang = app.language();
                app.job(
                    "変わった行を翻訳中",
                    cx,
                    move || {
                        let [original, translated] =
                            [original, translated].map(|paths| Document::open(&paths[0]));
                        let known = Known::from_files(&original?, &translated?)?;
                        let count = book.translate_changes(&known, lang, |_| true)?;
                        Ok((book, count))
                    },
                    |app, (book, count), _| {
                        app.book = Some(book);
                        app.notice = Some(Ok(format!(
                            "{count} 行を新しく翻訳し、ほかの行は前の版の訳を使いました。"
                        )));
                    },
                );
            });
        })
        .detach();
    }

    pub(super) fn translation_review(&self, book: &Book, cx: &Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_3();
        let Some(start) = self.review_start else {
            return list.child(self.secondary(
                "review-lines",
                "原文と照合・修正",
                Action::ReviewLines(Some(0)),
                true,
                cx,
            ));
        };
        let source = book.source_lines(self.page).unwrap();
        let lines = book.pages()[self.page]
            .translated_lines(self.language())
            .unwrap();
        const GROUP: usize = 30;
        let start = if start < lines.len() { start } else { 0 };
        let end = (start + GROUP).min(lines.len());
        list = list
            .child(row().justify_between()
                .child(heading("原文と訳文"))
                .child(self.control("review-close", "訳文だけ表示", Action::ReviewLines(None), true, cx)))
            .child(muted("修正はこの文書を開いている間だけ保持します。翻訳済み PDF を保存すると修正が反映されます。"));
        if lines.len() > GROUP {
            list = list.child(
                row()
                    .justify_between()
                    .child(self.control(
                        "review-prev",
                        "前へ",
                        Action::ReviewLines(Some(start.saturating_sub(GROUP))),
                        start > 0,
                        cx,
                    ))
                    .child(muted(format!("{}〜{end} / {} 行", start + 1, lines.len())))
                    .child(self.control(
                        "review-next",
                        "次へ",
                        Action::ReviewLines(Some(end)),
                        end < lines.len(),
                        cx,
                    )),
            );
        }
        for i in start..end {
            let text = lines[i].text.clone();
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt_2()
                    .child(
                        row()
                            .justify_between()
                            .child(muted(format!("{} 行目", i + 1)))
                            .child(
                                div()
                                    .id(("correct", i))
                                    .text_color(rgb(GREEN))
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(PALE)))
                                    .child("修正")
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        if app.busy.is_some() || app.correction.is_some() {
                                            return;
                                        }
                                        app.notice = None;
                                        let input =
                                            cx.new(|cx| SearchInput::translation(text.clone(), cx));
                                        window.focus(&input.focus_handle(cx));
                                        app.correction = Some((i, input));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(muted(source[i].text.clone()))
                    .child(div().line_height(px(21.)).child(lines[i].text.clone())),
            );
        }
        list
    }

    pub(super) fn correction_dialog(
        &self,
        book: &Book,
        line: usize,
        input: Entity<SearchInput>,
        cx: &Context<Self>,
    ) -> Div {
        let source = &book.source_lines(self.page).unwrap()[line].text;
        let mut panel = panel()
            .w(px(520.))
            .bg(white())
            .rounded_xl()
            .shadow_lg()
            .child(heading(format!(
                "訳文を修正　{} ページ・{} 行目",
                self.page + 1,
                line + 1
            )))
            .child(
                div()
                    .id("correction-original")
                    .max_h(px(110.))
                    .overflow_y_scroll()
                    .child(muted(source.clone())),
            )
            .child(input);
        if let Some(Err(err)) = &self.notice {
            panel = panel.child(muted(err.clone()).text_color(rgb(ALERT)));
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x171a1959))
            .flex()
            .justify_center()
            .items_center()
            .child(
                panel.child(
                    row()
                        .justify_end()
                        .child(self.control(
                            "correct-cancel",
                            "キャンセル",
                            Action::CancelCorrection,
                            true,
                            cx,
                        ))
                        .child(self.primary(
                            "correct-apply",
                            "修正を反映",
                            Action::ApplyCorrection,
                            true,
                            cx,
                        )),
                ),
            )
    }
}
