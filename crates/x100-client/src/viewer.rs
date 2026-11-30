//! What the full-screen evidence viewer shows and steps through: each file once, with what it is,
//! which task it belongs to and who made it, and the list the arrow keys go through. Every client
//! that opens evidence reads it from here, so the terminal and the builder's MCP server can share
//! the same list later.

use x100_core::fold::{FileRecord, ProjectState};
use x100_core::id::FileId;

use crate::roadmap::{Entry, What, party};

/// The place a file belongs to when it is not evidence of a task: the project's own files.
pub const PROJECT_FILES: &str = "the project's files";

/// How a file is shown in the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A still picture.
    Image,
    /// An animated picture, which plays on its own.
    Gif,
    /// A video. The app has no video player yet, so it is shown with its name and saved or opened.
    Video,
    /// Text and logs, shown as scrollable monospace.
    Text,
    /// Anything else: shown by name, and saved or opened.
    Other,
}

/// Picks how a file of `media_type` is shown.
pub fn kind(media_type: &str) -> Kind {
    match media_type {
        "image/gif" => Kind::Gif,
        t if t.starts_with("image/") => Kind::Image,
        t if t.starts_with("video/") => Kind::Video,
        t if t.starts_with("text/") || t == "application/json" => Kind::Text,
        _ => Kind::Other,
    }
}

/// One file in the viewer, with the caption that says what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub file: FileId,
    pub name: String,
    pub media_type: String,
    pub kind: Kind,
    /// What it is, in words: "Recording", or "Evidence" for a file attached to a comment.
    pub what: &'static str,
    /// The task or place it belongs to: its thread's title.
    pub task: String,
    /// Who made it: a role, "You" for the builder, or "x100" for a check it ran.
    pub by: String,
}

impl Item {
    /// The caption under the item: "Recording · T-005 Title · made by Tech".
    pub fn caption(&self) -> String {
        format!("{} · {} · made by {}", self.what, self.task, self.by)
    }
}

/// The files a project holds, in the order they were added, for a viewer opened from a file's own
/// thread: the arrow keys go through the project's files, each listed once.
pub fn project_items(p: &ProjectState) -> Vec<Item> {
    let mut files: Vec<&FileRecord> = p.files().collect();
    files.sort_by_key(|f| (f.added, f.file.id));
    let mut out: Vec<Item> = Vec::new();
    for f in files {
        let by = party(p, f.file.added_by);
        push(
            &mut out,
            f.file.id,
            &f.file.name,
            &f.file.media_type,
            "File",
            PROJECT_FILES,
            &by,
        );
    }
    out
}

/// The files of a thread, each once and in the order they were added: its recordings, and the
/// files of evidence attached to its comments. A file that two entries share is listed once.
pub fn thread_items(task: &str, entries: &[Entry]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for entry in entries {
        let by = entry.who.name().to_owned();
        match &entry.what {
            What::Recording {
                file,
                name,
                media_type,
                ..
            } => push(&mut out, *file, name, media_type, "Recording", task, &by),
            What::Comment { evidence, .. } => {
                for ev in evidence {
                    if let Some(f) = &ev.file {
                        push(
                            &mut out,
                            f.id,
                            &f.name,
                            &f.media_type,
                            "Evidence",
                            task,
                            &by,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn push(
    out: &mut Vec<Item>,
    file: FileId,
    name: &str,
    media_type: &str,
    what: &'static str,
    task: &str,
    by: &str,
) {
    if out.iter().any(|i| i.file == file) {
        return;
    }
    out.push(Item {
        file,
        name: name.to_owned(),
        media_type: media_type.to_owned(),
        kind: kind(media_type),
        what,
        task: task.to_owned(),
        by: by.to_owned(),
    });
}

/// The viewer's place in a list of items: the one on show, and where the arrow keys go from it.
/// They stop at either end rather than wrap, so the position always reads true.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewing {
    items: Vec<Item>,
    at: usize,
}

impl Viewing {
    /// Opens the list on `file`. `None` when the list holds no such file, or is empty.
    pub fn open(items: Vec<Item>, file: FileId) -> Option<Self> {
        let at = items.iter().position(|i| i.file == file)?;
        Some(Self { items, at })
    }

    /// The item on show.
    pub fn current(&self) -> &Item {
        &self.items[self.at]
    }

    /// Where the item on show is in the list, from 1, and how many there are.
    pub fn position(&self) -> (usize, usize) {
        (self.at + 1, self.items.len())
    }

    /// Moves `by` items along the list: negative goes back. Returns whether it moved, which is
    /// false at either end.
    pub fn step(&mut self, by: isize) -> bool {
        let next = self.at as isize + by;
        if next < 0 || next >= self.items.len() as isize {
            return false;
        }
        self.at = next as usize;
        true
    }
}
