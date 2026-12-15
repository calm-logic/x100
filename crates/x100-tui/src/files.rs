use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use x100_client::ClientError;
use x100_client::file_links::{bare, refusal};
use x100_client::table::{Table, parse};
use x100_core::id::ProjectId;
use x100_core::repo_file::FileKind;
use x100_proto::{FileFrom, FindPaths, FoundPath, FoundPaths, PathContent, ReadPath};

use crate::app::{App, Tab};
use crate::msg::Msg;
use crate::page::{ACCENT, Page, Target, wrap};

pub const LINK: Style = ACCENT.add_modifier(Modifier::UNDERLINED);

type Asked = (FileFrom, String);

#[derive(Debug, Default)]
pub struct Found {
    known: HashMap<Asked, Option<FoundPath>>,
    flying: HashSet<Asked>,
    wanted: RefCell<HashSet<Asked>>,
}

impl Found {
    pub fn link(&self, from: FileFrom, path: &str) -> Option<FoundPath> {
        let asked = (from, path.to_owned());
        if let Some(found) = self.known.get(&asked) {
            return found.clone();
        }
        if !self.flying.contains(&asked) {
            self.wanted.borrow_mut().insert(asked);
        }
        None
    }

    pub fn forget_missing(&mut self) {
        self.known.retain(|_, found| found.is_some());
    }

    fn take(&mut self) -> HashMap<FileFrom, Vec<String>> {
        let mut by: HashMap<FileFrom, Vec<String>> = HashMap::new();
        for asked in self.wanted.get_mut().drain() {
            self.flying.insert(asked.clone());
            by.entry(asked.0).or_default().push(asked.1);
        }
        by
    }

    fn learn(&mut self, from: FileFrom, paths: Vec<String>, found: Option<FoundPaths>) {
        let mut answers = found.map(|f| f.found).unwrap_or_default().into_iter();
        for path in paths {
            let asked = (from, path);
            self.flying.remove(&asked);
            self.known.insert(asked, answers.next().flatten());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAt {
    pub found: FoundPath,
    pub line: Option<u32>,
}

pub struct FileUi {
    pub tab: Tab,
    pub at: FileAt,
    pub read: Option<Result<PathContent, String>>,
    pub table: Option<Result<Table, String>>,
    next: u64,
    back: (Option<usize>, Option<usize>),
}

impl FileUi {
    pub fn more(&self) -> bool {
        matches!(&self.read, Some(Ok(c)) if c.cut && c.kind.paged())
    }
}

pub fn paragraph(
    page: &mut Page,
    files: &Found,
    from: FileFrom,
    body: &str,
    indent: &str,
    width: usize,
) {
    for text in wrap(body, width.saturating_sub(indent.chars().count()).max(8)) {
        let links: Vec<(Range<usize>, FileAt)> = bare(&text)
            .into_iter()
            .filter_map(|(r, l)| {
                let found = files.link(from, &l.path)?;
                Some((
                    r,
                    FileAt {
                        found,
                        line: l.line,
                    },
                ))
            })
            .collect();
        let Some((_, first)) = links.first() else {
            page.text(format!("{indent}{text}"));
            continue;
        };
        let mut parts = vec![Span::raw(indent.to_owned())];
        let mut at = 0;
        for (r, _) in &links {
            parts.push(Span::raw(text[at..r.start].to_owned()));
            parts.push(Span::styled(text[r.clone()].to_owned(), LINK));
            at = r.end;
        }
        parts.push(Span::raw(text[at..].to_owned()));
        page.row(Line::from(parts), Target::File(first.clone()));
        for (r, file) in links.iter().skip(1) {
            let line = Line::from(vec![
                Span::raw(format!("{indent}  ↳ ")),
                Span::styled(text[r.clone()].to_owned(), LINK),
            ]);
            page.row(line, Target::File(file.clone()));
        }
    }
}

fn opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    }
}

impl App {
    pub(crate) fn ask_files(&mut self) {
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let project = ui.id;
        for (from, paths) in ui.files.take() {
            let (client, tx) = (self.client.clone(), self.tx.clone());
            self.handle.spawn(async move {
                let found = client
                    .request(FindPaths {
                        project,
                        from,
                        paths: paths.clone(),
                    })
                    .await
                    .ok();
                let _ = tx.send(Msg::FilesFound {
                    project,
                    from,
                    paths,
                    found,
                });
            });
        }
    }

    pub(crate) fn files_found(
        &mut self,
        project: ProjectId,
        from: FileFrom,
        paths: Vec<String>,
        found: Option<FoundPaths>,
    ) {
        if let Some(ui) = self.project_ui_mut().filter(|ui| ui.id == project) {
            ui.files.learn(from, paths, found);
        }
    }

    pub(crate) fn open_file(&mut self, at: FileAt) {
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let tab = ui.tab;
        let back = (ui.sel.remove(&tab), ui.off.remove(&tab));
        ui.held.remove(&tab);
        let (project, found) = (ui.id, at.found.clone());
        ui.file = Some(FileUi {
            tab,
            at,
            read: None,
            table: None,
            next: 0,
            back,
        });
        self.read_file(project, found, 0);
    }

    fn read_file(&self, project: ProjectId, found: FoundPath, offset: u64) {
        let (client, tx) = (self.client.clone(), self.tx.clone());
        self.handle.spawn(async move {
            let result = client
                .request(ReadPath {
                    project,
                    path: found.path.clone(),
                    from: found.from,
                    offset,
                })
                .await;
            let _ = tx.send(Msg::FileRead {
                project,
                found,
                offset,
                result,
            });
        });
    }

    pub(crate) fn file_read(
        &mut self,
        project: ProjectId,
        found: FoundPath,
        offset: u64,
        result: Result<PathContent, ClientError>,
    ) {
        let Some(ui) = self.project_ui_mut().filter(|ui| ui.id == project) else {
            return;
        };
        let tab = ui.tab;
        let Some(file) = ui.file.as_mut().filter(|f| f.at.found == found) else {
            return;
        };
        if offset != file.next {
            return;
        }
        let content = match result {
            Ok(content) => content,
            Err(e) => {
                file.read = Some(Err(refusal(&e)));
                return;
            }
        };
        file.next = content.offset + content.data.0.len() as u64;
        let tab_separated = content.kind == FileKind::Tsv;
        if matches!(content.kind, FileKind::Csv | FileKind::Tsv) {
            let page = parse(&content.data.0, tab_separated, offset == 0);
            file.table = match (file.table.take(), page) {
                (Some(Ok(mut table)), Ok(more)) => {
                    table.extend(more);
                    Some(Ok(table))
                }
                (_, page) => Some(page),
            };
        }
        match &mut file.read {
            Some(Ok(was)) if offset > 0 => {
                was.data.0.extend_from_slice(&content.data.0);
                was.cut = content.cut;
            }
            _ => {
                let line = file.at.line.map_or(0, |l| l.saturating_sub(1) as usize);
                file.read = Some(Ok(content));
                ui.sel.insert(tab, line);
            }
        }
    }

    pub(crate) fn key_file(&mut self, key: KeyEvent) -> bool {
        let Some(ui) = self.project_ui() else {
            return false;
        };
        let Some(file) = ui.shown_file() else {
            return false;
        };
        let (project, found, next, more) = (ui.id, file.at.found.clone(), file.next, file.more());
        match key.code {
            KeyCode::Esc => self.close_file(),
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => {
                self.navigate(key);
            }
            KeyCode::Enter if more && self.selected() == Some(Target::FileMore) => {
                self.read_file(project, found, next)
            }
            KeyCode::Char('o') => self.open_with_system(),
            KeyCode::Char('y') => self.copy_path(found.path),
            _ => {}
        }
        true
    }

    fn close_file(&mut self) {
        let Some(ui) = self.project_ui_mut() else {
            return;
        };
        let Some(file) = ui.file.take() else {
            return;
        };
        ui.held.remove(&file.tab);
        ui.sel.remove(&file.tab);
        ui.off.remove(&file.tab);
        if let Some(sel) = file.back.0 {
            ui.sel.insert(file.tab, sel);
        }
        if let Some(off) = file.back.1 {
            ui.off.insert(file.tab, off);
        }
    }

    fn copy_path(&mut self, path: String) {
        if !crate::clipboard::available(std::env::var("TERM").ok().as_deref()) {
            return self.fail("This terminal takes no clipboard copy");
        }
        self.copies.push(path);
        self.info("Copied the path");
    }

    fn open_with_system(&mut self) {
        let absolute = self
            .project_ui()
            .and_then(|ui| ui.shown_file())
            .and_then(|f| f.read.as_ref()?.as_ref().ok())
            .map(|c| c.absolute.clone());
        let Some(absolute) = absolute else {
            return self.fail("The file was not read, so there is nothing to open");
        };
        let started = std::process::Command::new(opener())
            .arg(&absolute)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match started {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                self.info(format!("Opened {absolute} with the system's app"));
            }
            Err(e) => self.fail(format!("{} did not start: {e}", opener())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_asked_about_once_and_only_one_that_was_found_is_a_link() {
        let mut found = Found::default();
        let from = FileFrom::Main;
        assert_eq!(found.link(from, "src/main.rs"), None);
        assert_eq!(found.link(from, "src/gone.rs"), None);
        let asked = found.take();
        let mut paths = asked[&from].clone();
        paths.sort();
        assert_eq!(paths, ["src/gone.rs", "src/main.rs"]);
        assert_eq!(found.link(from, "src/main.rs"), None);
        assert!(
            found.take().is_empty(),
            "a path in flight is not asked again"
        );
        let main = FoundPath {
            path: "src/main.rs".into(),
            from,
        };
        let answers = paths
            .iter()
            .map(|p| (p == "src/main.rs").then(|| main.clone()))
            .collect();
        found.learn(from, paths, Some(FoundPaths { found: answers }));
        assert_eq!(found.link(from, "src/main.rs"), Some(main.clone()));
        assert_eq!(found.link(from, "src/gone.rs"), None);
        assert!(found.take().is_empty());
        found.forget_missing();
        assert_eq!(found.link(from, "src/main.rs"), Some(main.clone()));
        assert_eq!(found.link(from, "src/gone.rs"), None);
        assert_eq!(
            found.take()[&from],
            ["src/gone.rs"],
            "a miss is asked again"
        );
        found.learn(
            from,
            vec!["src/gone.rs".into()],
            Some(FoundPaths { found: vec![None] }),
        );

        let mut page = Page::new();
        paragraph(
            &mut page,
            &found,
            from,
            "See src/main.rs:3 and src/gone.rs, then src/main.rs again.",
            "  ",
            80,
        );
        let targets: Vec<&Target> = page.targets().into_iter().map(|(_, t)| t).collect();
        let at = |line| {
            Target::File(FileAt {
                found: main.clone(),
                line,
            })
        };
        assert_eq!(targets, [&at(Some(3)), &at(None)]);
        let underlined: Vec<&str> = page.items[0]
            .line
            .spans
            .iter()
            .filter(|s| s.style == LINK)
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(underlined, ["src/main.rs:3", "src/main.rs"]);
    }
}
