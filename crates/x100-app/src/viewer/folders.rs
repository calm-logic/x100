use std::ops::Range;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Role, SharedString, Task, Window,
    div, prelude::*, uniform_list,
};
use x100_client::{ClientError, file_links};
use x100_core::id::ProjectId;
use x100_proto::{EntryKind, FileFrom, Folder, FolderEntry, FoundPath, ListFolder};

use crate::chat::icons;
use crate::listbox::{self, Choice};
use crate::session::Session;
use crate::zoom::px;
use crate::{theme, widgets};

const ROW: f32 = 26.;
const ROWS: usize = 12;

pub enum Picked {
    File(FoundPath),
    Closed,
}

#[derive(Debug, Clone, PartialEq)]
enum Row {
    Up,
    Entry(FolderEntry),
}

impl Row {
    fn name(&self) -> &str {
        match self {
            Row::Up => "..",
            Row::Entry(entry) => &entry.name,
        }
    }
}

pub struct FolderPicker {
    session: Entity<Session>,
    project: ProjectId,
    from: FileFrom,
    path: String,
    rows: Vec<Row>,
    notes: Vec<String>,
    refused: Option<String>,
    choice: Choice,
    focus: FocusHandle,
    _read: Task<()>,
}

impl EventEmitter<Picked> for FolderPicker {}

impl FolderPicker {
    pub fn new(
        session: Entity<Session>,
        project: ProjectId,
        from: FileFrom,
        folder: String,
        prefer: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut picker = Self {
            session,
            project,
            from,
            path: String::new(),
            rows: Vec::new(),
            notes: Vec::new(),
            refused: None,
            choice: Choice::default(),
            focus: cx.focus_handle(),
            _read: Task::ready(()),
        };
        picker.enter(folder, prefer, cx);
        picker
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    pub fn names(&self) -> Vec<&str> {
        self.rows.iter().map(Row::name).collect()
    }

    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    pub fn chosen(&self) -> Option<&str> {
        self.rows.get(self.choice.at()).map(Row::name)
    }

    fn enter(&mut self, folder: String, prefer: Option<String>, cx: &mut Context<Self>) {
        self.path.clone_from(&folder);
        self.rows.clear();
        self.refused = None;
        self.notes = vec!["Reading the folder\u{2026}".into()];
        let asked = ListFolder {
            project: self.project,
            path: folder,
            from: self.from,
        };
        let client = self.session.read(cx).client().clone();
        self._read = cx.spawn(async move |this, cx| {
            let read = client.request(asked).await;
            let _ = this.update(cx, |picker, cx| {
                picker.arrived(read, prefer.as_deref());
                cx.notify();
            });
        });
        cx.notify();
    }

    fn arrived(&mut self, read: Result<Folder, ClientError>, prefer: Option<&str>) {
        self.notes.clear();
        self.rows.clear();
        let folder = match read {
            Ok(folder) => Some(folder),
            Err(e) => {
                self.refused = Some(file_links::refusal(&e));
                None
            }
        };
        if let Some(folder) = &folder {
            self.path.clone_from(&folder.path);
            self.notes = notes(folder);
        }
        if !self.path.is_empty() {
            self.rows.push(Row::Up);
        }
        let entries = folder.map(|f| f.entries).unwrap_or_default();
        self.rows.extend(entries.into_iter().map(Row::Entry));
        let at = self
            .rows
            .iter()
            .position(|row| Some(row.name()) == prefer)
            .unwrap_or(0);
        self.choice.choose(at);
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        if self.path.is_empty() {
            return;
        }
        let (above, left) = match self.path.rsplit_once('/') {
            Some((above, name)) => (above.to_owned(), name.to_owned()),
            None => (String::new(), self.path.clone()),
        };
        self.enter(above, Some(left), cx);
    }

    fn open(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at).cloned() else {
            return;
        };
        self.choice.choose(at);
        let Row::Entry(entry) = row else {
            return self.up(cx);
        };
        let path = if self.path.is_empty() {
            entry.name
        } else {
            format!("{}/{}", self.path, entry.name)
        };
        match entry.kind {
            EntryKind::Folder => self.enter(path, None, cx),
            EntryKind::File | EntryKind::Link => cx.emit(Picked::File(FoundPath {
                path,
                from: self.from,
            })),
            EntryKind::Submodule => {}
        }
        cx.notify();
    }

    fn enters(&self) -> bool {
        matches!(
            self.rows.get(self.choice.at()),
            Some(Row::Entry(FolderEntry {
                kind: EntryKind::Folder,
                ..
            }))
        )
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = listbox::plain_key(event) else {
            return;
        };
        match key {
            "escape" => cx.emit(Picked::Closed),
            "enter" => self.open(self.choice.at(), cx),
            "right" if self.enters() => self.open(self.choice.at(), cx),
            "left" | "backspace" => self.up(cx),
            _ if self.choice.step(key, self.rows.len()) => cx.notify(),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let row = self.rows.get(at)?;
        let (icon, label, selector) = match row {
            Row::Up => (
                icons::UP,
                "The folder above".to_owned(),
                "folder-up".to_owned(),
            ),
            Row::Entry(entry) => {
                let (icon, kind) = match entry.kind {
                    EntryKind::Folder => (icons::FOLDER, "folder"),
                    EntryKind::File => (icons::FILE, "file"),
                    EntryKind::Link => (icons::FILE, "link"),
                    EntryKind::Submodule => (icons::FOLDER, "submodule, not opened"),
                };
                (
                    icon,
                    format!("{}, {kind}", entry.name),
                    format!("folder-row-{}", entry.name),
                )
            }
        };
        let is_submodule = matches!(
            row,
            Row::Entry(FolderEntry {
                kind: EntryKind::Submodule,
                ..
            })
        );
        Some(
            listbox::option(
                ("folder-row", at),
                SharedString::from(label),
                (at, self.rows.len()),
                at == self.choice.at(),
            )
            .debug_selector(move || selector.clone())
            .h(px(ROW))
            .px(px(7.))
            .gap(px(7.))
            .rounded(px(6.))
            .when(is_submodule, |d| d.opacity(0.5).cursor_default())
            .on_click(cx.listener(move |this, _, _, cx| this.open(at, cx)))
            .child(icons::drawn(icon, 14.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(row.name().to_owned()),
            )
            .into_any_element(),
        )
    }
}

fn notes(folder: &Folder) -> Vec<String> {
    let mut notes = Vec::new();
    if folder.cut {
        notes.push(format!(
            "Only the first {} are listed.",
            folder.entries.len()
        ));
    }
    match folder.withheld {
        0 if folder.entries.is_empty() => notes.push("This folder is empty.".into()),
        0 => {}
        1 => notes.push("1 credential file or folder is not shown.".into()),
        n => notes.push(format!("{n} credential files and folders are not shown.")),
    }
    notes
}

impl Render for FolderPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = if self.path.is_empty() {
            "Project files"
        } else {
            self.path.as_str()
        };
        let heading = div()
            .debug_selector(|| "folder-path".into())
            .px(px(7.))
            .py(px(3.))
            .text_size(px(theme::TINY))
            .text_color(theme::muted())
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(shown.to_owned());
        let note = |text: &String, colour| {
            div()
                .px(px(7.))
                .py(px(3.))
                .text_size(px(theme::TINY))
                .text_color(colour)
                .child(text.clone())
        };
        let count = self.rows.len();
        widgets::confined(div(), &self.focus)
            .id("folder-picker")
            .debug_selector(|| "folder-picker".into())
            .role(Role::ListBox)
            .aria_label(format!("Files in {shown}"))
            .on_key_down(cx.listener(Self::key))
            .w(px(280.))
            .whitespace_normal()
            .p(px(5.))
            .flex()
            .flex_col()
            .bg(theme::raised())
            .border_1()
            .border_color(theme::line())
            .rounded(px(10.))
            .child(heading)
            .when(count > 0, |d| {
                d.child(
                    div().h(px(ROW) * count.min(ROWS) as f32).child(
                        uniform_list(
                            "folder-rows",
                            count,
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.filter_map(|at| this.row(at, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(self.choice.scroll())
                        .size_full(),
                    ),
                )
            })
            .children(
                self.refused.iter().map(|why| {
                    note(why, theme::error()).debug_selector(|| "folder-refused".into())
                }),
            )
            .children(self.notes.iter().map(|text| note(text, theme::dim())))
    }
}
