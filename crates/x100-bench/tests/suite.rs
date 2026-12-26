mod common;

use std::path::Path;

use x100_bench::suite::{Step, Suite};
use x100_bench::task::Task;

fn stage(to: &Path, last: &str) {
    let parts = Path::new(common::TASK).join("fake/parts");
    for part in ["books", "loans", "search", "history"] {
        x100_bench::team::copy_dir(&parts.join(part), to).unwrap();
        if part == last {
            return;
        }
    }
    panic!("no part {last}");
}

async fn score(suite: &Suite, app: &Path, browser: &Path) -> (usize, Vec<String>) {
    let outcomes = x100_bench::score::play(suite, app, browser).await.unwrap();
    let failed = outcomes
        .iter()
        .filter_map(|o| o.failed.as_ref().map(|why| format!("{}: {why}", o.name)))
        .collect::<Vec<_>>();
    (outcomes.len() - failed.len(), failed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_suite_scores_the_starting_state_and_each_reference_part_exactly() {
    let Some(browser) = common::skip() else {
        return;
    };
    let task = Task::read(Path::new(common::TASK)).unwrap();
    let suite = Suite::read(&task.suite).unwrap();
    assert_eq!(suite.scenarios.len(), 25);
    let dir = common::dir();

    let (passed, failed) = score(&suite, &task.start, &browser).await;
    assert_eq!(passed, 0, "the starting state passes nothing: {failed:#?}");
    for (part, expected) in [("books", 8), ("loans", 15), ("search", 21), ("history", 25)] {
        let app = dir.path().join(part);
        stage(&app, part);
        let (passed, failed) = score(&suite, &app, &browser).await;
        assert_eq!(passed, expected, "{part}: {failed:#?}");
    }

    let app = dir.path().join("hides");
    stage(&app, "history");
    let shelf = app.join("static/shelf.js");
    let text = std::fs::read_to_string(&shelf).unwrap();
    let hides = text
        .replace(
            "      if (!this.filters.every((keep) => keep(book))) continue;\n",
            "      const hidden = !this.filters.every((keep) => keep(book));\n",
        )
        .replace(
            "      list.appendChild(li);\n",
            "      if (hidden) li.style.display = \"none\";\n      list.appendChild(li);\n",
        );
    assert_ne!(hides, text);
    std::fs::write(&shelf, hides).unwrap();
    let (passed, failed) = score(&suite, &app, &browser).await;
    assert_eq!(passed, 25, "{failed:#?}");
}

async fn score_one(app_py: &str, scenario: &str, browser: &Path) -> (usize, Vec<String>) {
    let dir = common::dir();
    let suite_dir = dir.path().join("suite");
    std::fs::create_dir_all(suite_dir.join("scenarios")).unwrap();
    std::fs::write(suite_dir.join("suite.toml"), "start = \"python3 app.py\"\n").unwrap();
    std::fs::write(suite_dir.join("scenarios/01.toml"), scenario).unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("app.py"), app_py).unwrap();
    score(&Suite::read(&suite_dir).unwrap(), &app, browser).await
}

const SLOW_APP: &str = r#"
import json, os, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PAGE = b"""<!doctype html><form id="add"><input id="title"><button>Add</button></form>
<ul id="books"></ul>
<script>
document.getElementById("add").addEventListener("submit", async (event) => {
  event.preventDefault();
  const field = document.getElementById("title");
  const li = document.createElement("li");
  li.textContent = field.value;
  document.getElementById("books").appendChild(li);
  await fetch("/api/books", { method: "POST", body: JSON.stringify({ title: field.value }) });
  field.value = "";
});
</script>"""

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        time.sleep(1)
        self.send_response(201)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, *args):
        pass

ThreadingHTTPServer(("127.0.0.1", int(os.environ["PORT"])), Handler).serve_forever()
"#;

const SLOW_SCENARIO: &str = r##"
name = "Two books added one after the other"
steps = [
  { type = { into = "#title", text = "Dune" } },
  { click = "#add button" },
  { see = { in = "#books li", text = "Dune" } },
  { type = { into = "#title", text = "Emma" } },
  { click = "#add button" },
  { see = { in = "#books li", text = "Emma" } },
]
"##;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_waits_for_the_page_to_finish_the_last_before_it_acts() {
    let Some(browser) = common::skip() else {
        return;
    };
    let (passed, failed) = score_one(SLOW_APP, SLOW_SCENARIO, &browser).await;
    assert_eq!(passed, 1, "{failed:#?}");
}

const DROPS_ITS_SCRIPT: &str = r#"
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PAGE = b"""<!doctype html><ul id="books"></ul><script src="/shelf.js"></script>"""

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/shelf.js":
            self.close_connection = True
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *args):
        pass

ThreadingHTTPServer(("127.0.0.1", int(os.environ["PORT"])), Handler).serve_forever()
"#;

const A_SHELF: &str = r##"
name = "A book on the shelf"
steps = [{ see = { in = "#books li", text = "Dune" } }]
"##;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_scenario_names_the_requests_the_browser_lost_and_why() {
    let Some(browser) = common::skip() else {
        return;
    };
    let (passed, failed) = score_one(DROPS_ITS_SCRIPT, A_SHELF, &browser).await;
    assert_eq!(passed, 0);
    assert!(
        failed[0].contains("the browser lost: Script net::ERR_EMPTY_RESPONSE"),
        "{failed:#?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evals_at_once_share_nothing_and_each_scores_exactly() {
    let Some(browser) = common::skip() else {
        return;
    };
    let task = Task::read(Path::new(common::TASK)).unwrap();
    let suite = Suite::read(&task.suite).unwrap();
    let dir = common::dir();
    let app = dir.path().join("history");
    stage(&app, "history");
    let scores = futures::future::join_all((0..3).map(|_| score(&suite, &app, &browser))).await;
    for (passed, failed) in scores {
        assert_eq!(passed, 25, "{failed:#?}");
    }
}

fn tokens(selector: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in selector.split([' ', '>']).filter(|p| !p.is_empty()) {
        let bare = part.split(':').next().unwrap();
        let mut at = 0;
        let marks: Vec<usize> = bare
            .char_indices()
            .filter(|(_, c)| *c == '#' || *c == '.')
            .map(|(i, _)| i)
            .chain([bare.len()])
            .collect();
        for end in marks {
            if end > at {
                out.push(bare[at..end].to_owned());
            }
            at = end;
        }
    }
    out
}

#[test]
fn the_suite_asks_nothing_the_brief_does_not_say() {
    let task = Task::read(Path::new(common::TASK)).unwrap();
    let suite = Suite::read(&task.suite).unwrap();
    let brief = &task.brief;
    let named: Vec<&str> = brief.split('`').skip(1).step_by(2).collect();
    let names = |token: &str| {
        let edge =
            |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_');
        named.iter().any(|n| {
            n.match_indices(token).any(|(at, _)| {
                edge(n[at + token.len()..].chars().next())
                    && (token.starts_with(['#', '.']) || edge(n[..at].chars().last()))
            })
        })
    };
    let mut ids_by_number = false;
    for scenario in &suite.scenarios {
        let at = |what: &str| format!("{}: {what}", scenario.name);
        for step in &scenario.steps {
            let selectors: Vec<&str> = match step {
                Step::Type { into, .. } => vec![into],
                Step::Click(s) | Step::Filled(s) => vec![s],
                Step::See { within, .. } => vec![within],
                Step::Count { of, .. } => vec![of],
                Step::Reload => vec![],
                Step::Request(r) => {
                    let path: Vec<String> = r
                        .path
                        .split('/')
                        .map(|seg| {
                            if !seg.is_empty() && seg.chars().all(|c| c.is_ascii_digit()) {
                                ids_by_number = true;
                                "<id>".to_owned()
                            } else {
                                seg.to_owned()
                            }
                        })
                        .collect();
                    let call = format!("{} {}", r.method, path.join("/"));
                    assert!(named.contains(&call.as_str()), "{}", at(&call));
                    assert!(brief.contains(&r.status.to_string()), "{}", at(&r.path));
                    let fields = r
                        .body
                        .iter()
                        .flat_map(|b| b.as_object().into_iter().flat_map(|o| o.keys()))
                        .chain(r.json_has.iter().flat_map(|o| o.keys()))
                        .chain(r.json_keys.iter());
                    for field in fields {
                        let quoted = format!("\"{field}\"");
                        assert!(brief.contains(&quoted), "{}", at(field));
                    }
                    vec![]
                }
            };
            for selector in selectors {
                for token in tokens(selector) {
                    assert!(names(&token), "{}", at(&format!("{selector}: {token}")));
                }
                if selector.contains(":nth-child") {
                    let list = selector.split(' ').next().unwrap();
                    let line = brief
                        .split("\n- ")
                        .find(|l| l.contains(&format!("`{list}`")))
                        .unwrap_or_else(|| panic!("{}", at(list)));
                    assert!(line.contains("nothing else"), "{}", at(selector));
                }
            }
        }
    }
    assert!(ids_by_number);
    let words = brief.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("`id` is a whole number: the first book added is 1, the next 2"),
        "the brief says how books are numbered"
    );
}
