mod workspace;
use workspace::{Comparison, Jobs, View, Work};
mod icons;
mod search;
mod theme;
use folium::{Redactions, search::Search};
use search::SearchInput;

mod ui;
use folium::{
    Book, Language, Operation, TranslationModel,
    extract::Field,
    pdf::{self, Document},
};
use gpui::{prelude::*, *};
use std::{path::PathBuf, sync::Arc};
use ui::{
    edit::{Draft, Edit},
    leaks::Leaks,
};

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
    view: View,
    jobs: Jobs,
    draft: Option<Draft>,
    comparison: Option<Comparison>,
    receipt: Option<(PathBuf, pdf::RemovalReport)>,
    book: Option<Book>,
    review: Redactions,
    leaks: Leaks,
    input: Option<Entity<SearchInput>>,
    query: String,
    matches: Search,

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
    review_start: Option<usize>,
    correction: Option<(usize, Entity<SearchInput>)>,
    image: Option<Arc<Image>>,
    fields: Option<Vec<Field>>,
    busy: Option<&'static str>,
    notice: Option<Result<String, String>>,
}

#[derive(Clone, Copy)]
enum Action {
    Work(Work),
    Edit(Edit),
    /// Open a file and start with this tab.
    Begin(Tab),
    Open,
    Save,
    Turn(usize),
    Toggle(usize),
    Extract,
    Suggest,
    /// Look for hidden content again after a failure.
    Audit,
    CoverLeaks,
    AddMatches,
    ClearSearch,
    Match(usize),
    Next(bool),
    OcrAll,
    TranslateAll,
    SaveTranslation,
    Retranslate,
    Stop,
    Ocr,
    Translate,
    Copy,
    Source(bool),
    Language(bool),
    Model(TranslationModel),
    ReviewLines(Option<usize>),
    ApplyCorrection,
    CancelCorrection,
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
                let input = cx.new(SearchInput::new);
                cx.observe(&input, |app, input, cx| {
                    let query = input.read(cx).query().to_owned();
                    if query != app.query {
                        app.query = query;
                        app.refresh_search(cx);
                    }
                })
                .detach();
                *app = Self {
                    tab: if app.book.is_none() {
                        app.tab
                    } else {
                        Tab::Text
                    },
                    input: Some(input),
                    jobs: std::mem::take(&mut app.jobs),
                    thumbnails: vec![None; book.pages().len()],
                    review: Redactions::new(&book),
                    book: Some(book),
                    english: true,
                    ..Default::default()
                };
                app.show(0, cx);
                app.load_thumbnails(cx);
                if app.tab == Tab::Redact {
                    app.audit(cx);
                }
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
        self.review_start = self.review_start.map(|_| 0);
        self.job(
            "ページを描画中",
            cx,
            move || pdf::page_image(&source, page),
            |app, png, _| app.image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
        );
    }
    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(book) = &self.book else { return };
        self.matches.reset(book.find(&self.query));
        cx.notify();
    }
    fn jump_to_match(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.matches.current() {
            self.show(self.matches.hits()[i].page, cx);
        }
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
                        app.refresh_search(cx);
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
    /// Handle a key in the editor. False leaves it to the workspace.
    fn edit_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = &self.draft else {
            return false;
        };
        let typing = draft.typing(window, cx);
        if typing.is_some_and(|input| input.read(cx).composing()) {
            return true;
        }
        let edit = match (key.modifiers.secondary(), key.key.as_str()) {
            (true, "z") if key.modifiers.shift => Edit::Redo,
            (true, "y") => Edit::Redo,
            (true, "z") => Edit::Undo,
            (true, "enter") => Edit::Apply,
            (false, "escape") if typing.is_some() => {
                window.blur();
                return true;
            }
            (false, "escape") if draft.has_target() => Edit::Clear,
            (false, "escape") => return false,
            _ if typing.is_some() => return true,
            (false, "backspace" | "delete") if draft.has_target() => Edit::Delete,
            (false, "left") if draft.page() > 0 => Edit::Select(draft.page() - 1),
            (false, "right") => Edit::Select(draft.page() + 1),
            _ => return true,
        };
        self.act(Action::Edit(edit), cx);
        true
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
        if let Some((line, input)) = &self.correction {
            match action {
                Action::CancelCorrection => self.correction = None,
                Action::ApplyCorrection if !input.read(cx).composing() => {
                    let lang = self.language();
                    let value = input.read(cx).query();
                    match self
                        .book
                        .as_mut()
                        .unwrap()
                        .correct_translation(self.page, lang, *line, value)
                    {
                        Ok(()) => self.correction = None,
                        Err(err) => self.notice = Some(Err(err.to_string())),
                    }
                }
                _ => (),
            }
            return;
        }
        if let Action::Edit(edit) = action {
            self.edit(edit, cx);
            return;
        }
        if let Action::Work(work) = action {
            self.workspace(work, cx);
            return;
        }
        if let Action::Begin(tab) = action {
            self.tab = tab;
        }
        if matches!(action, Action::Open | Action::Begin(_)) {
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
        if matches!(action, Action::Retranslate) {
            self.retranslate(cx);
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
            Action::Edit(_)
            | Action::Work(_)
            | Action::Open
            | Action::Begin(_)
            | Action::Retranslate
            | Action::Dismiss
            | Action::Stop => (),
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
                if t == Tab::Redact {
                    self.audit(cx);
                }
            }
            Action::Audit => self.audit(cx),
            Action::CoverLeaks => self.cover_leaks(),
            Action::ApplyCorrection | Action::CancelCorrection => (),
            Action::ReviewLines(start) => self.review_start = start,
            Action::Language(en) => self.english = en,
            Action::Model(model) => book.set_translation_model(model),
            Action::Zoom(level) => self.zoom = level,
            Action::Turn(page) => self.show(page, cx),
            Action::Toggle(i) => {
                self.review.toggle(i);
                let page = self.review.hits()[i].page;
                self.show(page, cx);
            }
            Action::Source(use_ocr) => {
                if page.uses_ocr() != use_ocr && book.use_ocr(p, use_ocr).is_ok() {
                    self.fields = None;
                    self.refresh_search(cx);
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
            Action::Match(i) => {
                self.matches.select(i);
                self.jump_to_match(cx);
            }
            Action::Next(forward) => {
                if let Some(i) = self.matches.current()
                    && self.matches.hits()[i].page != self.page
                {
                    self.jump_to_match(cx);
                    return;
                }
                if forward {
                    self.matches.next_match()
                } else {
                    self.matches.previous_match()
                }
                self.jump_to_match(cx);
            }
            Action::ClearSearch => {
                self.input
                    .as_ref()
                    .unwrap()
                    .update(cx, |input, cx| input.clear(cx));
            }
            Action::AddMatches => {
                let count = self.review.add(self.matches.hits().iter().cloned());
                self.act(Action::Tab(Tab::Redact), cx);
                self.notice = Some(Ok(format!(
                    "検索結果から {count} 行を追加しました。消す行を選択してください。"
                )));
            }
            Action::Suggest => {
                let input = book.clone();
                self.job(
                    "Ruri で墨消し候補を検出中",
                    cx,
                    move || input.suggest_redactions(),
                    |app, hits, _| {
                        let count = app.review.add(hits);
                        app.notice = Some(Ok(format!(
                            "新しい候補は {count} 行です。消す行を選択してください。"
                        )));
                    },
                );
            }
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
                let masks = self.review.export();
                let translated = matches!(action, Action::SaveTranslation);
                if translated == masks.is_some() {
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
                                    if let Some(hits) = masks {
                                        let report = pdf::save_with_report(
                                            &input.document().source,
                                            &path,
                                            &hits,
                                        )?;
                                        Ok((path, Some(report)))
                                    } else {
                                        input.save_translation(&path, lang)?;
                                        Ok((path, None))
                                    }
                                },
                                |app, (path, report), _| {
                                    let message = if let Some(report) = report {
                                        let check = report.inspection();
                                        let summary = format!(
                                            "検査済み　{} ページ・黒塗り {} か所　{}",
                                            check.pages,
                                            check.masks,
                                            path.display()
                                        );
                                        app.receipt = Some((path, report));
                                        summary
                                    } else {
                                        format!("保存しました　{}", path.display())
                                    };
                                    app.notice = Some(Ok(message));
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
    let paths = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    Application::new().with_assets(icons::Icons).run(move |cx| {
        search::install(cx);
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(800.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Folium".into()),
                    // Windows draws no buttons on a transparent title bar.
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(18.), px(19.))),
                }),
                window_min_size: Some(size(px(890.), px(560.))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    cx.observe_keystrokes(|app: &mut Folium, event, window, cx| {
                        let key = &event.keystroke;
                        let command = key.modifiers.secondary();
                        if let Some((_, input)) = &app.correction
                            && !(command && matches!(key.key.as_str(), "q" | "w"))
                        {
                            if !input.read(cx).composing() {
                                match key.key.as_str() {
                                    "escape" => app.act(Action::CancelCorrection, cx),
                                    "enter" => app.act(Action::ApplyCorrection, cx),
                                    _ => (),
                                }
                            }
                            return;
                        }
                        if app.view != View::Reader
                            && !(command && matches!(key.key.as_str(), "q" | "w"))
                        {
                            if app.view == View::Edit && app.edit_key(key, window, cx) {
                                return;
                            }
                            let work = match (app.view, key.key.as_str()) {
                                (_, "escape") => Work::Back,
                                (View::Compare, "left" | "right") => {
                                    let Some(pair) = &app.comparison else { return };
                                    Work::Change(if key.key.as_str() == "left" {
                                        pair.index.saturating_sub(1)
                                    } else {
                                        pair.index + 1
                                    })
                                }
                                _ => return,
                            };
                            app.act(Action::Work(work), cx);
                            return;
                        }
                        if command
                            && key.key.as_str() == "f"
                            && app.busy.is_none()
                            && let Some(input) = app.input.clone()
                        {
                            app.act(Action::Tab(Tab::Text), cx);
                            window.focus(&input.focus_handle(cx));
                            return;
                        }
                        if let Some(input) = &app.input
                            && app.tab == Tab::Text
                            && !app.hide_tools
                            && input.focus_handle(cx).is_focused(window)
                        {
                            match key.key.as_str() {
                                "left" | "right" => return,
                                "escape" => {
                                    window.blur();
                                    return;
                                }
                                "enter" if !input.read(cx).composing() => {
                                    app.act(Action::Next(!key.modifiers.shift), cx);
                                    return;
                                }
                                _ => (),
                            }
                        }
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
                    if let Err(err) = app.restore_jobs() {
                        app.notice = Some(Err(format!("一括処理の復元に失敗しました　{err}")));
                    }
                    if paths.len() > 1 {
                        app.choose_files(paths, cx);
                    } else if let Some(p) = paths.into_iter().next() {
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
