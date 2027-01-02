pub(crate) mod edit;
pub(crate) mod leaks;
mod tasks;
mod translation;
use super::*;
use icons::icon;
use std::time::Duration;
use theme::*;

pub(super) const LEVELS: [f32; 5] = [1., 1.25, 1.5, 2., 3.];

fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn muted(label: impl IntoElement) -> Div {
    div().text_color(rgb(MUTED)).text_size(px(12.)).child(label)
}
fn heading(label: impl IntoElement) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(label)
}
fn separator() -> Div {
    div().h(px(16.)).w(px(1.)).bg(rgb(LINE))
}
fn panel() -> Div {
    div().flex().flex_col().gap_4().p_5()
}
/// A control under its name.
fn labeled(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(muted(label))
        .child(control)
}
/// The track that holds `segment` buttons.
fn segments() -> Div {
    row().gap_0().rounded(px(9.)).bg(rgb(SUNKEN)).p(px(3.))
}
fn spin() -> impl IntoElement {
    icon("spinner").with_animation(
        "spin",
        Animation::new(Duration::from_millis(900)).repeat(),
        |svg, t| svg.with_transformation(Transformation::rotate(percentage(t))),
    )
}

impl Folium {
    fn control(
        &self,
        id: &'static str,
        label: &'static str,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.button(id, label, action, enabled, cx)
            .when(enabled && self.busy.is_none(), |el| {
                el.hover(|s| s.bg(rgb(HOVER))).active(|s| s.bg(rgb(LINE)))
            })
    }
    /// An outlined control, for actions beside the main one.
    fn secondary(
        &self,
        id: &'static str,
        label: &'static str,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.control(id, label, action, enabled, cx)
            .h(px(36.))
            .bg(white())
            .border_1()
            .border_color(rgb(LINE))
    }
    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let active = self.busy.is_none() && enabled;
        row()
            .id(id)
            .justify_center()
            .h(px(32.))
            .px_3()
            .rounded(px(8.))
            .flex_none()
            .font_weight(FontWeight::MEDIUM)
            .when(!label.is_empty(), |el| el.child(label))
            .when(!active, |el| el.opacity(0.38))
            .when(active, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| app.act(action, cx)))
            })
    }
    fn primary(
        &self,
        id: &'static str,
        label: &'static str,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.button(id, label, action, enabled, cx)
            .h(px(36.))
            .bg(rgb(INK))
            .text_color(white())
            .when(enabled && self.busy.is_none(), |el| {
                el.hover(|s| s.bg(rgb(INK_HOVER)))
                    .active(|s| s.bg(rgb(INK_HOVER)))
            })
    }
    fn tool(
        &self,
        name: &'static str,
        action: Action,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.control(name, "", action, enabled, cx)
            .w(px(32.))
            .px_0()
            .child(icon(name))
    }
    fn segment(
        &self,
        id: &'static str,
        label: &'static str,
        action: Action,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.button(id, label, action, true, cx)
            .flex_1()
            .px_1()
            .h(px(28.))
            .text_size(px(12.))
            .when(selected, |el| {
                el.bg(white())
                    .text_color(rgb(INK))
                    .shadow_sm()
                    .hover(|s| s.bg(white()))
            })
            .when(!selected, |el| {
                el.text_color(rgb(MUTED)).hover(|s| s.text_color(rgb(INK)))
            })
    }
    fn header(&self, cx: &Context<Self>) -> Div {
        let mut bar = row()
            .h(px(56.))
            .pl(px(if cfg!(target_os = "macos") { 92. } else { 16. }))
            .pr_4()
            .gap_3()
            .flex_none()
            .bg(white())
            .border_b_1()
            .border_color(rgb(LINE));
        if self.view != View::Reader {
            bar = bar
                .child(
                    self.control("back", "", Action::Work(Work::Back), true, cx)
                        .child(icon("prev"))
                        .child("戻る"),
                )
                .child(separator())
                .child(heading(if self.view == View::Edit {
                    "編集"
                } else if self.view == View::Compare {
                    "文書比較"
                } else {
                    "一括処理"
                }));
        } else if let Some(book) = &self.book {
            let doc = book.document();
            bar = bar
                .child(
                    self.tool("sidebar", Action::Sidebar, true, cx)
                        .when(!self.hide_pages, |el| el.bg(rgb(HOVER))),
                )
                .child(separator())
                .child(icon("page").text_color(rgb(MUTED)))
                .child(
                    heading(
                        doc.path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )
                    .truncate(),
                );
        } else {
            bar = bar
                .child(icon("mark").size(px(22.)).text_color(rgb(GREEN)))
                .child(heading("Folium"))
        }
        bar = bar.child(
            div()
                .h_full()
                .flex_1()
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
        );
        if let Some(status) = self.busy {
            bar = bar.child(row().text_color(rgb(GREEN)).child(spin()).child(status));
            if let Some(b) = &self.batch {
                bar = bar.child(muted(format!("{} / {}", b.current, b.total)));
                if b.current < b.total {
                    bar = bar.child(
                        div()
                            .id("stop")
                            .cursor_pointer()
                            .px_2()
                            .child(if b.stop {
                                if self.view == View::Files {
                                    "このファイルで停止"
                                } else {
                                    "このページで停止"
                                }
                            } else {
                                "停止"
                            })
                            .on_click(cx.listener(|app, _, _, cx| app.act(Action::Stop, cx))),
                    );
                }
            }
        } else {
            bar = bar.child(
                row()
                    .gap_1()
                    .child(icon("lock").size(px(14.)).text_color(rgb(MUTED)))
                    .child(muted("この端末の中だけで処理")),
            )
        }
        if self.view != View::Reader {
            return bar;
        }
        if self.busy.is_none() {
            if self.book.is_some() {
                bar = bar.child(self.control("edit", "編集", Action::Edit(Edit::Open), true, cx));
                bar = bar.child(self.control(
                    "compare",
                    "文書比較",
                    Action::Work(Work::Compare),
                    true,
                    cx,
                ));
            }
            bar = bar.child(self.control("files", "一括処理", Action::Work(Work::Files), true, cx));
        }
        if self.book.is_some() {
            bar = bar
                .child(
                    self.secondary("open", "", Action::Open, true, cx)
                        .h(px(32.))
                        .child(icon("folder"))
                        .child("開く"),
                )
                .child(separator())
                .child(
                    self.tool("tools", Action::Tools, true, cx)
                        .when(!self.hide_tools, |el| el.bg(rgb(HOVER))),
                );
        }
        bar
    }
    fn welcome(&self, cx: &Context<Self>) -> Div {
        let mut list = div().flex().flex_col().w(px(400.)).flex_none();
        for (tab, name, title, detail) in [
            (
                Tab::Redact,
                "ink",
                "墨消しする",
                "機密情報を消し、残っていないか検査して保存",
            ),
            (
                Tab::Translation,
                "lang",
                "翻訳する",
                "配置を保ったまま、日本語と英語を相互に翻訳",
            ),
            (
                Tab::Text,
                "scan",
                "文字を読み取る",
                "スキャンを OCR し、検索できるようにする",
            ),
            (
                Tab::Fields,
                "data",
                "記載情報を探す",
                "日付、金額、会社名、氏名を一覧にする",
            ),
        ] {
            list = list.child(
                row()
                    .id(name)
                    .gap_4()
                    .px_4()
                    .py_4()
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SUNKEN)))
                    .active(|s| s.bg(rgb(HOVER)))
                    .child(icon(name).size(px(20.)).text_color(rgb(GREEN)))
                    .child(
                        div()
                            .flex_1()
                            .child(heading(title).text_size(px(14.)))
                            .child(muted(detail).mt_1()),
                    )
                    .child(icon("next").text_color(rgb(MUTED)))
                    .on_click(cx.listener(move |app, _, _, cx| app.act(Action::Begin(tab), cx))),
            );
        }
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(72.))
            .p(px(40.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(320.))
                    .flex_none()
                    .child(
                        heading("PDF を、\n手元で安全に。")
                            .text_size(px(34.))
                            .line_height(px(48.)),
                    )
                    .child(
                        div()
                            .mt_4()
                            .text_color(rgb(MUTED))
                            .line_height(px(23.))
                            .child("読む、直す、訳す、消す。文書を外部に送らず、この端末の中だけで処理します。"),
                    )
                    .child(
                        row().mt_8().child(
                            self.primary("open", "PDF を開く", Action::Begin(Tab::Text), true, cx)
                                .h(px(44.))
                                .px_6()
                                .text_size(px(14.)),
                        ),
                    )
                    .child(muted("ドロップでも開けます。50 MiB まで").mt_3()),
            )
            .child(list)
    }
    fn paper(
        &self,
        doc: &Document,
        page: usize,
        scale: f32,
        small: bool,
        cx: &Context<Self>,
    ) -> Div {
        let [w, h] = doc.index.sizes[page];
        let image = if small {
            self.thumbnails[page].clone()
        } else {
            self.image.clone()
        };
        let mut paper = div()
            .w(px(w * scale))
            .h(px(h * scale))
            .flex_none()
            .relative()
            .bg(white())
            .when(small, |e| e.shadow_sm())
            .when(!small, |e| e.shadow_md());
        let Some(image) = image else {
            return paper
                .flex()
                .items_center()
                .justify_center()
                .when(!small && self.busy.is_none(), |el| {
                    el.child(self.control("retry", "再読み込み", Action::Turn(page), true, cx))
                })
                .when(small, |el| el.child(icon("page").text_color(rgb(LINE))));
        };
        paper = paper.child(img(image).absolute().inset_0().size_full());
        if !small && self.tab == Tab::Text && !self.hide_tools {
            for (i, hit) in self
                .matches
                .hits()
                .iter()
                .enumerate()
                .filter(|(_, hit)| hit.page == page)
            {
                let [[x, y], [width, height]] = hit.bounds;
                paper = paper.child(
                    div()
                        .absolute()
                        .left(px(x * scale))
                        .top(px((h - y - height) * scale))
                        .w(px(width * scale))
                        .h(px(height * scale))
                        .bg(rgba(if Some(i) == self.matches.current() {
                            0xffb02080
                        } else {
                            0xffde5945
                        })),
                );
            }
        }
        let choosing = !small && !self.hide_tools && self.tab == Tab::Redact;
        let place = |[[x, y], [width, height]]: folium::pdf::Bounds| {
            div()
                .absolute()
                .left(px(x * scale))
                .top(px((h - y - height) * scale))
                .w(px(width * scale))
                .h(px(height * scale))
        };
        if choosing {
            for [[x, y], [width, height]] in self.leak_bounds(page) {
                let edge = 3. / scale;
                let around = [
                    [x - edge, y - edge],
                    [width + 2. * edge, height + 2. * edge],
                ];
                let outline = place(around).rounded(px(3.)).border_2();
                paper = paper.child(outline.border_color(rgb(ALERT)));
            }
        }
        for (id, mark) in self.review.marks().iter().enumerate() {
            let checked = self.review.selected(id);
            if mark.page != page || !checked && !choosing {
                continue;
            }
            for (part, &bounds) in mark.areas.iter().enumerate() {
                let mask = place(bounds)
                    .bg(if checked {
                        let [r, g, b] = self.look.fill.rgb();
                        rgb(u32::from_be_bytes([0, r, g, b]))
                    } else {
                        rgba(0xffb02061)
                    })
                    .when(checked && self.look.fill == Fill::White, |el| {
                        el.border_1().border_color(rgb(EDGE))
                    })
                    .when_some(
                        self.look.letters(bounds[1]).filter(|_| checked),
                        |el, (size, column)| {
                            let black = self.look.fill == Fill::Black;
                            let label = el
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(size * scale))
                                .line_height(px(size * scale))
                                .text_color(if black { white() } else { gpui::black() });
                            if column {
                                let letters = self.look.label.chars();
                                let letters = letters.map(|c| div().child(c.to_string()));
                                label.flex_col().children(letters)
                            } else {
                                label.whitespace_nowrap().child(self.look.label.clone())
                            }
                        },
                    );
                paper = paper.child(if choosing {
                    mask.id(ElementId::NamedInteger(
                        format!("mask-{part}").into(),
                        id as u64,
                    ))
                    .cursor_pointer()
                    .hover(|s| s.border_1().border_color(rgb(GREEN)))
                    .on_click(cx.listener(move |app, _, _, cx| app.act(Action::Toggle(id), cx)))
                    .into_any_element()
                } else {
                    mask.into_any_element()
                });
            }
        }
        if choosing {
            let sheet = self.sheet.clone();
            if let Some([from, to]) = self.drawn {
                let area = place(crate::between(from, to));
                paper = paper.child(
                    area.border_1()
                        .border_color(rgb(GREEN))
                        .bg(rgba(0x00000066)),
                );
            }
            paper = paper
                .cursor_crosshair()
                .child(
                    gpui::canvas(move |bounds, _, _| sheet.set(bounds), |_, _, _, _| ())
                        .absolute()
                        .inset_0()
                        .size_full(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, event: &MouseDownEvent, _, cx| {
                        app.draw_area(event.position, false, cx)
                    }),
                )
                .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                    if event.dragging() && app.drawn.is_some() {
                        app.draw_area(event.position, false, cx)
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|app, event: &MouseUpEvent, _, cx| {
                        app.draw_area(event.position, true, cx)
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|app, event: &MouseUpEvent, _, cx| {
                        app.draw_area(event.position, true, cx)
                    }),
                );
        }
        paper
    }
    fn pages(&self, doc: &Document, cx: &Context<Self>) -> Stateful<Div> {
        let mut strip = div()
            .id("pages")
            .w(px(128.))
            .flex_none()
            .bg(rgb(SUNKEN))
            .border_r_1()
            .border_color(rgb(LINE))
            .py_4()
            .overflow_y_scroll()
            .track_scroll(&self.strip);
        for (i, [w, h]) in doc.index.sizes.iter().copied().enumerate() {
            let active = i == self.page;
            let thumb = self.paper(doc, i, (80. / w).min(112. / h), true, cx);
            strip = strip.child(
                div()
                    .id(("page", i))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .items_center()
                    .py_2()
                    .cursor_pointer()
                    .child(
                        div()
                            .p(px(3.))
                            .border_2()
                            .rounded(px(6.))
                            .border_color(if active { rgb(GREEN) } else { rgba(0) })
                            .when(!active, |el| el.hover(|s| s.border_color(rgb(LINE))))
                            .child(thumb),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if active { GREEN } else { MUTED }))
                            .child((i + 1).to_string()),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.act(Action::Turn(i), cx))),
            );
        }
        strip
    }
    fn canvas(&self, doc: &Document, window: &Window, cx: &Context<Self>) -> Div {
        let view = window.viewport_size();
        let width = f32::from(view.width)
            - if self.hide_tools { 0. } else { 352. }
            - if self.hide_pages { 0. } else { 128. };
        let height = f32::from(view.height) - 56. - if self.notice.is_some() { 40. } else { 0. };
        let [w, h] = doc.index.sizes[self.page];
        let scale = ((width - 64.) / w).min((height - 112.) / h) * LEVELS[self.zoom];
        let paper = self.paper(doc, self.page, scale, false, cx);
        let scroll = div()
            .id(("canvas", self.page * LEVELS.len() + self.zoom))
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .child(
                div()
                    .w(px(width.max(w * scale + 64.)))
                    .h(px((height - 60.).max(h * scale + 48.)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(paper),
            );
        let nav = row()
            .gap_1()
            .p_1()
            .rounded(px(11.))
            .bg(white())
            .shadow_md()
            .child(self.tool(
                "prev",
                Action::Turn(self.page.saturating_sub(1)),
                self.page > 0,
                cx,
            ))
            .child(
                div()
                    .px_2()
                    .child(format!("{} / {}", self.page + 1, doc.index.pages)),
            )
            .child(self.tool(
                "next",
                Action::Turn(self.page + 1),
                self.page + 1 < doc.index.pages,
                cx,
            ))
            .child(separator())
            .child(self.tool(
                "minus",
                Action::Zoom(self.zoom.saturating_sub(1)),
                self.zoom > 0,
                cx,
            ))
            .child(
                self.control("fit", "", Action::Zoom(0), true, cx)
                    .px_1()
                    .min_w(px(58.))
                    .child(if self.zoom == 0 {
                        "全体".into()
                    } else {
                        format!("{}%", (LEVELS[self.zoom] * 100.) as usize)
                    }),
            )
            .child(self.tool(
                "plus",
                Action::Zoom(self.zoom + 1),
                self.zoom + 1 < LEVELS.len(),
                cx,
            ));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .child(scroll)
            .child(row().justify_center().pb_4().child(nav))
    }
    fn tabs(&self, window: &mut Window, cx: &Context<Self>) -> Div {
        let mut tabs = row()
            .relative()
            .gap_0()
            .h(px(54.))
            .border_b_1()
            .border_color(rgb(LINE));
        for (tab, name, title) in [
            (Tab::Text, "body", "本文"),
            (Tab::Fields, "data", "記載情報"),
            (Tab::Translation, "lang", "翻訳"),
            (Tab::Redact, "ink", "墨消し"),
        ] {
            let color = if self.tab == tab { GREEN } else { MUTED };
            tabs = tabs.child(
                self.button(name, "", Action::Tab(tab), true, cx)
                    .flex_1()
                    .px_0()
                    .gap_1()
                    .text_size(px(12.))
                    .text_color(rgb(color))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(icon(name).text_color(rgb(color)))
                    .child(title),
            );
        }
        let progress = self
            .tab_changed
            .map_or(1., |t| (t.elapsed().as_secs_f32() / 0.18).min(1.));
        if progress < 1. {
            window.request_animation_frame()
        }
        let x = self.tab as usize as f32;
        let pos = x + (self.previous_tab as usize as f32 - x) * (1. - progress).powi(3);
        let slot = (352. - 1. - 24.) / 4.;
        tabs.child(
            div()
                .absolute()
                .bottom_0()
                .left(px(slot * pos + 6.))
                .h(px(2.))
                .w(px(slot - 12.))
                .bg(rgb(GREEN)),
        )
    }
    fn inspector(&self, doc: &Document, window: &mut Window, cx: &Context<Self>) -> Div {
        let tabs = self.tabs(window, cx);
        let book = self.book.as_ref().unwrap();
        let lang = self.language();
        let page = &book.pages()[self.page];
        let original = &doc.index.texts[self.page];
        let text = book.text(self.page).unwrap();
        let empty = text.trim().is_empty();
        let page_no = format!("{} ページ", self.page + 1);
        let scan = || {
            let (button, color) = if empty {
                (self.primary("scan", "", Action::Ocr, true, cx), white())
            } else {
                (
                    self.secondary("scan", "", Action::Ocr, true, cx),
                    rgb(INK).into(),
                )
            };
            button
                .child(icon("scan").text_color(color))
                .child("このページを OCR")
        };
        let mut content = panel();
        if self.tab != Tab::Redact && self.review.selected_count() > 0 {
            content = content.child(
                div()
                    .text_size(px(12.))
                    .rounded(px(8.))
                    .bg(rgb(CAUTION))
                    .p_3()
                    .child("本文と訳文には、墨消し前の情報が含まれます。"),
            );
        }
        let mut footer = None;
        match self.tab {
            Tab::Text if !self.query.trim().is_empty() => {
                let hits = self.matches.hits();
                let current = self.matches.current();
                let total = hits.len();
                let missing = (0..doc.index.pages)
                    .filter(|&i| {
                        book.text(i).unwrap().trim().is_empty() && !book.pages()[i].has_ocr()
                    })
                    .count();
                content = content.gap_2().child(
                    row()
                        .justify_between()
                        .child(heading(format!(
                            "{} / {total} 行",
                            current.map_or(0, |i| i + 1)
                        )))
                        .child(
                            row()
                                .child(self.control(
                                    "earlier",
                                    "前へ",
                                    Action::Next(false),
                                    total > 0,
                                    cx,
                                ))
                                .child(self.control(
                                    "later",
                                    "次へ",
                                    Action::Next(true),
                                    total > 0,
                                    cx,
                                )),
                        ),
                );
                if missing > 0 {
                    content = content
                        .child(muted(format!(
                            "文字層のない {missing} ページは OCR が必要です。"
                        )))
                        .child(self.secondary(
                            "search-ocr",
                            "全ページを OCR",
                            Action::OcrAll,
                            true,
                            cx,
                        ));
                }
                if total == 0 {
                    content = content.child(muted("一致する行がありません。"));
                }
                const GROUP: usize = 50;
                let start = current.unwrap_or(0) / GROUP * GROUP;
                if total > GROUP {
                    let end = (start + GROUP).min(total);
                    content = content.child(
                        row()
                            .justify_between()
                            .child(self.control(
                                "back-group",
                                "前の一覧",
                                Action::Match(start.saturating_sub(GROUP)),
                                start > 0,
                                cx,
                            ))
                            .child(muted(format!("{}〜{end} 行", start + 1)))
                            .child(self.control(
                                "next-group",
                                "次の一覧",
                                Action::Match(end),
                                end < total,
                                cx,
                            )),
                    );
                }
                for (i, hit) in hits.iter().enumerate().skip(start).take(GROUP) {
                    let active = Some(i) == current;
                    content = content.child(
                        div()
                            .id(("match", i))
                            .p_3()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .bg(rgb(if active { PALE } else { 0xffffff }))
                            .hover(|s| s.bg(rgb(HOVER)))
                            .child(muted(format!("{} ページ", hit.page + 1)))
                            .child(div().truncate().child(hit.text.clone()))
                            .on_click(
                                cx.listener(move |app, _, _, cx| app.act(Action::Match(i), cx)),
                            ),
                    );
                }
                if total > 0 {
                    footer = Some(
                        panel()
                            .gap_2()
                            .child(muted(
                                "一致した語を選択します。OCR したページでは行全体を選択します。",
                            ))
                            .child(self.primary(
                                "add-results",
                                "検索した語を墨消しに追加",
                                Action::AddMatches,
                                true,
                                cx,
                            )),
                    );
                }
            }
            Tab::Text => {
                content = content.child(row().justify_between().child(heading(page_no)).when(
                    !empty,
                    |el| {
                        el.child(
                            self.control("copy", "", Action::Copy, true, cx)
                                .px_2()
                                .text_color(rgb(MUTED))
                                .child(icon("copy"))
                                .child("コピー"),
                        )
                    },
                ));
                if page.has_ocr() && !original.trim().is_empty() {
                    content = content.child(
                        segments()
                            .child(self.segment(
                                "original",
                                "PDF 本文",
                                Action::Source(false),
                                !page.uses_ocr(),
                                cx,
                            ))
                            .child(self.segment(
                                "recognized",
                                "OCR 結果",
                                Action::Source(true),
                                page.uses_ocr(),
                                cx,
                            )),
                    );
                }
                if empty {
                    content = content.child(muted(if page.has_ocr() {
                        "文字を検出できませんでした。"
                    } else {
                        "文字層がありません。画像から読み取れます。"
                    }));
                } else {
                    content = content.child(div().line_height(px(24.)).child(text.to_owned()));
                }
                if !page.has_ocr() {
                    content = content.child(scan());
                }
                let count = book.pages().iter().filter(|p| p.has_ocr()).count();
                footer = Some(
                    panel()
                        .gap_2()
                        .child(muted(format!(
                            "OCR 済み　{count} / {} ページ",
                            doc.index.pages
                        )))
                        .child(self.secondary(
                            "ocr-all",
                            "全ページを OCR",
                            Action::OcrAll,
                            count < doc.index.pages
                                || book.pages().iter().any(|p| {
                                    !p.uses_ocr() && p.ocr_lines().is_some_and(|l| !l.is_empty())
                                }),
                            cx,
                        )),
                );
            }
            Tab::Translation => {
                content = content.child(heading(page_no)).child(labeled(
                    "翻訳先",
                    segments()
                        .child(self.segment(
                            "en",
                            "英語へ",
                            Action::Language(true),
                            self.english,
                            cx,
                        ))
                        .child(self.segment(
                            "ja",
                            "日本語へ",
                            Action::Language(false),
                            !self.english,
                            cx,
                        )),
                ));
                let compact = book.translation_model() == TranslationModel::Compact;
                content = content.child(labeled(
                    "モデル",
                    segments()
                        .child(self.segment(
                            "model-standard",
                            "標準",
                            Action::Model(TranslationModel::Standard),
                            !compact,
                            cx,
                        ))
                        .child(self.segment(
                            "model-compact",
                            "軽量",
                            Action::Model(TranslationModel::Compact),
                            compact,
                            cx,
                        )),
                ));
                if compact {
                    content = content.child(muted("軽量版では用語の訳が変わることがあります。保存前に原文と照合してください。"));
                }
                let done = book.translated_count(lang);
                let mut actions = panel().gap_2().child(muted(format!(
                    "翻訳済み　{done} / {} ページ",
                    doc.index.pages
                )));
                if done == doc.index.pages {
                    let untouched = book
                        .pages()
                        .iter()
                        .filter(|p| p.translation(lang) == Some(""))
                        .count();
                    if untouched > 0 {
                        actions = actions.child(muted(format!(
                            "文字を検出できなかった {untouched} ページは原文のままです。"
                        )));
                    }
                    let safe = self.review.selected_count() == 0;
                    if !safe {
                        actions =
                            actions.child(muted("墨消しした PDF を開き直して翻訳してください。"));
                    }
                    actions = actions.child(self.primary(
                        "save-translation",
                        "翻訳済み PDF を保存",
                        Action::SaveTranslation,
                        safe && untouched < done,
                        cx,
                    ));
                } else {
                    actions = actions
                        .child(muted("文字層がないページは自動で OCR します。"))
                        .child(self.primary(
                            "translate-all",
                            "全ページを翻訳",
                            Action::TranslateAll,
                            true,
                            cx,
                        ))
                        .child(self.control(
                            "retranslate",
                            "前の版の訳を引き継いで翻訳",
                            Action::Retranslate,
                            true,
                            cx,
                        ));
                }
                footer = Some(actions);
                if page.translation(lang) == Some("") {
                    content = content.child(muted("翻訳できる文字がありません。"));
                } else if let Some(result) = page.translation(lang) {
                    content = content
                        .child(self.translation_review(book, cx))
                        .when(self.review_start.is_none(), |el| {
                            el.child(div().line_height(px(24.)).child(result.to_owned()))
                        })
                        .child(
                            self.secondary("copy", "", Action::Copy, true, cx)
                                .child(icon("copy"))
                                .child("訳文をコピー"),
                        );
                } else {
                    content = content
                        .child(self.secondary(
                            "translate",
                            "このページを翻訳",
                            Action::Translate,
                            true,
                            cx,
                        ))
                        .child(muted(if empty {
                            "画像から文字を読み取って翻訳します。"
                        } else if page.uses_ocr() {
                            "OCR 結果を翻訳します。"
                        } else {
                            "原本の本文を翻訳します。"
                        }))
                        .child(
                            div()
                                .text_color(rgb(MUTED))
                                .line_height(px(22.))
                                .child(text.to_owned()),
                        );
                }
            }
            Tab::Fields => {
                content = content.child(
                    row()
                        .justify_between()
                        .child(heading("文書全体"))
                        .child(muted("AI で抽出")),
                );
                let missing = (0..doc.index.pages)
                    .filter(|&i| book.text(i).unwrap().trim().is_empty())
                    .count();
                if missing > 0 {
                    content = content.child(muted(format!(
                        "未読の {missing} ページは対象外です。本文タブで OCR を実行してください。"
                    )));
                }
                if let Some(fields) = &self.fields {
                    if fields.is_empty() {
                        content = content.child(muted("該当する項目がありません。"))
                    }
                    for (i, f) in fields.iter().enumerate() {
                        let p = f.page;
                        content = content.child(
                            div()
                                .id(("field", i))
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(HOVER)))
                                .when(p == self.page, |el| el.bg(rgb(SUNKEN)))
                                .child(
                                    row()
                                        .justify_between()
                                        .child(muted(f.field.clone()))
                                        .child(muted(format!("{} ページ", p + 1))),
                                )
                                .child(heading(f.value.clone()).mt_1())
                                .when(
                                    f.evidence.trim() != format!("{}：{}", f.field, f.value),
                                    |el| el.child(muted(f.evidence.clone()).mt_1()),
                                )
                                .on_click(
                                    cx.listener(move |app, _, _, cx| app.act(Action::Turn(p), cx)),
                                ),
                        );
                    }
                } else {
                    content = content
                        .child(muted("日付、金額、法人名、氏名を本文から探します。"))
                        .child(self.primary(
                            "extract",
                            "記載情報を抽出",
                            Action::Extract,
                            missing < doc.index.pages,
                            cx,
                        ));
                }
            }
            Tab::Redact => {
                /// Rows listed for each group. The rest can be chosen on the page or as a group.
                const ROWS: usize = 100;
                let n = self.review.selected_count();
                content = content
                    .gap_2()
                    .child(self.leaks_section(cx))
                    .child(
                        row().justify_between().child(heading("墨消し候補"))
                            .child(muted(format!("{} 件", self.review.marks().len()))),
                    )
                    .child(muted("紙面をドラッグすると範囲を追加できます。黄色は候補、塗りつぶしは消す場所です。画像のページは先に OCR が必要です。").mb_1());
                if let Some(id) = self.chosen {
                    content = content.child(
                        self.secondary("everywhere", "", Action::Everywhere(id), true, cx)
                            .child(div().truncate().child(format!(
                                "「{}」をすべての場所で選択",
                                self.review.marks()[id].text
                            ))),
                    );
                }
                let check = |on: bool| {
                    div()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(EDGE))
                        .when(on, |el| {
                            el.bg(rgb(GREEN))
                                .border_color(rgb(GREEN))
                                .child(icon("check").size(px(14.)).text_color(white()))
                        })
                };
                for (at, (group, ids)) in self.review.groups().into_iter().enumerate() {
                    let folded = self.folded.contains(&group);
                    let chosen = ids.iter().filter(|&&id| self.review.selected(id)).count();
                    content = content.child(
                        row()
                            .mt_2()
                            .justify_between()
                            .child(
                                row()
                                    .id(("group", at))
                                    .flex_1()
                                    .cursor_pointer()
                                    .child(check(chosen == ids.len()))
                                    .child(heading(group.label()))
                                    .child(muted(format!("{chosen} / {}", ids.len())))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.act(Action::ToggleGroup(group), cx)
                                    })),
                            )
                            .child(
                                div()
                                    .id(("fold", at))
                                    .p_1()
                                    .cursor_pointer()
                                    .child(icon(if folded { "plus" } else { "minus" }))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.act(Action::Fold(group), cx)
                                    })),
                            ),
                    );
                    if folded {
                        continue;
                    }
                    for &i in ids.iter().take(ROWS) {
                        let mark = &self.review.marks()[i];
                        let checked = self.review.selected(i);
                        content = content.child(
                            row()
                                .id(("hit", i))
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .gap_3()
                                .cursor_pointer()
                                .when(checked, |el| el.bg(rgb(PALE)))
                                .hover(|s| s.bg(rgb(HOVER)))
                                .child(check(checked))
                                .child(div().flex_1().min_w_0().truncate().child(mark.text.clone()))
                                .child(muted(format!("{} ページ", mark.page + 1)))
                                .on_click(
                                    cx.listener(move |app, _, _, cx| {
                                        app.act(Action::Toggle(i), cx)
                                    }),
                                ),
                        );
                    }
                    if ids.len() > ROWS {
                        content = content.child(muted(format!("ほか {} 件", ids.len() - ROWS)));
                    }
                }
                content = content.child(
                    self.secondary(
                        "suggest",
                        "AI で候補をさらに探す",
                        Action::Suggest,
                        true,
                        cx,
                    )
                    .mt_3(),
                );
                let fills = [("黒", Fill::Black), ("灰", Fill::Gray), ("白", Fill::White)];
                let fills = labeled(
                    "塗りの色",
                    fills.into_iter().fold(segments(), |el, (name, fill)| {
                        el.child(self.segment(
                            name,
                            name,
                            Action::Fill(fill),
                            self.look.fill == fill,
                            cx,
                        ))
                    }),
                );
                let labels = [("なし", ""), ("非開示", "非開示"), ("個人情報", "個人情報")];
                let labels = labeled(
                    "範囲に入れる文字",
                    labels.into_iter().fold(segments(), |el, (name, label)| {
                        el.child(self.segment(
                            name,
                            name,
                            Action::Label(label),
                            self.look.label == label,
                            cx,
                        ))
                    }),
                );
                let save = self
                    .primary("save", "", Action::Save, n > 0 && self.image.is_some(), cx)
                    .child(icon("save").text_color(white()))
                    .child("墨消しして保存");
                let warning = "選んだ部分の文字と画像を PDF から取り除きます。残りの文字は検索できます。選び忘れは検査できないため、目視でも確認してください。";
                footer = Some(
                    panel()
                        .gap_3()
                        .child(heading(if n == 0 {
                            "まだ選んでいません".into()
                        } else {
                            format!("{n} か所を選択中")
                        }))
                        .child(muted(warning))
                        .when(n > 0, |el| el.child(fills).child(labels))
                        .child(save)
                        .child(self.control(
                            "save-images",
                            "全ページを画像にして保存",
                            Action::SaveImages,
                            n > 0 && self.image.is_some(),
                            cx,
                        ))
                        .when(self.receipt.is_some(), |el| {
                            el.child(self.control(
                                "receipt",
                                "前回の検査レポートを保存",
                                Action::Work(Work::Receipt),
                                true,
                                cx,
                            ))
                        }),
                );
            }
        }
        div()
            .w(px(352.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(white())
            .border_l_1()
            .border_color(rgb(LINE))
            .child(div().px_3().child(tabs))
            .when(self.tab == Tab::Text, |el| {
                el.child(
                    row()
                        .mx_5()
                        .mt_4()
                        .child(div().flex_1().min_w_0().child(self.input.clone().unwrap()))
                        .when(!self.query.is_empty(), |el| {
                            el.child(self.tool("close", Action::ClearSearch, true, cx))
                        }),
                )
            })
            .child(
                div()
                    .id((
                        "inspector",
                        self.tab as usize
                            + if matches!(self.tab, Tab::Text | Tab::Translation) {
                                4 * self.page
                            } else {
                                0
                            },
                    ))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .when_some(footer, |el, f| {
                el.child(f.border_t_1().border_color(rgb(LINE)))
            })
    }
}

impl Render for Folium {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(white())
            .text_color(rgb(INK))
            .text_size(px(13.))
            .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                if app.busy.is_some() || app.correction.is_some() {
                    return;
                }
                match paths.paths() {
                    [] => (),
                    _ if app.view == View::Edit => (),
                    [path] if app.view == View::Compare => app.compare(path.clone(), cx),
                    [path] if app.view == View::Reader => app.open(path.clone(), cx),
                    files => app.choose_files(files.to_vec(), cx),
                }
            }))
            .child(self.header(cx));
        if let Some(message) = &self.notice
            && self.correction.is_none()
        {
            let (color, soft, name, label) = match message {
                Ok(s) => (GREEN, PALE, "check", s),
                Err(s) => (ALERT, ALERT_SOFT, "alert", s),
            };
            root = root.child(
                row()
                    .min_h(px(40.))
                    .px_5()
                    .justify_between()
                    .bg(rgb(soft))
                    .text_color(rgb(color))
                    .child(icon(name).text_color(rgb(color)))
                    .child(div().flex_1().child(label.clone()))
                    .child(self.tool("close", Action::Dismiss, true, cx)),
            );
        }
        if self.view == View::Edit {
            return root.child(self.edit_view(window, cx));
        }
        if self.view == View::Files {
            return root.child(self.files_view(cx));
        }
        if self.view == View::Compare {
            return root.child(self.compare_view(cx));
        }
        if let Some(book) = &self.book {
            let doc = book.document();
            root.child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(!self.hide_pages, |el| el.child(self.pages(doc, cx)))
                    .child(self.canvas(doc, window, cx))
                    .when(!self.hide_tools, |el| {
                        el.child(self.inspector(doc, window, cx))
                    }),
            )
            .when_some(self.correction.clone(), |el, (line, input)| {
                el.child(self.correction_dialog(book, line, input, cx))
            })
        } else {
            root.child(self.welcome(cx))
        }
    }
}
