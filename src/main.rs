mod pdf;
use gpui::{prelude::*, *};
use pdf::{Document, Field};
use std::{path::PathBuf, sync::Arc};

#[derive(Default)]
struct Folium {
    doc: Option<Document>,
    page: usize,
    image: Option<Arc<Image>>,
    fields: Option<Vec<Field>>,
    busy: bool,
    notice: String,
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    Save,
    Turn(usize),
    Toggle(usize),
    Extract,
}

impl Folium {
    fn job<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.busy = true;
        self.notice.clear();
        cx.notify();
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                app.notice.clear();
                match result {
                    Ok(value) => done(app, value, cx),
                    Err(e) => app.notice = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.job(
            cx,
            move || Document::open(path),
            |app, doc, cx| {
                *app = Self {
                    doc: Some(doc),
                    ..Default::default()
                };
                app.show(0, cx);
            },
        );
    }
    fn show(&mut self, page: usize, cx: &mut Context<Self>) {
        let doc = self.doc.as_ref().unwrap();
        let source = doc.source.clone();
        let ids = doc.review.export().unwrap_or_default();
        self.image = None;
        self.page = page;
        self.job(
            cx,
            move || pdf::preview(&source, page, &ids),
            |app, png, _| app.image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
        );
    }
    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if matches!(action, Action::Open) {
            let result = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("PDF を開く".into()),
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = result.await
                    && let Some(path) = paths.into_iter().next()
                {
                    let _ = this.update(cx, |app, cx| app.open(path, cx));
                }
            })
            .detach();
            return;
        }
        let Some(doc) = self.doc.as_mut() else { return };
        match action {
            Action::Open => unreachable!(),
            Action::Turn(page) => self.show(page, cx),
            Action::Toggle(i) => {
                doc.review.toggle(i);
                let page = doc.index.hits[i].page;
                self.show(page, cx);
            }
            Action::Extract => {
                let texts = doc.index.texts.clone();
                self.job(
                    cx,
                    move || pdf::extract(&texts),
                    |app, fields, _| app.fields = Some(fields),
                );
            }
            Action::Save => {
                let Some(ids) = doc.review.export() else {
                    return;
                };
                let source = doc.source.clone();
                let result =
                    cx.prompt_for_new_path(doc.path.parent().unwrap(), Some("redacted.pdf"));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = result.await {
                        let _ = this.update(cx, |app, cx| {
                            app.job(
                                cx,
                                move || {
                                    pdf::save(&source, &path, &ids)?;
                                    Ok(path)
                                },
                                |app, path, _| {
                                    app.notice = format!("保存しました　{}", path.display())
                                },
                            )
                        });
                    }
                })
                .detach();
            }
        }
    }
}

const TEAL: u32 = 0x096958;
const INK: u32 = 0x182f35;
const MUTED: u32 = 0x53696d;
fn button(
    id: &'static str,
    label: &'static str,
    action: Action,
    enabled: bool,
    cx: &Context<Folium>,
) -> impl IntoElement {
    div()
        .id(id)
        .px_4()
        .py_2()
        .rounded_md()
        .bg(rgb(if enabled { TEAL } else { 0xcbd5d5 }))
        .text_color(white())
        .child(label)
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(0x084d43)))
                .on_click(cx.listener(move |app, _, _, cx| app.act(action, cx)))
        })
}

impl Render for Folium {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xe7edec))
            .text_sm()
            .text_color(rgb(INK))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .bg(white())
                    .px_6()
                    .py_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEAL))
                            .child("Folium"),
                    )
                    .child(
                        div().flex_1().truncate().child(
                            self.doc
                                .as_ref()
                                .and_then(|d| d.path.file_name())
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        ),
                    )
                    .child(div().text_color(rgb(MUTED)).child(if self.busy {
                        "処理中…"
                    } else {
                        "ローカル処理"
                    }))
                    .child(button("open", "PDF を開く", Action::Open, !self.busy, cx)),
            );
        if !self.notice.is_empty() {
            root = root.child(
                div()
                    .px_6()
                    .py_2()
                    .bg(rgb(0xffedc2))
                    .child(self.notice.clone()),
            )
        }
        let Some(doc) = &self.doc else {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(
                        div()
                            .text_3xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("PDF の記載情報を確認"),
                    )
                    .child("この Mac 上で項目を抽出し、選んだメールアドレスを墨消しできます。")
                    .child(button("start", "PDF を選択", Action::Open, !self.busy, cx))
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child("文字を選択できる PDF   /   50 MiB まで"),
                    ),
            );
        };
        let page = self.page;
        let n = doc.review.export().map_or(0, |v| v.len());
        let mut list = div()
            .id("details")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px_4()
            .child(
                div()
                    .py_3()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("記載情報"),
            )
            .child(button(
                "extract",
                "Ruri で抽出",
                Action::Extract,
                !self.busy,
                cx,
            ));
        if let Some(fields) = &self.fields {
            if fields.is_empty() {
                list = list.child(div().py_3().child("該当する項目はありません"))
            }
            for (i, f) in fields.iter().enumerate() {
                let p = f.page;
                list = list.child(
                    div()
                        .id(("field", i))
                        .mt_2()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0xf0f6f4))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0xe0efeb)))
                        .child(div().text_xs().text_color(rgb(TEAL)).child(format!(
                            "{}　·　p. {}",
                            f.field,
                            p + 1
                        )))
                        .child(
                            div()
                                .py_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(f.value.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(f.evidence.clone()),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| app.act(Action::Turn(p), cx))),
                );
            }
        }
        list = list
            .child(
                div()
                    .mt_5()
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(0xe1e8e7))
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("メールアドレス　{}", doc.index.hits.len())),
            )
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .mb_2()
                    .child("黄色の候補を選ぶと黒く塗りつぶします。画像内の文字は検出できません。"),
            );
        for (i, hit) in doc.index.hits.iter().enumerate() {
            let selected = doc.review.selected(i);
            list = list.child(
                div()
                    .id(("hit", i))
                    .mb_2()
                    .p_3()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(if selected { INK } else { 0xfff4d8 }))
                    .text_color(if selected { white() } else { rgb(INK).into() })
                    .child(format!(
                        "{}　p. {}　{}",
                        if selected { "✓" } else { "□" },
                        hit.page + 1,
                        hit.text
                    ))
                    .on_click(cx.listener(move |app, _, _, cx| app.act(Action::Toggle(i), cx))),
            );
        }
        let preview = div()
            .flex_1()
            .min_h_0()
            .relative()
            .when_some(self.image.clone(), |el, image| {
                el.child(img(image).absolute().inset_0().size_full())
            });
        let controls = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_4()
            .child(button(
                "prev",
                "前へ",
                Action::Turn(page.saturating_sub(1)),
                page > 0 && !self.busy,
                cx,
            ))
            .child(format!("{}   /   {}", page + 1, doc.index.pages))
            .child(button(
                "next",
                "次へ",
                Action::Turn(page + 1),
                page + 1 < doc.index.pages && !self.busy,
                cx,
            ));
        let canvas = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .p_4()
            .gap_3()
            .child(preview)
            .child(controls);
        let warning = "全ページを画像化します。文字の検索・コピーはできなくなります。保存前に黒塗りの範囲を確認してください。";
        let save = div()
            .p_4()
            .border_t_1()
            .border_color(rgb(0xe1e8e7))
            .flex()
            .flex_col()
            .gap_2()
            .child(format!("墨消し対象　{n} 件"))
            .child(div().text_xs().text_color(rgb(MUTED)).child(warning))
            .child(button(
                "save",
                "別名で PDF を保存",
                Action::Save,
                n > 0 && !self.busy && self.image.is_some(),
                cx,
            ));
        let sidebar = div()
            .w(px(350.))
            .bg(white())
            .flex()
            .flex_col()
            .child(list)
            .child(save);
        root.child(div().flex().flex_1().min_h_0().child(canvas).child(sidebar))
    }
}
fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    Application::new().run(move |cx| {
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1100.), px(790.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Folium".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(760.), px(520.))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    let mut app = Folium::default();
                    if let Some(p) = path {
                        app.open(p, cx)
                    }
                    app
                })
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
