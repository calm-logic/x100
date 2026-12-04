//! The previous creation format can be migrated and reopened by this build.

#[path = "../../x100-sandbox/tests/common/available.rs"]
mod available;
mod common;

use rusqlite::Connection;
use std::process::Command;
use x100_core::event::{DaemonEvent, ProjectEvent};
use x100_core::id::ProjectId;
use x100_core::party::Actor;
use x100_core::project::Identity;
use x100_core::testing::fernleaf;
use x100_store::{ProjectStore, database_path, open_daemon_log, project_dir};

#[test]
fn the_candidate_folds_the_migrated_name_directory_and_marker() {
    let Some(python) = available::installed("python3") else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let id = ProjectId::from_u128(1);
    let unconfigured = ProjectId::from_u128(2);
    let (_, clock) = common::clock();
    let dir = project_dir(temp.path(), id);
    let identity = Identity {
        name: "Garden".into(),
        intent: "Grow herbs".into(),
    };
    let log = open_daemon_log(temp.path(), clock.clone()).unwrap();
    for project in [id, unconfigured] {
        log.append(Actor::Builder, DaemonEvent::ProjectAdded { project })
            .unwrap();
    }
    drop(log);
    {
        let store = ProjectStore::open(&dir, clock.clone()).unwrap();
        store
            .log
            .append_all(vec![
                (Actor::Builder, fernleaf().log[0].event.clone()),
                (
                    Actor::Builder,
                    ProjectEvent::CodeDirSet {
                        dir: "/example/garden".into(),
                    },
                ),
                (Actor::Builder, ProjectEvent::Renamed(identity.clone())),
                (
                    Actor::Daemon,
                    ProjectEvent::Removed {
                        migration: "example".into(),
                        what: "marker".into(),
                    },
                ),
            ])
            .unwrap();
    }
    let db = Connection::open(database_path(&dir)).unwrap();
    db.execute(
        "UPDATE events SET event=json_remove(event,'$.created.name') WHERE seq=1",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE events SET event=json_object('set_up',json_extract(event,'$.renamed')) WHERE seq=3",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE events SET event=json_quote('project_initialized') WHERE seq=4",
        [],
    )
    .unwrap();
    drop(db);
    let unconfigured_dir = project_dir(temp.path(), unconfigured);
    {
        let store = ProjectStore::open(&unconfigured_dir, clock.clone()).unwrap();
        store
            .log
            .append(Actor::Builder, fernleaf().log[0].event.clone())
            .unwrap();
    }
    Connection::open(database_path(&unconfigured_dir))
        .unwrap()
        .execute(
            "UPDATE events SET event=json_remove(event,'$.created.name') WHERE seq=1",
            [],
        )
        .unwrap();

    let run = Command::new(python)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/migrate-project-creation.py"
        ))
        .arg(temp.path())
        .arg(env!("CARGO_BIN_EXE_x100-fold-check"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let warnings = String::from_utf8(run.stderr).unwrap();
    assert!(
        warnings.contains(&format!(
            "{} has no CodeDirSet",
            database_path(&unconfigured_dir).display()
        )),
        "{warnings}"
    );
    assert!(!warnings.contains(&database_path(&dir).display().to_string()));
    let store = ProjectStore::open(&dir, clock.clone()).unwrap();
    let state = store.log.state();
    let project = state.project().unwrap();
    assert_eq!(project.identity, identity);
    assert_eq!(
        project.code_dir.as_deref(),
        Some(std::path::Path::new("/example/garden"))
    );
    assert_eq!(state.seq().unwrap().0, 4);
    assert!(dir.join("store.sqlite.pre-project-creation").is_file());
    let unconfigured = ProjectStore::open(&unconfigured_dir, clock).unwrap();
    let state = unconfigured.log.state();
    assert!(state.project().unwrap().code_dir.is_none());
}
