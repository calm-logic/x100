use std::path::{Path, PathBuf};

use gpui::VisualTestContext;
use x100_app::web::PageHelper;
use x100_preview::Command;

use super::{program, pump_until};

pub const WINDOW: u64 = 4242;

pub struct FakeHelper {
    folder: PathBuf,
    program: PathBuf,
}

impl FakeHelper {
    pub fn new(dir: &Path) -> Self {
        let folder = dir.join("helpers");
        std::fs::create_dir_all(&folder).unwrap();
        let program = dir.join("helper.sh");
        let script = r#"#!/bin/sh
n=0
until mkdir "DIR/$n" 2>/dev/null; do n=$((n+1)); done
log="DIR/$n/heard"
echo "args $*" >> "$log"
placed=
page() { echo "{\"event\":\"page\",\"url\":\"$1\",\"title\":\"$2\",\"can_go_back\":$3,\"loading\":false}"; }
while IFS= read -r line; do
  echo "$line" >> "$log"
  case "$line" in
    *'"do":"load"'*)
      url=${line#*'"url":"'}; url=${url%%'"'*}
      case "$url" in
        */start/) page "${url}about" About true ;;
        *) page "$url" "Page ${url##*/}" false ;;
      esac
      case "$url" in
        */asks) echo "{\"event\":\"open\",\"url\":\"$url/next\"}" ;;
        */refuses) echo '{"event":"refused","what":"download"}' ;;
        */dies) echo eof >> "$log"; exit 1 ;;
      esac ;;
    *'"do":"back"'*) page "$url" Home false ;;
    *'"do":"place"'*) [ -z "$placed" ] && placed=1 && echo '{"event":"focused"}' ;;
  esac
done
echo eof >> "$log"
"#;
        let script = script.replace("DIR", &folder.display().to_string());
        program::write_program(&program, &script);
        Self { folder, program }
    }

    pub fn global(&self) -> PageHelper {
        PageHelper {
            program: self.program.clone(),
            window: Some(WINDOW),
        }
    }

    fn lines(&self, n: usize) -> Vec<String> {
        let log = self.folder.join(n.to_string()).join("heard");
        let text = std::fs::read_to_string(log).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    pub fn started(&self) -> usize {
        std::fs::read_dir(&self.folder).unwrap().count()
    }

    pub fn args(&self, n: usize) -> String {
        self.lines(n).first().cloned().unwrap_or_default()
    }

    pub fn has_ended(&self, n: usize) -> bool {
        self.lines(n).last().is_some_and(|l| l == "eof")
    }

    pub fn commands(&self, n: usize) -> Vec<Command> {
        let lines = self.lines(n).into_iter().skip(1);
        lines
            .take_while(|l| l != "eof")
            .map(|l| serde_json::from_str(&l).unwrap_or_else(|e| panic!("{l:?}: {e}")))
            .collect()
    }

    pub fn wait_for(&self, vcx: &mut VisualTestContext, n: usize, what: &str, want: &[Command]) {
        let until = std::time::Instant::now() + super::WAIT;
        while self.commands(n) != want {
            super::pump(vcx);
            assert!(
                std::time::Instant::now() < until,
                "{what}: helper {n} heard {:?}, not {want:?}",
                self.commands(n)
            );
        }
    }

    pub fn wait_for_last(&self, vcx: &mut VisualTestContext, n: usize, what: &str, want: Command) {
        pump_until(vcx, what, |_| self.commands(n).last() == Some(&want));
    }
}
