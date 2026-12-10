mod common;

use common::*;
use x100_client::{Client, ClientError, Options};
use x100_core::id::{ProjectId, TaskId};
use x100_core::project::SettingChange;
use x100_core::spec::{SpecLink, SpecList};
use x100_proto::*;

const PRODUCT: &str =
    "# Product\n\n## Signup\nA form that takes an email.\n\n## PRD-12: Billing\nBy card.\n";

struct Opened {
    env: Env,
    stop: x100d::Stop,
    task: tokio::task::JoinHandle<x100d::Ended>,
    client: Client,
    project: ProjectId,
    dir: std::path::PathBuf,
}

async fn open() -> Opened {
    let env = Env::new();
    let dir = std::path::PathBuf::from(env.project_dir("specs"));
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    commit_files(
        &dir,
        &[
            ("specs/product.md", PRODUCT),
            ("docs/notes.md", "# Notes\n## Not a spec\n"),
        ],
        "The specs",
    );
    std::os::unix::fs::symlink("../docs/notes.md", dir.join("specs/notes.md")).unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "A link in the spec folder"]);
    git(&dir, &["checkout", "-qb", "side"]);
    commit_files(
        &dir,
        &[
            (
                "specs/product.md",
                &format!("{PRODUCT}\n## Branch only\nNot on main.\n"),
            ),
            ("specs/side.md", "# Side\n"),
        ],
        "A branch's edit",
    );
    git(&dir, &["checkout", "-q", "main"]);

    let daemon = x100d::Daemon::start(env.config())
        .await
        .expect("the daemon starts");
    let stop = daemon.stop_handle();
    let task = tokio::spawn(daemon.run());
    let mut o = Options::new(env.socket(), "test");
    o.startup_timeout = WAIT;
    let client = Client::connect(o).await.unwrap();
    uncontained_if_no_sandbox(&client).await;
    let project = create_project(&client, &env, "specs").await;
    Opened {
        env,
        stop,
        task,
        client,
        project,
        dir,
    }
}

impl Opened {
    async fn list(&self) -> Result<SpecList, ClientError> {
        self.client
            .request(ListSpecs {
                project: self.project,
            })
            .await
    }

    async fn raise(&self, title: &str, specs: &[&str]) -> TaskId {
        let made = self
            .client
            .request(CreateTasks {
                project: self.project,
                items: vec![serde_json::json!({
                    "title": title,
                    "request_id": title,
                    "assignee": "builder",
                    "specs": specs,
                })],
            })
            .await
            .unwrap();
        match &made[0] {
            TaskEditResult::Applied(t) => t.task,
            other => panic!("the task is not made: {other:?}"),
        }
    }

    async fn set(&self, change: SettingChange) {
        self.client
            .request(ChangeProjectSetting {
                project: self.project,
                change,
            })
            .await
            .expect("the setting is taken");
    }

    async fn finish(self) {
        drop(self.env);
        self.stop.now();
        self.task.await.unwrap();
    }
}

fn tasks_under(list: &SpecList, path: &str, anchor: &str) -> Option<Vec<TaskId>> {
    list.files
        .iter()
        .find(|f| f.path == path)?
        .headings
        .iter()
        .find(|h| h.anchor == anchor)
        .map(|h| h.tasks.clone())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_list_is_mains_spec_files_and_headings_with_the_tasks_that_link_them() {
    let o = open().await;
    let task = o
        .raise(
            "Signup and billing",
            &["specs/product.md#signup", "specs/product.md#prd-12"],
        )
        .await;
    let refused = o
        .client
        .request(CreateTasks {
            project: o.project,
            items: vec![serde_json::json!({
                "title": "Only on a branch",
                "request_id": "branch",
                "assignee": "builder",
                "specs": ["specs/product.md#branch-only"],
            })],
        })
        .await
        .unwrap();
    assert!(
        matches!(&refused[0], TaskEditResult::Refused { reason, .. } if reason.contains("#signup")),
        "a heading main does not have is refused, naming main's: {refused:?}"
    );

    let list = o.list().await.unwrap();
    let main = git(&o.dir, &["rev-parse", "main"]);
    assert_eq!(
        list.commit.as_ref().map(|c| c.0.as_str()),
        Some(main.as_str())
    );
    assert_eq!(
        list.files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        ["specs/product.md"],
        "docs/ is not the spec folder, specs/side.md is only on a branch and specs/notes.md is a symlink"
    );
    let product = &list.files[0];
    assert_eq!(
        product
            .headings
            .iter()
            .map(|h| (h.level, h.text.as_str(), h.anchor.as_str()))
            .collect::<Vec<_>>(),
        [
            (1, "Product", "product"),
            (2, "Signup", "signup"),
            (2, "PRD-12: Billing", "prd-12-billing"),
        ]
    );
    assert_eq!(
        tasks_under(&list, "specs/product.md", "signup"),
        Some(vec![task])
    );
    assert_eq!(
        tasks_under(&list, "specs/product.md", "prd-12-billing"),
        Some(vec![task])
    );
    assert_eq!(
        tasks_under(&list, "specs/product.md", "product"),
        Some(vec![])
    );
    assert!(list.missing.is_empty(), "{:?}", list.missing);

    let read = o
        .client
        .request(ReadSpec {
            project: o.project,
            path: "specs/product.md".into(),
        })
        .await
        .unwrap();
    assert_eq!(read.text, PRODUCT);
    assert_eq!(read.commit.0, main);
    let side = o
        .client
        .request(ReadSpec {
            project: o.project,
            path: "specs/side.md".into(),
        })
        .await;
    assert!(
        matches!(&side, Err(ClientError::Rpc(e)) if e.code == ErrorCode::NotFound),
        "{side:?}"
    );

    commit_files(
        &o.dir,
        &[(
            "specs/product.md",
            "# Product\n\n## PRD-12: Billing by card or invoice\nBy card.\n",
        )],
        "Reworded",
    );
    let list = o.list().await.unwrap();
    assert_eq!(
        tasks_under(
            &list,
            "specs/product.md",
            "prd-12-billing-by-card-or-invoice"
        ),
        Some(vec![task]),
        "the code anchor follows the reworded heading"
    );
    assert_eq!(
        list.missing
            .iter()
            .map(|m| (m.task, m.link.clone()))
            .collect::<Vec<_>>(),
        [(task, SpecLink::parse("specs/product.md#signup").unwrap())],
        "a heading that went is shown as missing"
    );
    let cancelled = o
        .client
        .request(UpdateTasks {
            project: o.project,
            items: vec![serde_json::json!({
                "task": task,
                "state": "cancel",
                "reason": "Dropped for now",
            })],
        })
        .await
        .unwrap();
    assert!(
        matches!(&cancelled[0], TaskEditResult::Applied(_)),
        "{cancelled:?}"
    );
    let list = o.list().await.unwrap();
    assert!(
        list.missing.is_empty(),
        "a cancelled task's links are not listed as missing: {:?}",
        list.missing
    );
    o.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_specs_off_the_list_is_refused_the_files_are_untouched_and_on_shows_them_again() {
    let o = open().await;
    o.raise("Signup", &["specs/product.md#signup"]).await;
    let before = std::fs::read(o.dir.join("specs/product.md")).unwrap();
    let shown = o.list().await.unwrap();

    o.set(SettingChange::Specs(false)).await;
    until(&o.client, o.project, "the project shows specs off", |p| {
        (!p.project()?.settings.specs).then_some(())
    })
    .await;
    let refused = o.list().await;
    assert!(
        matches!(&refused, Err(ClientError::Rpc(e)) if e.code == ErrorCode::WrongState
            && e.message.contains("specs are off")),
        "{refused:?}"
    );
    let raised_without = o.raise("No link needed", &[]).await;
    assert_eq!(
        std::fs::read(o.dir.join("specs/product.md")).unwrap(),
        before,
        "turning specs off leaves the file's bytes as they were"
    );
    assert_eq!(git(&o.dir, &["status", "--porcelain", "specs"]), "");

    o.set(SettingChange::Specs(true)).await;
    until(&o.client, o.project, "the project shows specs on", |p| {
        p.project()?.settings.specs.then_some(())
    })
    .await;
    assert_eq!(o.list().await.unwrap(), shown);
    let s = caught_up(&o.client, o.project).await;
    assert!(
        s.task(raised_without)
            .is_some_and(|t| t.task.specs.is_empty())
    );
    o.finish().await;
}
