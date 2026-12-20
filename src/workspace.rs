use super::*;
use folium::{
    batch::{Checkpoint, Outcome, Queue, Task as FileTask},
    compare::{self, Change},
    files::process_file,
};
use std::collections::BTreeMap;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum View {
    #[default]
    Reader,
    Edit,
    Compare,
    Files,
}

pub(super) struct Comparison {
    pub other: Document,
    pub changes: Vec<Change>,
    pub ocr_note: Option<String>,
    pub index: usize,
    pub previews: [Option<Arc<Image>>; 2],
}

pub(super) struct Jobs {
    pub queue: Queue,
    pub checkpoint: Option<Checkpoint>,
    pub directory: Option<PathBuf>,
    pub failures: BTreeMap<usize, String>,
}
impl Jobs {
    pub fn new(files: Vec<PathBuf>, task: FileTask) -> Self {
        Self {
            queue: Queue::new(task, files),
            checkpoint: None,
            directory: None,
            failures: BTreeMap::new(),
        }
    }
}
impl Default for Jobs {
    fn default() -> Self {
        Self::new(Vec::new(), FileTask::Inspect)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Work {
    Back,
    Compare,
    Change(usize),
    Files,
    Choose,
    Discard,
    Task(FileTask),
    Run,
    Report,
    Receipt,
}

fn checkpoint_folder() -> anyhow::Result<PathBuf> {
    Ok(std::env::home_dir()
        .ok_or_else(|| anyhow::anyhow!("ホームディレクトリがありません"))?
        .join("Library/Application Support/Folium"))
}

impl Jobs {
    fn save_progress(&mut self) -> anyhow::Result<()> {
        if self.checkpoint.is_none() {
            let store = Checkpoint::open(&checkpoint_folder()?)?;
            anyhow::ensure!(
                store.load()?.is_none(),
                "未完了の一括処理があります。アプリを開き直してください"
            );
            self.checkpoint = Some(store);
        }
        self.checkpoint
            .as_ref()
            .unwrap()
            .save(&self.queue, self.directory.as_deref())?;
        if self.queue.pending().is_none() {
            self.checkpoint = None;
        }
        Ok(())
    }
}

impl Folium {
    pub(super) fn restore_jobs(&mut self) -> anyhow::Result<()> {
        let folder = checkpoint_folder()?;
        if !folder.join("pending.json").try_exists()? {
            return Ok(());
        }
        let store = Checkpoint::open(&folder)?;
        let restored = match store.load() {
            Ok(state) => state,
            Err(err) => {
                self.jobs.checkpoint = Some(store);
                self.view = View::Files;
                return Err(err);
            }
        };
        if let Some((queue, directory)) = restored {
            let failures = queue
                .results()
                .iter()
                .enumerate()
                .filter(|(_, r)| matches!(r, Outcome::Failed))
                .map(|(i, _)| (i, "前回の処理".into()))
                .collect();
            self.jobs = Jobs {
                queue,
                directory,
                failures,
                checkpoint: Some(store),
            };
            self.view = View::Files;
            self.notice = Some(Ok(
                "前回の一括処理を復元しました。入力と出力先を確認して再開してください。".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn workspace(&mut self, work: Work, cx: &mut Context<Self>) {
        match work {
            Work::Back => {
                self.comparison = None;
                self.view = View::Reader;
            }
            Work::Files => self.view = View::Files,
            Work::Change(index) => self.preview_change(index, cx),
            Work::Discard => {
                if let Some(store) = &self.jobs.checkpoint {
                    match store.clear() {
                        Ok(()) => self.jobs = Jobs::default(),
                        Err(err) => self.notice = Some(Err(err.to_string())),
                    }
                }
            }
            Work::Task(task) => {
                if self.jobs.checkpoint.is_none() && self.jobs.queue.results().is_empty() {
                    self.jobs = Jobs::new(self.jobs.queue.files().to_vec(), task);
                }
            }
            Work::Run if self.jobs.queue.pending().is_none() => (),
            Work::Run
                if self.jobs.queue.task() == FileTask::Inspect || self.jobs.directory.is_some() =>
            {
                self.run_files(cx)
            }
            Work::Run | Work::Choose | Work::Compare => {
                let directory = matches!(work, Work::Run);
                let prompt = if directory {
                    "出力先を選択"
                } else if matches!(work, Work::Choose) {
                    "PDF を選択"
                } else {
                    "比較する PDF を選択"
                };
                let selection = cx.prompt_for_paths(PathPromptOptions {
                    files: !directory,
                    directories: directory,
                    multiple: matches!(work, Work::Choose),
                    prompt: Some(prompt.into()),
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = selection.await
                        && !paths.is_empty()
                    {
                        let _ = this.update(cx, |app, cx| {
                            if app.busy.is_some() {
                                return;
                            }
                            if directory {
                                app.jobs.directory = Some(paths[0].clone());
                                app.run_files(cx);
                            } else if matches!(work, Work::Choose) {
                                app.choose_files(paths, cx);
                            } else {
                                app.compare(paths[0].clone(), cx);
                            }
                        });
                    }
                })
                .detach();
            }
            Work::Report | Work::Receipt => {
                let receipt = matches!(work, Work::Receipt);
                let (dir, name) = if receipt {
                    let Some((path, _)) = &self.receipt else {
                        return;
                    };
                    (path.parent(), "inspection.json")
                } else {
                    (
                        self.jobs
                            .directory
                            .as_deref()
                            .or_else(|| self.jobs.queue.files().first()?.parent()),
                        "batch.json",
                    )
                };
                let Some(dir) = dir else { return };
                let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned());
                let path = cx.prompt_for_new_path(&dir, Some(name));
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = path.await {
                        let _ = this.update(cx, |app, cx| {
                            let result = if receipt {
                                let Some((_, report)) = &app.receipt else {
                                    return;
                                };
                                report.save(&path)
                            } else {
                                app.jobs.queue.save_report(&path)
                            };
                            app.notice = Some(
                                result
                                    .map(|()| format!("保存しました　{}", path.display()))
                                    .map_err(|err| err.to_string()),
                            );
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }
    }
    pub(super) fn choose_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if self.jobs.checkpoint.is_some() {
            self.notice = Some(Err(
                "未完了の一括処理を再開するか、再開データを破棄してください。".into(),
            ));
            self.view = View::Files;
            cx.notify();
            return;
        }
        self.comparison = None;
        let files = files
            .into_iter()
            .map(|p| std::path::absolute(&p).unwrap_or(p))
            .collect();
        self.jobs = Jobs::new(files, self.jobs.queue.task());
        self.view = View::Files;
        self.notice = None;
        cx.notify();
    }
    fn run_files(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = self.jobs.save_progress() {
            self.notice = Some(Err(format!("再開データを保存できません　{err}")));
            cx.notify();
            return;
        }
        let queue = &self.jobs.queue;
        let start = queue.results().len();
        let total = queue.files().len();
        let task = queue.task();
        let directory = self.jobs.directory.clone();
        let files = queue.files()[start..].to_vec();
        self.batch = Some(Batch {
            current: start + 1,
            total,
            stop: false,
        });
        self.busy = Some("一括処理中");
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            for (offset, path) in files.into_iter().enumerate() {
                let i = start + offset;
                let dir = directory.clone();
                let result = executor
                    .spawn(async move { process_file(&path, task, i, dir.as_deref()) })
                    .await;
                let proceed = this
                    .update(cx, |app, cx| {
                        let outcome = result.unwrap_or_else(|err| {
                            app.jobs.failures.insert(i, err.to_string());
                            Outcome::Failed
                        });
                        app.jobs.queue.record(outcome);
                        if let Err(err) = app.jobs.save_progress() {
                            app.notice = Some(Err(format!(
                                "再開位置を更新できないため停止しました　{err}"
                            )));
                            app.batch = None;
                            app.busy = None;
                            cx.notify();
                            return false;
                        }
                        let batch = app.batch.as_mut().unwrap();
                        cx.notify();
                        if batch.stop || i + 1 == total {
                            app.batch = None;
                            app.busy = None;
                            return false;
                        }
                        batch.current += 1;
                        true
                    })
                    .unwrap_or(false);
                if !proceed {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn compare(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(book) = self.book.clone() else {
            return;
        };
        self.job(
            "文書を比較中",
            cx,
            move || {
                let other = Document::open(path)?;
                let before = book.document();
                let scans = before.index.texts.iter().chain(&other.index.texts)
                    .any(|text| text.trim().is_empty()) && before.source != other.source;
                let (changes, ocr_note) = if scans {
                    match compare::compare_with_ocr(before, &other, &folium::ocr::Ocr::default()) {
                        Ok(changes) => (changes, Some("文字層のないページには OCR を使用しました。認識結果を原本と照合してください。".into())),
                        Err(err) => (compare::compare(before, &other)?, Some(format!("OCR を使用できないため、文字層と画像で比較しました。{err}"))),
                    }
                } else {
                    (compare::compare(before, &other)?, None)
                };
                Ok(Comparison {
                    other,
                    changes,
                    ocr_note,
                    index: 0,
                    previews: [None, None],
                })
            },
            |app, result, cx| {
                app.comparison = Some(result);
                app.view = View::Compare;
                app.preview_change(0, cx);
            },
        );
    }
    fn preview_change(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(pair) = &mut self.comparison else {
            return;
        };
        let Some(change) = pair.changes.get(i) else {
            return;
        };
        pair.index = i;
        pair.previews = [None, None];
        let left = self.book.as_ref().unwrap().document().source.clone();
        let right = pair.other.source.clone();
        let indices = [change.before, change.after];
        self.job(
            "差分を描画中",
            cx,
            move || {
                let mut images = [None, None];
                for (slot, source) in [left, right].into_iter().enumerate() {
                    if let Some(page) = indices[slot] {
                        images[slot] = Some(Arc::new(Image::from_bytes(
                            ImageFormat::Png,
                            pdf::page_image(&source, page)?,
                        )));
                    }
                }
                Ok(images)
            },
            |app, images, _| app.comparison.as_mut().unwrap().previews = images,
        );
    }
}
