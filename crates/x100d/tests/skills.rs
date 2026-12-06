mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{DaemonProc, Env, WAIT, create_project};
use x100_client::Client;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::{AgentId, DriverId, MessageId, ProjectId};
use x100_core::message::Route;
use x100_core::skill::{SkillName, SkillOrigin, SkillScope};
use x100_proto::{LogId, LogPage, Page, ReadLog, ReadStartPack, StopDriver};
use x100_skills::SKILLS_LIMIT;

const SCRIPT: &str = r#"
[harness]
name = "fake-anthropic"

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "LOAD_BRAND_KIT" }
repeat = true
steps = [
  { call = { load_skill = { name = "brand-kit" } }, save = "skill" },
  { call = { message = { to = "builder", body = "loaded: {{skill}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "LOAD_ORCH_PLAN" }
repeat = true
steps = [
  { call = { load_skill = { name = "orchestrate-plan" } }, save = "skill" },
  { call = { message = { to = "builder", body = "loaded: {{skill}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "LOAD_ORCH" }
repeat = true
steps = [
  { call = { load_skill = { name = "orchestrate" } }, save = "skill" },
  { call = { message = { to = "builder", body = "loaded: {{skill}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "LOAD_DEPLOY" }
repeat = true
steps = [
  { call = { load_skill = { name = "deploy" } }, save = "skill" },
  { call = { message = { to = "builder", body = "loaded: {{skill}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "LOAD_DESIGN" }
repeat = true
steps = [
  { call = { load_skill = { name = "design" } }, save = "skill" },
  { call = { message = { to = "builder", body = "loaded: {{skill}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "STEP-FINDTHREAD" }
repeat = true
steps = [
  { call = { thread = { query = "orange tractor", thread_kind = "lead" } }, save = "f" },
  { call = { message = { to = "builder", body = "thread: {{f}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "STEP-SEARCHLOG" }
repeat = true
steps = [
  { call = { search_log = { query = "wheelbarrow" } }, save = "f" },
  { call = { message = { to = "builder", body = "search: {{f}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "STEP-SEARCHMISS" }
repeat = true
steps = [
  { call = { search_log = { query = "orange tractor" } }, save = "f" },
  { call = { message = { to = "builder", body = "search: {{f}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "STEP-READLOG" }
repeat = true
steps = [
  { call = { read_log = { from = 1, to = 1000 } }, save = "f" },
  { call = { message = { to = "builder", body = "read: {{f}}", attachments = [] } } },
]

[[turn]]
when = { input_contains = "PING" }
repeat = true
steps = [
  { call = { message = { to = "builder", body = "pong", attachments = [] } } },
]

[[turn]]
repeat = true
steps = [
  { call = { message = { to = "builder", body = "heard", attachments = [] } } },
]
"#;

struct Rig {
    env: Env,
    _daemon: DaemonProc,
    client: Client,
    project: ProjectId,
    ceo: AgentId,
}

async fn rig(name: &str) -> Rig {
    rig_with_helper(name, None).await
}

async fn rig_with_helper(name: &str, helper: Option<&str>) -> Rig {
    let env = Env::new();
    std::fs::write(env.scripts.join("fake.toml"), SCRIPT).unwrap();
    let daemon = match helper {
        None => env.spawn(),
        Some(path) => DaemonProc::spawn_adding(
            env.daemon_args(std::path::Path::new(env!(
                "CARGO_BIN_EXE_x100d-fake-harness"
            ))),
            &[(x100d::ORCHESTRATE_HELPER_ENV, path.to_owned())],
        ),
    };
    let client = env.client().await;
    let project = create_project(&client, &env, name).await;
    let ceo = client.project(project).unwrap().project().unwrap().ceo;
    Rig {
        env,
        _daemon: daemon,
        client,
        project,
        ceo,
    }
}

impl Rig {
    async fn say(&self, body: &str) -> String {
        let before: BTreeSet<MessageId> = common::caught_up(&self.client, self.project)
            .await
            .messages()
            .map(|m| m.message.id)
            .collect();
        self.client
            .send_chat(self.project, body, vec![], None)
            .await
            .unwrap();
        common::until(&self.client, self.project, "the CEO answers", |p| {
            p.messages()
                .find(|m| m.message.route == Route::CeoToBuilder && !before.contains(&m.message.id))
                .map(|m| m.message.body.clone())
        })
        .await
    }

    async fn replace_driver(&self) -> DriverId {
        let old = self
            .client
            .wait_for(WAIT, |s| {
                let p = s.projects.get(&self.project)?;
                let a = p.agent(self.ceo)?;
                let d = p.driver(*a.drivers.last()?)?;
                (a.inbox.is_empty()
                    && d.state.is_live()
                    && d.state != x100_core::driver::DriverState::Running)
                    .then_some(d.driver.id)
            })
            .await
            .expect("the CEO's driver is between turns");
        self.client
            .request(StopDriver {
                project: self.project,
                driver: old,
            })
            .await
            .unwrap();
        old
    }

    async fn newest_pack(&self, after: usize) -> String {
        let driver = self
            .client
            .wait_for(WAIT, |s| {
                let a = s.projects.get(&self.project)?.agent(self.ceo)?;
                (a.drivers.len() > after).then(|| *a.drivers.last().unwrap())
            })
            .await
            .expect("a new driver starts");
        let until = std::time::Instant::now() + WAIT;
        loop {
            match self
                .client
                .request(ReadStartPack {
                    project: self.project,
                    driver,
                })
                .await
            {
                Ok(pack) => return pack.text,
                Err(e) => {
                    assert!(std::time::Instant::now() < until, "no start pack: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
        }
    }

    fn drivers(&self) -> usize {
        self.client
            .project(self.project)
            .and_then(|p| p.agent(self.ceo).map(|a| a.drivers.len()))
            .unwrap_or(0)
    }

    async fn events(&self) -> Vec<(Seq, ProjectEvent)> {
        let page = self
            .client
            .request(ReadLog {
                log: LogId::Project(self.project),
                page: Page::OldestFirst {
                    after: None,
                    limit: 5000,
                },
            })
            .await
            .unwrap();
        let LogPage::Project { events } = page else {
            panic!("a project's log")
        };
        events.into_iter().map(|e| (e.seq, e.event)).collect()
    }

    fn project_dir(&self) -> PathBuf {
        self.env
            .data
            .join("projects")
            .join(self.project.to_string())
    }
}

fn skill_text(name: &str, description: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn builtin_skills_assets_and_project_shadowing_round_trip() {
    let r = rig("skills").await;

    let listed = r
        .client
        .list_skills(Some(r.project), None)
        .await
        .unwrap()
        .skills;
    let names: Vec<&str> = listed.iter().map(|s| s.name.0.as_str()).collect();
    for builtin in [
        "brand-kit",
        "brand-voice",
        "build-and-verify",
        "design",
        "executive-summary",
        "orchestrate",
        "orchestrate-plan",
    ] {
        assert!(names.contains(&builtin), "missing {builtin} in {names:?}");
    }
    let brand_kit = listed.iter().find(|s| s.name.0 == "brand-kit").unwrap();
    assert_eq!(brand_kit.origin, SkillOrigin::Library);
    assert!(brand_kit.revision.is_some());
    assert_eq!(
        brand_kit.assets_path.as_deref(),
        Some("/x100/skills/brand-kit")
    );

    let loaded_bk = r.say("LOAD_BRAND_KIT").await;
    assert!(
        loaded_bk.contains("Assets (read-only): /x100/skills/brand-kit"),
        "{loaded_bk}"
    );

    let design_lib = r
        .client
        .read_skill(
            Some(r.project),
            Some(SkillScope::Library),
            SkillName("design".into()),
        )
        .await
        .unwrap();
    assert_eq!(design_lib.origin, SkillOrigin::Library);
    assert!(!design_lib.shadowed);

    let written = r
        .client
        .write_skill(
            Some(r.project),
            SkillScope::Project,
            SkillName("design".into()),
            skill_text(
                "design",
                "Project design override.",
                "Use our custom palette.",
            ),
            None,
        )
        .await
        .unwrap();
    assert_eq!(written.version.0, 2);

    let loaded_design = r.say("LOAD_DESIGN").await;
    assert!(
        loaded_design.contains("Use our custom palette."),
        "{loaded_design}"
    );

    let events = r.events().await;
    assert!(events.iter().any(|(_, e)| matches!(
        e,
        ProjectEvent::SkillLoaded {
            agent,
            skill,
            origin: SkillOrigin::Project,
            version,
            revision: Some(rev),
        } if *agent == r.ceo
            && skill.0 == "design"
            && version.0 == 2
            && *rev == written.commit
    )));

    let effective = r
        .client
        .list_skills(Some(r.project), None)
        .await
        .unwrap()
        .skills;
    let eff_design = effective.iter().find(|s| s.name.0 == "design").unwrap();
    assert_eq!(eff_design.origin, SkillOrigin::Project);
    assert_eq!(eff_design.shadows, Some(SkillOrigin::Library));
    assert_eq!(eff_design.revision.as_ref(), Some(&written.commit));

    let lib_list = r
        .client
        .list_skills(Some(r.project), Some(SkillScope::Library))
        .await
        .unwrap()
        .skills;
    let lib_design = lib_list.iter().find(|s| s.name.0 == "design").unwrap();
    assert!(lib_design.shadowed);

    let stale = r
        .client
        .write_skill(
            Some(r.project),
            SkillScope::Project,
            SkillName("design".into()),
            skill_text("design", "Stale write.", "Should fail."),
            None,
        )
        .await
        .unwrap_err();
    assert!(stale.to_string().contains("base_revision"), "{stale}");

    let updated = r
        .client
        .write_skill(
            Some(r.project),
            SkillScope::Project,
            SkillName("design".into()),
            skill_text("design", "Project design v3.", "Updated override."),
            Some(written.commit.clone()),
        )
        .await
        .unwrap();
    assert_eq!(updated.version.0, 3);
    assert!(r.project_dir().join("skills/design/SKILL.md").is_file());
    assert!(r.env.data.join("skills/design/SKILL.md").is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delegating_agent_loads_both_orchestration_skills_and_is_told_where_the_helper_is() {
    let helper = env!("CARGO_BIN_EXE_x100d-fake-harness");
    let r = rig_with_helper("orchestrate", Some(helper)).await;
    let plan = r.say("LOAD_ORCH_PLAN").await;
    let run = r.say("LOAD_ORCH").await;
    for (loaded, heading) in [
        (&plan, "# Orchestrate: plan"),
        (&run, "# Orchestrate: run the plan"),
    ] {
        assert!(
            loaded.contains("Assets (read-only): /x100/skills/orchestrate"),
            "{loaded}"
        );
        assert!(loaded.contains(heading), "{loaded}");
        assert!(loaded.contains("orchestrate-helper"), "{loaded}");
    }
    let events = r.events().await;
    for name in ["orchestrate-plan", "orchestrate"] {
        assert!(
            events.iter().any(|(_, e)| matches!(
                e,
                ProjectEvent::SkillLoaded { skill, revision: Some(_), .. } if skill.0 == name
            )),
            "{name} was not recorded as loaded"
        );
    }
    let installed = std::fs::read_dir(r.env.data.join("skill-assets/orchestrate"))
        .unwrap()
        .flatten()
        .find(|d| d.path().join("orchestrate-helper").is_file());
    assert!(
        installed.is_some(),
        "the daemon installed its helper under the data directory"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_helper_the_orchestration_skills_say_it_is_missing() {
    let missing = "/nonexistent/x100-orchestrate";
    let r = rig_with_helper("no-helper", Some(missing)).await;
    let plan = r.say("LOAD_ORCH_PLAN").await;
    assert!(plan.contains("Assets: none here"), "{plan}");
    assert!(plan.contains("# Orchestrate: plan"), "{plan}");
    assert!(!plan.contains("Assets (read-only)"), "{plan}");
    let listed = r
        .client
        .list_skills(Some(r.project), None)
        .await
        .unwrap()
        .skills;
    let skill = listed.iter().find(|s| s.name.0 == "orchestrate").unwrap();
    assert_eq!(skill.assets_path, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_project_removes_its_orchestration_directory() {
    let r = rig("orch-cleanup").await;
    let orch_dir = x100_sandbox::orchestration_dir(&r.project_dir(), "lead");
    std::fs::create_dir_all(&orch_dir).unwrap();
    std::fs::write(orch_dir.join("orchestration.yml"), "version: 1\n").unwrap();
    assert!(orch_dir.is_dir());

    r.client
        .delete_project(r.project, false, false)
        .await
        .unwrap();
    assert!(!orch_dir.exists());
    assert!(!r.project_dir().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn start_pack_lists_on_demand_skills_within_limit_and_has_no_memory_sections() {
    let r = rig("pack").await;
    r.client
        .write_skill(
            Some(r.project),
            SkillScope::Library,
            SkillName("deploy".into()),
            skill_text("deploy", "Run make ship.", "Deploy steps."),
            None,
        )
        .await
        .unwrap();

    let before = r.drivers();
    assert_eq!(r.say("PING").await, "pong");
    let pack = r.newest_pack(before).await;
    assert!(!pack.contains("YOUR MEMORY"), "{pack}");
    assert!(!pack.contains("YOUR SCRATCHPAD"), "{pack}");
    let start = pack
        .find("SKILLS YOU CAN LOAD")
        .expect("skills list in pack");
    let section = &pack[start..];
    let end = section.find("\n\n").unwrap_or(section.len());
    let list = &section[..end];
    assert!(list.len() <= SKILLS_LIMIT, "{}", list.len());
    for name in [
        "brand-kit",
        "brand-voice",
        "build-and-verify",
        "design",
        "deploy",
        "orchestrate",
        "orchestrate-plan",
    ] {
        assert!(list.contains(name), "missing {name} in {list}");
    }

    let loaded = r.say("LOAD_DEPLOY").await;
    assert!(loaded.contains("Deploy steps."), "{loaded}");
    r.replace_driver().await;
    let before = r.drivers();
    assert_eq!(r.say("PING").await, "pong");
    let next_pack = r.newest_pack(before).await;
    assert!(next_pack.contains("deploy"), "{next_pack}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_thread_search_finds_a_past_message_and_not_its_own_query() {
    let r = rig("thread-search").await;
    r.say("My lucky orange tractor is parked behind the barn.")
        .await;
    for i in 0..30 {
        r.say(&format!("filler message {i}")).await;
    }
    let found = r.say("STEP-FINDTHREAD please").await;
    assert!(
        found.contains("My lucky orange tractor is parked behind the barn."),
        "{found}"
    );
    assert_eq!(found.matches("orange tractor").count(), 1, "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn search_log_finds_a_project_decision_and_leaves_messages_to_the_thread_search() {
    let r = rig("log-search").await;
    r.client
        .rename_project(r.project, "Wheelbarrow works")
        .await
        .unwrap();
    r.say("My lucky orange tractor is parked behind the barn.")
        .await;

    let found = r.say("STEP-SEARCHLOG please").await;
    assert!(found.contains("Wheelbarrow works"), "{found}");
    assert!(found.contains("project"), "{found}");

    let miss = r.say("STEP-SEARCHMISS please").await;
    assert!(
        miss.contains("Nothing in the log has all of those words."),
        "{miss}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn read_log_reads_the_events_a_search_points_to() {
    let r = rig("log-read").await;
    r.client
        .rename_project(r.project, "Wheelbarrow works")
        .await
        .unwrap();
    let read = r.say("STEP-READLOG please").await;
    assert!(read.contains("Wheelbarrow works"), "{read}");
    let renamed = r
        .events()
        .await
        .into_iter()
        .find(|(_, e)| matches!(e, ProjectEvent::Renamed(i) if i.name == "Wheelbarrow works"))
        .map(|(seq, _)| seq)
        .expect("the rename is in the log");
    assert!(read.contains(&format!("#{}", renamed.0)), "{read}");
}
