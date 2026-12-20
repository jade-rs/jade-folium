mod icons;
mod ocr;
mod pdf;
mod translate;
mod ui;
use gpui::{prelude::*, *};
use pdf::{Document, Field};
use std::{path::PathBuf, sync::Arc};

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    Text,
    Fields,
    Translation,
    Redact,
}

#[derive(Default)]
struct Page {
    thumbnail: Option<Arc<Image>>,
    recognized: Option<String>,
    use_ocr: bool,
    translations: [Option<String>; 2],
}

impl Page {
    fn text<'a>(&'a self, original: &'a str) -> &'a str {
        if self.use_ocr {
            self.recognized.as_deref().unwrap_or(original)
        } else {
            original
        }
    }
    fn switch(&mut self, use_ocr: bool) {
        self.use_ocr = use_ocr;
        self.translations = Default::default();
    }
}

#[derive(Default)]
struct Folium {
    doc: Option<Document>,
    pages: Vec<Page>,
    page: usize,
    zoom: usize,
    tab: Tab,
    previous_tab: Tab,
    tab_changed: Option<std::time::Instant>,
    hide_pages: bool,
    hide_tools: bool,
    strip: ScrollHandle,
    english: bool,
    image: Option<Arc<Image>>,
    fields: Option<Vec<Field>>,
    busy: Option<&'static str>,
    notice: Option<Result<String, String>>,
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    Save,
    Turn(usize),
    Toggle(usize),
    Extract,
    Ocr,
    Translate,
    Copy,
    Source(bool),
    Language(bool),
    Zoom(usize),
    Tab(Tab),
    Sidebar,
    Tools,
    Dismiss,
}

impl Folium {
    fn job<T: Send + 'static>(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.busy = Some(label);
        self.notice = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.busy = None;
                match result {
                    Ok(value) => done(app, value, cx),
                    Err(e) => app.notice = Some(Err(e.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.job(
            "PDF を開いています",
            cx,
            move || Document::open(path),
            |app, doc, cx| {
                *app = Self {
                    pages: (0..doc.index.pages).map(|_| Page::default()).collect(),
                    doc: Some(doc),
                    english: true,
                    ..Default::default()
                };
                app.show(0, cx);
                app.load_thumbnails(cx);
            },
        );
    }
    fn load_thumbnails(&self, cx: &Context<Self>) {
        let source = self.doc.as_ref().unwrap().source.clone();
        let input = source.clone();
        let task = cx
            .background_executor()
            .spawn(async move { pdf::thumbnails(&input) });
        cx.spawn(async move |this, cx| {
            let Ok(images) = task.await else { return };
            let _ = this.update(cx, |app, cx| {
                if app
                    .doc
                    .as_ref()
                    .is_some_and(|doc| Arc::ptr_eq(&source, &doc.source))
                {
                    for (page, png) in app.pages.iter_mut().zip(images) {
                        page.thumbnail = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                    }
                    cx.notify()
                }
            });
        })
        .detach();
    }
    fn show(&mut self, page: usize, cx: &mut Context<Self>) {
        let doc = self.doc.as_ref().unwrap();
        let source = doc.source.clone();
        if page == self.page && self.image.is_some() {
            return;
        }
        self.strip.scroll_to_item(page);
        self.image = None;
        self.page = page;
        self.job(
            "ページを描画中",
            cx,
            move || pdf::page_image(&source, page),
            |app, png, _| app.image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
        );
    }
    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.notice = None;
        cx.notify();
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
        let p = self.page;
        let page = &mut self.pages[p];
        let text = page.text(&doc.index.texts[p]);
        match action {
            Action::Open | Action::Dismiss => (),
            Action::Tools => self.hide_tools = !self.hide_tools,
            Action::Sidebar => {
                self.hide_pages = !self.hide_pages;
                self.strip.scroll_to_item(p);
            }
            Action::Tab(t) => {
                self.hide_tools = false;
                self.previous_tab = self.tab;
                self.tab_changed = Some(std::time::Instant::now());
                self.tab = t;
            }
            Action::Language(en) => self.english = en,
            Action::Zoom(level) => self.zoom = level,
            Action::Turn(page) => self.show(page, cx),
            Action::Toggle(i) => {
                doc.review.toggle(i);
                let page = doc.index.hits[i].page;
                self.show(page, cx);
            }
            Action::Source(use_ocr) => {
                if page.use_ocr != use_ocr {
                    page.switch(use_ocr);
                    self.fields = None;
                }
            }
            Action::Copy => {
                let value = if self.tab == Tab::Translation {
                    page.translations[self.english as usize]
                        .as_deref()
                        .unwrap_or_default()
                } else {
                    text
                };
                if !value.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned()));
                    self.notice = Some(Ok("クリップボードにコピーしました".into()));
                }
            }
            Action::Ocr => {
                let source = doc.source.clone();
                self.job(
                    "OCR で読み取り中",
                    cx,
                    move || {
                        let png = pdf::page_image(&source, p)?;
                        let result = ocr::recognize(&png)?;
                        anyhow::ensure!(!result.trim().is_empty(), "文字を読み取れませんでした");
                        Ok(result)
                    },
                    move |app, text, _| {
                        app.pages[p].recognized = Some(text);
                        app.pages[p].switch(true);
                        app.fields = None;
                        app.tab = Tab::Text;
                    },
                );
            }
            Action::Extract => {
                let texts = self
                    .pages
                    .iter()
                    .zip(&doc.index.texts)
                    .map(|(pg, raw)| pg.text(raw).to_owned())
                    .collect::<Vec<_>>();
                self.job(
                    "Ruri で項目を抽出中",
                    cx,
                    move || pdf::extract(&texts),
                    |app, fields, _| app.fields = Some(fields),
                );
            }
            Action::Translate => {
                let input = text.to_owned();
                let en = self.english;
                self.job(
                    "Hy-MT3 で翻訳中",
                    cx,
                    move || translate::translate(&input, en),
                    move |app, result, _| {
                        app.pages[p].translations[en as usize] = Some(result);
                    },
                );
            }
            Action::Save => {
                let Some(ids) = doc.review.export() else {
                    return;
                };
                let source = doc.source.clone();
                let name = format!(
                    "{}-redacted.pdf",
                    doc.path.file_stem().unwrap_or_default().to_string_lossy()
                );
                let result = cx.prompt_for_new_path(doc.path.parent().unwrap(), Some(&name));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = result.await {
                        let _ = this.update(cx, |app, cx| {
                            app.job(
                                "保存前に PDF を検査中",
                                cx,
                                move || {
                                    pdf::save(&source, &path, &ids)?;
                                    Ok(path)
                                },
                                |app, path, _| {
                                    app.notice =
                                        Some(Ok(format!("保存しました　{}", path.display())))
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

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    Application::new().with_assets(icons::Icons).run(move |cx| {
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1140.), px(790.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Folium".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(18.), px(20.))),
                }),
                window_min_size: Some(size(px(890.), px(560.))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    cx.observe_keystrokes(|app: &mut Folium, event, window, cx| {
                        let key = &event.keystroke;
                        let command = key.modifiers.platform;
                        let action = match (command, key.key.as_str()) {
                            (true, "q") => {
                                cx.quit();
                                return;
                            }
                            (true, "w") => {
                                window.remove_window();
                                return;
                            }
                            (true, "o") => Action::Open,
                            (true, "1") => Action::Tab(Tab::Text),
                            (true, "2") => Action::Tab(Tab::Fields),
                            (true, "3") => Action::Tab(Tab::Translation),
                            (true, "4") => Action::Tab(Tab::Redact),
                            (true, "0") => Action::Zoom(0),
                            (true, "+" | "=") if app.zoom + 1 < ui::LEVELS.len() => {
                                Action::Zoom(app.zoom + 1)
                            }
                            (true, "-") if app.zoom > 0 => Action::Zoom(app.zoom - 1),
                            (false, "left") if app.page > 0 => Action::Turn(app.page - 1),
                            (false, "right") if app.page + 1 < app.pages.len() => {
                                Action::Turn(app.page + 1)
                            }
                            (false, "escape") if app.notice.is_some() => Action::Dismiss,
                            _ => return,
                        };
                        app.act(action, cx);
                    })
                    .detach();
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
