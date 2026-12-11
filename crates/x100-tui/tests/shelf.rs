mod common;

use common::*;
use x100_core::id::ProjectId;
use x100_proto::CreateProject;

const SCRIPT: &str = r##"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
repeat = true
steps = [
  { call = { post = { to = "lead", text = "ok", attachments = [] } } },
]
"##;

struct Shelf {
    run: Run,
    project: ProjectId,
}

fn shelf() -> Shelf {
    let run = Run::scripted(SCRIPT, &[]);
    let dir = run.daemon.dir.path().join("shelf");
    std::fs::create_dir_all(&dir).expect("the project's folder");
    let client = run.client.clone();
    let project = run.rt.block_on(async {
        let project = client
            .request(CreateProject {
                source: x100_proto::ProjectSource::Local {
                    path: dir.to_string_lossy().into_owned(),
                },
                settings: None,
            })
            .await
            .expect("the project is created")
            .project;
        client
            .wait_for(WAIT, |s| s.projects.get(&project)?.project().map(|_| ()))
            .await
            .expect("the client holds it");
        project
    });
    run.settle(project);
    Shelf { run, project }
}

#[test]
fn cli_lists_reads_and_writes_skills_with_base_revision() {
    let s = shelf();
    let run_cli = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_x100"))
            .arg("--socket")
            .arg(s.run.daemon.socket())
            .args(args)
            .output()
            .expect("x100 runs")
    };
    let list = run_cli(&["skills"]);
    assert!(list.status.success(), "{list:?}");
    let listed = String::from_utf8(list.stdout).unwrap();
    for name in [
        "brand-kit",
        "brand-voice",
        "build-and-verify",
        "design",
        "executive-summary",
    ] {
        assert!(listed.contains(name), "missing {name} in:\n{listed}");
    }

    let read = run_cli(&["skills", "read", "design"]);
    assert!(read.status.success(), "{read:?}");
    let body = String::from_utf8(read.stdout).unwrap();
    assert!(body.contains("name: design"), "{body}");

    let project_arg = s.project.to_string();
    let override_body = "---\nname: design\ndescription: Custom design.\n---\n\nCustom rules.\n";
    let write = run_cli(&[
        "skills",
        "write",
        "design",
        "--scope",
        "project",
        "--project",
        &project_arg,
        "--",
        override_body,
    ]);
    assert!(write.status.success(), "{write:?}");
    let out = String::from_utf8(write.stdout).unwrap();
    let rev = out.trim().split('\t').nth(2).unwrap().to_owned();

    let proj_list = run_cli(&["skills", "--project", &project_arg]);
    assert!(proj_list.status.success(), "{proj_list:?}");
    let proj_listed = String::from_utf8(proj_list.stdout).unwrap();
    assert!(proj_listed.contains("shadows:library"), "{proj_listed}");

    let conflict = run_cli(&[
        "skills",
        "write",
        "design",
        "--scope",
        "project",
        "--project",
        &project_arg,
        "--",
        "---\nname: design\ndescription: Stale.\n---\n\nStale.\n",
    ]);
    assert!(!conflict.status.success(), "missing --base must fail");

    let updated = run_cli(&[
        "skills",
        "write",
        "design",
        "--scope",
        "project",
        "--project",
        &project_arg,
        "--base",
        &rev,
        "--",
        "---\nname: design\ndescription: Custom v3.\n---\n\nUpdated rules.\n",
    ]);
    assert!(updated.status.success(), "{updated:?}");
    let read_back = run_cli(&["skills", "read", "design", "--project", &project_arg]);
    assert!(read_back.status.success());
    assert!(
        String::from_utf8(read_back.stdout)
            .unwrap()
            .contains("Updated rules.")
    );
}
