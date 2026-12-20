use super::*;
use folium_edit::Editor;

pub(crate) struct Draft {
    editor: Editor,
    cursor: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum Edit {
    Open,
    Select(usize),
    Earlier,
    Later,
    Duplicate,
    Remove,
    Undo,
    Redo,
    Export,
}

impl Folium {
    pub(crate) fn edit(&mut self, action: Edit, cx: &mut Context<Self>) {
        let Some(book) = &self.book else { return };
        let doc = book.document();
        if matches!(action, Edit::Open) {
            if self.draft.is_none() {
                match Editor::new(doc.index.pages) {
                    Ok(editor) => {
                        self.draft = Some(Draft {
                            editor,
                            cursor: self.page,
                        })
                    }
                    Err(err) => {
                        self.notice = Some(Err(err.to_string()));
                        return;
                    }
                }
            }
            self.view = View::Edit;
            return;
        }
        let Some(Draft { editor, cursor }) = &mut self.draft else {
            return;
        };
        let index = *cursor;
        match action {
            Edit::Open => (),
            Edit::Select(i) => *cursor = i,
            Edit::Earlier => {
                if index > 0 && editor.move_page(index, index - 1) {
                    *cursor -= 1
                }
            }
            Edit::Later => {
                if editor.move_page(index, index + 1) {
                    *cursor += 1
                }
            }
            Edit::Duplicate => {
                if editor.duplicate(index) {
                    *cursor += 1
                }
            }
            Edit::Remove => {
                editor.remove(index);
            }
            Edit::Undo => {
                editor.undo();
            }
            Edit::Redo => {
                editor.redo();
            }
            Edit::Export => {
                let Some(parent) = doc.path.parent() else {
                    return;
                };
                let prompt = cx.prompt_for_new_path(parent, Some("edited.pdf"));
                let source = doc.source.clone();
                let snapshot = editor.clone();
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(path))) = prompt.await {
                        let _ = this.update(cx, |app, cx| {
                            app.job(
                                "編集した PDF を保存中",
                                cx,
                                move || {
                                    snapshot.save(&source, &path)?;
                                    Ok(path)
                                },
                                |app, path, _| {
                                    app.notice =
                                        Some(Ok(format!("保存しました　{}", path.display())))
                                },
                            );
                        });
                    }
                })
                .detach();
            }
        }
        *cursor = (*cursor).min(editor.pages().len() - 1);
        cx.notify();
    }

    pub(super) fn edit_view(&self, cx: &Context<Self>) -> Div {
        let draft = self.draft.as_ref().unwrap();
        let editor = &draft.editor;
        let current = draft.cursor;
        let count = editor.pages().len();
        let mut bar = row()
            .gap_1()
            .child(heading(format!("{} / {count}", current + 1)))
            .child(separator());
        for (id, label, edit, enabled) in [
            ("earlier", "前へ", Edit::Earlier, current > 0),
            ("later", "後ろへ", Edit::Later, current + 1 < count),
            ("duplicate", "複製", Edit::Duplicate, count < 200),
            ("remove", "削除", Edit::Remove, count > 1),
            ("undo", "取り消す", Edit::Undo, editor.can_undo()),
            ("redo", "やり直す", Edit::Redo, editor.can_redo()),
        ] {
            bar = bar.child(self.control(id, label, Action::Edit(edit), enabled, cx));
        }
        bar = bar.child(div().flex_1()).child(self.primary(
            "export-edit",
            "別名で保存",
            Action::Edit(Edit::Export),
            editor.is_modified(),
            cx,
        ));
        let mut grid = div()
            .id("page-editor")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .content_start()
            .gap_4()
            .p_2();
        for (i, &source) in editor.pages().iter().enumerate() {
            let active = i == current;
            let mut preview = div()
                .w(px(152.))
                .h(px(188.))
                .bg(white())
                .rounded_sm()
                .shadow_sm();
            if let Some(image) = &self.thumbnails[source] {
                preview = preview.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                );
            }
            grid =
                grid.child(
                    div()
                        .id(("output", i))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .rounded_lg()
                        .border_2()
                        .border_color(if active { rgb(GREEN) } else { rgba(0) })
                        .bg(if active { rgb(PALE) } else { rgb(0xeaecea) })
                        .cursor_pointer()
                        .child(preview)
                        .child(
                            row()
                                .justify_between()
                                .child(heading(format!("{}", i + 1)))
                                .child(muted(format!("原本 {} ページ", source + 1))),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.act(Action::Edit(Edit::Select(i)), cx)
                        })),
                );
        }
        panel().flex_1().min_h_0().child(bar)
            .child(muted("原本からページを並べ直します。墨消しや翻訳は反映されません。別の文書を開く前に保存してください。"))
            .child(grid)
    }
}
