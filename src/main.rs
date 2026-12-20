mod icons;

mod ui;
use folium::{
    Book, Language, Operation,
    extract::Field,
    pdf::{self, Document, Review},
};
use gpui::{prelude::*, *};
use std::{path::PathBuf, sync::Arc};

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    Text,
    Fields,
    Translation,
    Redact,
}

struct Batch {
    current: usize,
    total: usize,
    stop: bool,
}
#[derive(Default)]
struct Folium {
    book: Option<Book>,
    review: Review,
    batch: Option<Batch>,
    thumbnails: Vec<Option<Arc<Image>>>,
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
    OcrAll,
    TranslateAll,
    SaveTranslation,
    Stop,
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
            move || Book::open(path),
            |app, book, cx| {
                *app = Self {
                    thumbnails: vec![None; book.pages().len()],
                    review: Review::new(book.document().index.hits.len()),
                    book: Some(book),
                    english: true,
                    ..Default::default()
                };
                app.show(0, cx);
                app.load_thumbnails(cx);
            },
        );
    }
    fn load_thumbnails(&self, cx: &Context<Self>) {
        let source = self.book.as_ref().unwrap().document().source.clone();
        let input = source.clone();
        let task = cx
            .background_executor()
            .spawn(async move { pdf::thumbnails(&input) });
        cx.spawn(async move |this, cx| {
            let Ok(images) = task.await else { return };
            let _ = this.update(cx, |app, cx| {
                if app
                    .book
                    .as_ref()
                    .is_some_and(|doc| Arc::ptr_eq(&source, &doc.document().source))
                {
                    for (page, png) in app.thumbnails.iter_mut().zip(images) {
                        *page = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                    }
                    cx.notify()
                }
            });
        })
        .detach();
    }
    fn show(&mut self, page: usize, cx: &mut Context<Self>) {
        let doc = self.book.as_ref().unwrap().document();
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
    fn language(&self) -> Language {
        if self.english {
            Language::English
        } else {
            Language::Japanese
        }
    }
    fn start(&mut self, op: Operation, all: bool, cx: &mut Context<Self>) {
        let mut book = self.book.clone().unwrap();
        let range = if all {
            0..book.pages().len()
        } else {
            self.page..self.page + 1
        };
        let total = range.len();
        self.batch = Some(Batch {
            current: 1,
            total,
            stop: false,
        });
        self.busy = Some(match op {
            Operation::Ocr => "OCR で読み取り中",
            Operation::Translate(_) => "翻訳中",
        });
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            for (step, i) in range.enumerate() {
                let (updated, result) = executor
                    .spawn(async move {
                        let result = book.run(op, i..i + 1, |_| true);
                        (book, result)
                    })
                    .await;
                book = updated;
                let proceed = this
                    .update(cx, |app, cx| {
                        if app.book.as_ref().unwrap().text(i) != book.text(i) {
                            app.fields = None;
                        }
                        app.book = Some(book.clone());
                        let batch = app.batch.as_mut().unwrap();
                        cx.notify();
                        if let Err(err) = result {
                            app.notice = Some(Err(format!("{err:#}")));
                        } else if step + 1 < total {
                            if !batch.stop {
                                batch.current += 1;
                                return true;
                            }
                            app.notice = Some(Ok(format!(
                                "{} ページで停止しました。再実行すると続きから処理します。",
                                step + 1
                            )));
                        }
                        app.busy = None;
                        app.batch = None;
                        false
                    })
                    .unwrap_or(false);
                if !proceed {
                    break;
                }
            }
        })
        .detach();
    }
    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if matches!(action, Action::Stop)
            && let Some(batch) = &mut self.batch
        {
            batch.stop = true;
            cx.notify();
            return;
        }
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
        let lang = self.language();
        let Some(book) = self.book.as_mut() else {
            return;
        };
        let p = self.page;
        let doc = book.document();
        let page = &book.pages()[p];
        let text = book.text(p).unwrap();
        match action {
            Action::Open | Action::Dismiss | Action::Stop => (),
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
                self.review.toggle(i);
                let page = doc.index.hits[i].page;
                self.show(page, cx);
            }
            Action::Source(use_ocr) => {
                if page.uses_ocr() != use_ocr && book.use_ocr(p, use_ocr).is_ok() {
                    self.fields = None;
                }
            }
            Action::Copy => {
                let value = if self.tab == Tab::Translation {
                    page.translation(lang).unwrap_or_default()
                } else {
                    text
                };
                if !value.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned()));
                    self.notice = Some(Ok("クリップボードにコピーしました".into()));
                }
            }
            Action::Ocr | Action::OcrAll => {
                self.start(Operation::Ocr, matches!(action, Action::OcrAll), cx)
            }
            Action::Translate | Action::TranslateAll => self.start(
                Operation::Translate(lang),
                matches!(action, Action::TranslateAll),
                cx,
            ),
            Action::Extract => {
                let input = book.clone();
                self.job(
                    "Ruri で項目を抽出中",
                    cx,
                    move || input.extract(),
                    |app, fields, _| app.fields = Some(fields),
                );
            }
            Action::Save | Action::SaveTranslation => {
                let ids = self.review.export();
                let translated = matches!(action, Action::SaveTranslation);
                if translated == ids.is_some() {
                    return;
                }
                let input = book.clone();
                let suffix = if !translated {
                    "redacted"
                } else if self.english {
                    "en"
                } else {
                    "ja"
                };
                let name = format!(
                    "{}-{suffix}.pdf",
                    doc.path.file_stem().unwrap_or_default().to_string_lossy()
                );
                let result = cx.prompt_for_new_path(doc.path.parent().unwrap(), Some(&name));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = result.await {
                        let _ = this.update(cx, |app, cx| {
                            app.job(
                                "PDF を保存中",
                                cx,
                                move || {
                                    if let Some(ids) = ids {
                                        pdf::save(&input.document().source, &path, &ids)?;
                                    } else {
                                        input.save_translation(&path, lang)?;
                                    }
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
                            (false, "right") if app.page + 1 < app.thumbnails.len() => {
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
