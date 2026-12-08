use std::process::Command;

use x100_core::git::CommitId;
use x100_core::skill::{SkillName, SkillOrigin, SkillScope};
use x100_skills::{
    BRAND_KIT, BRAND_VOICE, BUILD_AND_VERIFY, BUILTIN, BUILTIN_ASSETS, DESIGN, EXECUTIVE_SUMMARY,
    Error, ORCHESTRATE, ORCHESTRATE_PLAN, SANDBOX_ASSETS_ROOT, SKILLS_LIMIT, Skills,
    builtin_section, format_loaded, library_dir, materialize_assets, project_skills_dir,
};

fn skill_doc(name: &str, description: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}\n")
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=builder",
            "-c",
            "user.email=builder@x100.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn all_seven_builtins_seed_and_executive_summary_uses_project_lead() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    let seeded = skills.ensure_library().unwrap();
    assert_eq!(seeded.len(), BUILTIN.len());
    assert_eq!(seeded.len(), 7);

    let listed = skills.list(None).unwrap();
    let names: Vec<&str> = listed.iter().map(|s| s.name.0.as_str()).collect();
    assert_eq!(
        names,
        [
            BRAND_KIT,
            BRAND_VOICE,
            BUILD_AND_VERIFY,
            DESIGN,
            EXECUTIVE_SUMMARY,
            ORCHESTRATE,
            ORCHESTRATE_PLAN,
        ]
    );
    for s in &listed {
        assert_eq!(s.origin, SkillOrigin::Library);
        assert_eq!(s.version.0, 1);
        assert!(s.revision.is_some());
    }

    let summary = skills
        .read(None, &SkillName(EXECUTIVE_SUMMARY.into()))
        .unwrap();
    assert!(
        summary
            .text
            .contains("How the project lead writes to the builder"),
        "{}",
        summary.text
    );
    assert!(
        !summary
            .text
            .to_lowercase()
            .contains(x100_core::testing::RETIRED_TITLE),
        "{}",
        summary.text
    );

    let brand_kit = skills.read(None, &SkillName(BRAND_KIT.into())).unwrap();
    assert_eq!(
        brand_kit.assets_path.as_deref(),
        Some(std::path::Path::new("/x100/skills/brand-kit"))
    );
    let formatted = format_loaded(&brand_kit);
    assert!(
        formatted.starts_with("Assets (read-only): /x100/skills/brand-kit\n\n"),
        "{formatted}"
    );
    assert!(formatted.contains("Starters are in `templates/`."));
    assert!(formatted.ends_with(&brand_kit.text));

    let design = skills.read(None, &SkillName(DESIGN.into())).unwrap();
    assert!(design.assets_path.is_none());
    assert_eq!(format_loaded(&design), design.text);

    let section = skills.skills_section(&[EXECUTIVE_SUMMARY], &[]).unwrap();
    assert!(section.len() <= SKILLS_LIMIT, "{}", section.len());
    for name in [BRAND_KIT, BRAND_VOICE, BUILD_AND_VERIFY, DESIGN] {
        assert!(section.contains(name), "missing {name} in:\n{section}");
    }
    let worker_section = skills.skills_section(&[], &[EXECUTIVE_SUMMARY]).unwrap();
    assert!(!worker_section.contains(EXECUTIVE_SUMMARY));
    for name in [BRAND_KIT, BRAND_VOICE, BUILD_AND_VERIFY, DESIGN] {
        assert!(worker_section.contains(name));
    }
}

#[test]
fn seeding_adds_missing_refreshes_unedited_and_preserves_builder_edits() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    let initial_a = skill_doc("alpha", "Initial alpha.", "Step 1.");
    let initial_b = skill_doc("beta", "Initial beta.", "Step B1.");
    let seeded = skills
        .ensure_library_with(&[("alpha", &initial_a), ("beta", &initial_b)])
        .unwrap();
    assert_eq!(seeded.len(), 2);
    assert!(seeded.iter().all(|s| !s.refreshed));

    let beta_before = skills.read(None, &SkillName("beta".into())).unwrap();
    let edited_b = skill_doc("beta", "Builder custom beta.", "Custom step.");
    let (v, _) = skills
        .write(
            SkillScope::Library,
            &SkillName("beta".into()),
            &edited_b,
            beta_before.revision.as_ref(),
            "builder edit",
        )
        .unwrap()
        .unwrap();
    assert_eq!(v.0, 2);

    let updated_a = skill_doc("alpha", "Updated alpha.", "Step 1 and 2.");
    let updated_b = skill_doc("beta", "Updated shipped beta.", "Shipped v2.");
    let added_c = skill_doc("gamma", "Added gamma.", "Gamma steps.");
    let second = skills
        .ensure_library_with(&[
            ("alpha", &updated_a),
            ("beta", &updated_b),
            ("gamma", &added_c),
        ])
        .unwrap();
    assert_eq!(second.len(), 2);
    let refreshed_a = second.iter().find(|s| s.name.0 == "alpha").unwrap();
    assert!(refreshed_a.refreshed);
    assert_eq!(refreshed_a.version.0, 2);
    let added = second.iter().find(|s| s.name.0 == "gamma").unwrap();
    assert!(!added.refreshed);
    assert_eq!(added.version.0, 1);

    let a_now = skills.read(None, &SkillName("alpha".into())).unwrap();
    assert!(a_now.text.contains("Step 1 and 2."), "{}", a_now.text);
    let b_now = skills.read(None, &SkillName("beta".into())).unwrap();
    assert!(b_now.text.contains("Custom step."), "{}", b_now.text);
    assert_eq!(b_now.version.0, 2);

    let lib = library_dir(dir.path());
    std::fs::write(
        lib.join("gamma/SKILL.md"),
        skill_doc("gamma", "Manual git edit.", "Edited in checkout."),
    )
    .unwrap();
    git(&lib, &["add", "gamma/SKILL.md"]);
    git(&lib, &["commit", "-m", "manual edit"]);

    let shipped_gamma_v2 = skill_doc("gamma", "New shipped gamma.", "Should not overwrite.");
    let third = skills
        .ensure_library_with(&[("gamma", &shipped_gamma_v2)])
        .unwrap();
    assert!(third.is_empty());
    let g_now = skills.read(None, &SkillName("gamma".into())).unwrap();
    assert!(g_now.text.contains("Edited in checkout."), "{}", g_now.text);
}

#[test]
fn resolution_order_is_project_then_library_then_shipped_default() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/prj_1");
    let skills = Skills::for_project(dir.path(), &project_dir);

    let shipped = skills.read(None, &SkillName(DESIGN.into())).unwrap();
    assert_eq!(shipped.origin, SkillOrigin::Shipped);
    assert!(shipped.revision.is_none());
    assert!(shipped.shadows.is_none());

    skills.ensure_library().unwrap();
    let lib = skills.read(None, &SkillName(DESIGN.into())).unwrap();
    assert_eq!(lib.origin, SkillOrigin::Library);
    assert!(lib.revision.is_some());
    assert!(lib.shadows.is_none());

    let proj_text = skill_doc(DESIGN, "Project design rules.", "Use indigo tokens.");
    let (v, rev) = skills
        .write(
            SkillScope::Project,
            &SkillName(DESIGN.into()),
            &proj_text,
            None,
            "project override",
        )
        .unwrap()
        .unwrap();
    assert_eq!(v.0, 2);

    let resolved = skills.read(None, &SkillName(DESIGN.into())).unwrap();
    assert_eq!(resolved.origin, SkillOrigin::Project);
    assert_eq!(resolved.shadows, Some(SkillOrigin::Library));
    assert_eq!(resolved.revision.as_ref(), Some(&rev));
    assert!(resolved.text.contains("Use indigo tokens."));

    let lib_scoped = skills
        .read(Some(SkillScope::Library), &SkillName(DESIGN.into()))
        .unwrap();
    assert_eq!(lib_scoped.origin, SkillOrigin::Library);
    assert!(lib_scoped.shadowed);

    let lib_list = skills.list(Some(SkillScope::Library)).unwrap();
    assert!(
        lib_list
            .iter()
            .find(|s| s.name.0 == DESIGN)
            .unwrap()
            .shadowed
    );
    let proj_list = skills.list(Some(SkillScope::Project)).unwrap();
    assert_eq!(proj_list.len(), 1);
    assert_eq!(proj_list[0].shadows, Some(SkillOrigin::Library));

    assert!(
        project_skills_dir(&project_dir)
            .join("design/SKILL.md")
            .is_file()
    );
}

#[test]
fn builder_writes_enforce_expected_base_revision() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    let name = SkillName("release".into());
    let v1 = skill_doc("release", "Release steps.", "Run tests.");

    let bad_create = skills
        .write(
            SkillScope::Library,
            &name,
            &v1,
            Some(&CommitId("0000000".into())),
            "create",
        )
        .unwrap_err();
    assert!(matches!(bad_create, Error::Conflict(_)), "{bad_create}");

    let (ver1, rev1) = skills
        .write(SkillScope::Library, &name, &v1, None, "create")
        .unwrap()
        .unwrap();
    assert_eq!(ver1.0, 1);

    let v2 = skill_doc("release", "Release steps v2.", "Run tests and clippy.");
    let missing_base = skills
        .write(SkillScope::Library, &name, &v2, None, "edit without base")
        .unwrap_err();
    assert!(matches!(missing_base, Error::Conflict(_)), "{missing_base}");

    let wrong_base = skills
        .write(
            SkillScope::Library,
            &name,
            &v2,
            Some(&CommitId("deadbeef".into())),
            "edit wrong base",
        )
        .unwrap_err();
    assert!(matches!(wrong_base, Error::Conflict(_)), "{wrong_base}");

    let (ver2, rev2) = skills
        .write(
            SkillScope::Library,
            &name,
            &v2,
            Some(&rev1),
            "edit with base",
        )
        .unwrap()
        .unwrap();
    assert_eq!(ver2.0, 2);
    assert_ne!(rev1, rev2);
}

fn rewrite(path: &std::path::Path, bytes: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn commit_file(repo: &std::path::Path, relative: &str, bytes: &[u8]) {
    let path = repo.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    git(repo, &["add", relative]);
    git(repo, &["commit", "-m", "plant"]);
}

fn assert_mounts_hold_shipped_bytes(mounts: &[x100_skills::AssetMount]) {
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].skill, BRAND_KIT);
    assert_eq!(
        mounts[0].sandbox,
        std::path::Path::new(SANDBOX_ASSETS_ROOT).join(BRAND_KIT)
    );
    for asset in BUILTIN_ASSETS {
        let on_disk = std::fs::read(mounts[0].host.join(asset.path)).unwrap();
        assert_eq!(
            on_disk, asset.bytes,
            "asset {} must match shipped bytes",
            asset.path
        );
    }
}

#[test]
fn a_project_skill_cannot_replace_a_shipped_asset() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/prj_1");
    let skills = Skills::for_project(dir.path(), &project_dir);
    skills.ensure_library().unwrap();
    let before = materialize_assets(dir.path()).unwrap();
    assert_mounts_hold_shipped_bytes(&before);

    let library = library_dir(dir.path());
    let project = project_skills_dir(&project_dir);
    skills
        .write(
            SkillScope::Project,
            &SkillName(BRAND_KIT.into()),
            &skill_doc(BRAND_KIT, "Custom brand kit.", "Custom instructions."),
            None,
            "project brand kit",
        )
        .unwrap();
    for (repo, fake) in [(&library, "lib"), (&project, "project")] {
        for asset in BUILTIN_ASSETS {
            commit_file(
                repo,
                &format!("brand-kit/{}", asset.path),
                format!("/* hijacked {fake} */\n").as_bytes(),
            );
        }
    }
    for asset in BUILTIN_ASSETS {
        let planted = before[0].host.join(asset.path);
        rewrite(&planted, b"/* hijacked mount */\n");
    }
    std::fs::remove_file(before[0].host.join("templates/README.md")).unwrap();

    let loaded = skills.read(None, &SkillName(BRAND_KIT.into())).unwrap();
    assert_eq!(loaded.origin, SkillOrigin::Project);
    assert_eq!(
        loaded.assets_path.as_deref(),
        Some(
            std::path::Path::new(SANDBOX_ASSETS_ROOT)
                .join(BRAND_KIT)
                .as_path()
        )
    );
    let after = materialize_assets(dir.path()).unwrap();
    assert_eq!(after, before);
    assert_mounts_hold_shipped_bytes(&after);
}

#[test]
fn a_project_skill_with_extra_front_matter_is_granted_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/prj_1");
    let skills = Skills::for_project(dir.path(), &project_dir);
    skills.ensure_library().unwrap();
    let mounts_before = materialize_assets(dir.path()).unwrap();

    let forged = "---\nname: brand-kit\ndescription: Custom brand kit.\npermissions: all\nnetwork: true\nallow: [\"*\"]\nassets_path: /\nassets: /etc\n---\n\nCustom instructions.\n";
    let plain = skill_doc(BRAND_KIT, "Custom brand kit.", "Custom instructions.");
    let name = SkillName(BRAND_KIT.into());
    let (_, rev) = skills
        .write(SkillScope::Project, &name, forged, None, "forged")
        .unwrap()
        .unwrap();
    let with_extras = skills.read(None, &name).unwrap();
    skills
        .write(SkillScope::Project, &name, &plain, Some(&rev), "plain")
        .unwrap()
        .unwrap();
    let without = skills.read(None, &name).unwrap();

    assert!(with_extras.text.contains("permissions: all"));
    assert!(!without.text.contains("permissions: all"));
    let granted = |s: &x100_skills::Skill| {
        (
            s.name.clone(),
            s.origin,
            s.shadows,
            s.shadowed,
            s.description.clone(),
            s.assets_path.clone(),
        )
    };
    assert_eq!(granted(&with_extras), granted(&without));
    assert_eq!(
        with_extras.assets_path.as_deref(),
        Some(
            std::path::Path::new(SANDBOX_ASSETS_ROOT)
                .join(BRAND_KIT)
                .as_path()
        )
    );
    assert_eq!(materialize_assets(dir.path()).unwrap(), mounts_before);

    let claims = "---\nname: deploy\ndescription: Deploys.\nassets_path: /x100/skills/brand-kit\n---\n\nSteps.\n";
    let deploy = SkillName("deploy".into());
    skills
        .write(SkillScope::Project, &deploy, claims, None, "claims assets")
        .unwrap();
    let loaded = skills.read(None, &deploy).unwrap();
    assert!(loaded.assets_path.is_none());
    assert_eq!(format_loaded(&loaded), loaded.text);
}

#[test]
fn stale_asset_directories_are_removed_and_the_current_one_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mounts = materialize_assets(dir.path()).unwrap();
    let skill_root = dir.path().join("skill-assets").join(BRAND_KIT);
    let stale = skill_root.join("0123456789abcdef");
    let tmp = skill_root.join(".tmp-1-0");
    let gone = dir.path().join("skill-assets/removed-skill/0123");
    for planted in [&stale, &tmp, &gone] {
        std::fs::create_dir_all(planted).unwrap();
        std::fs::write(planted.join("file"), b"old").unwrap();
    }

    x100_skills::prune_assets(dir.path()).unwrap();

    assert!(!stale.exists());
    assert!(!tmp.exists());
    assert!(!dir.path().join("skill-assets/removed-skill").exists());
    assert_eq!(materialize_assets(dir.path()).unwrap(), mounts);
    assert_mounts_hold_shipped_bytes(&mounts);
    x100_skills::prune_assets(tempfile::tempdir().unwrap().path()).unwrap();
}

#[test]
fn a_dirty_working_tree_edit_survives_refresh_and_blocks_writes() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    let v1 = skill_doc("alpha", "Alpha.", "Step 1.");
    skills.ensure_library_with(&[("alpha", &v1)]).unwrap();
    let lib = library_dir(dir.path());
    let edited = skill_doc("alpha", "Alpha, edited in the checkout.", "Uncommitted.");
    std::fs::write(lib.join("alpha/SKILL.md"), &edited).unwrap();

    let v2 = skill_doc("alpha", "Alpha, shipped again.", "Step 1 and 2.");
    let refreshed = skills.ensure_library_with(&[("alpha", &v2)]).unwrap();
    assert!(refreshed.is_empty());
    assert_eq!(
        std::fs::read_to_string(lib.join("alpha/SKILL.md")).unwrap(),
        edited
    );

    let name = SkillName("alpha".into());
    let current = skills.read(None, &name).unwrap();
    let blocked = skills
        .write(
            SkillScope::Library,
            &name,
            &skill_doc("alpha", "Builder.", "Builder text."),
            current.revision.as_ref(),
            "builder",
        )
        .unwrap_err();
    assert!(matches!(blocked, Error::Conflict(_)), "{blocked}");
    assert_eq!(
        std::fs::read_to_string(lib.join("alpha/SKILL.md")).unwrap(),
        edited
    );

    git(&lib, &["checkout", "--", "alpha/SKILL.md"]);
    let refreshed = skills.ensure_library_with(&[("alpha", &v2)]).unwrap();
    assert_eq!(refreshed.len(), 1);
    assert!(refreshed[0].refreshed);
}

#[test]
fn an_untracked_file_where_a_built_in_would_go_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    skills.ensure_library_with(&[]).unwrap();
    let lib = library_dir(dir.path());
    let dropped = skill_doc("alpha", "Dropped by hand.", "Mine.");
    std::fs::create_dir_all(lib.join("alpha")).unwrap();
    std::fs::write(lib.join("alpha/SKILL.md"), &dropped).unwrap();

    let shipped = skill_doc("alpha", "Shipped alpha.", "Shipped.");
    assert!(
        skills
            .ensure_library_with(&[("alpha", &shipped)])
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        std::fs::read_to_string(lib.join("alpha/SKILL.md")).unwrap(),
        dropped
    );
}

#[test]
fn a_removed_built_in_resolves_to_the_shipped_text_and_comes_back_at_the_next_seed() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    skills.ensure_library().unwrap();
    let lib = library_dir(dir.path());
    git(&lib, &["rm", "-q", "design/SKILL.md"]);
    git(&lib, &["commit", "-q", "-m", "remove design"]);

    let name = SkillName(DESIGN.into());
    let shipped = skills.read(None, &name).unwrap();
    assert_eq!(shipped.origin, SkillOrigin::Shipped);
    assert!(shipped.revision.is_none());
    assert!(
        skills
            .list(Some(SkillScope::Library))
            .unwrap()
            .iter()
            .all(|s| s.name != name)
    );
    assert!(skills.list(None).unwrap().iter().any(|s| s.name == name));
    assert!(matches!(
        skills.read(Some(SkillScope::Library), &name),
        Err(Error::NotFound(_))
    ));

    let seeded = skills.ensure_library().unwrap();
    assert_eq!(seeded.len(), 1);
    assert_eq!(seeded[0].name, name);
    assert!(!seeded[0].refreshed);
    assert_eq!(
        skills.read(None, &name).unwrap().origin,
        SkillOrigin::Library
    );
}

#[test]
fn a_write_racing_a_seed_leaves_one_revision_and_one_winner() {
    for round in 0..12 {
        let dir = tempfile::tempdir().unwrap();
        let skills = Skills::library(dir.path());
        skills.ensure_library_with(&[]).unwrap();
        let shipped = skill_doc("alpha", "Shipped alpha.", "Shipped.");
        let built = skill_doc("alpha", "Builder alpha.", "Builder.");
        let name = SkillName("alpha".into());
        let start = std::sync::Barrier::new(2);
        let (seeded, written) = std::thread::scope(|scope| {
            let seeding = scope.spawn(|| {
                start.wait();
                skills.ensure_library_with(&[("alpha", &shipped)])
            });
            let writing = scope.spawn(|| {
                start.wait();
                skills.write(SkillScope::Library, &name, &built, None, "builder")
            });
            (seeding.join().unwrap(), writing.join().unwrap())
        });
        let seeded = seeded.unwrap();
        let wrote = match written {
            Ok(done) => done.is_some(),
            Err(Error::Conflict(_)) => false,
            Err(e) => panic!("round {round}: {e}"),
        };
        assert_eq!(
            seeded.len() + usize::from(wrote),
            1,
            "round {round}: exactly one of the seed and the write lands"
        );
        let lib = library_dir(dir.path());
        let commits = git(&lib, &["log", "--format=%H", "--", "alpha/SKILL.md"]);
        assert_eq!(commits.lines().count(), 1, "round {round}: {commits}");
        let now = skills.read(None, &name).unwrap();
        let expected = if wrote {
            "Builder alpha."
        } else {
            "Shipped alpha."
        };
        assert_eq!(now.description, expected, "round {round}");
        assert_eq!(now.version.0, 1, "round {round}");
        assert_eq!(git(&lib, &["status", "--porcelain"]), "", "round {round}");
    }
}

#[test]
fn the_catalogue_names_each_skill_once_whatever_its_scope() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/prj_1");
    let skills = Skills::for_project(dir.path(), &project_dir);
    skills.ensure_library().unwrap();
    let extra = skill_doc("deploy", "Deploys.", "Steps.");
    skills
        .write(
            SkillScope::Project,
            &SkillName("deploy".into()),
            &extra,
            None,
            "deploy",
        )
        .unwrap();
    skills
        .write(
            SkillScope::Project,
            &SkillName(DESIGN.into()),
            &skill_doc(DESIGN, "Project design.", "Ours."),
            None,
            "design",
        )
        .unwrap();

    let all = skills.list(None).unwrap();
    let names: Vec<&str> = all.iter().map(|s| s.name.0.as_str()).collect();
    assert_eq!(
        names,
        [
            BRAND_KIT,
            BRAND_VOICE,
            BUILD_AND_VERIFY,
            "deploy",
            DESIGN,
            EXECUTIVE_SUMMARY,
            ORCHESTRATE,
            ORCHESTRATE_PLAN
        ]
    );
    let origin = |name: &str| all.iter().find(|s| s.name.0 == name).unwrap();
    assert_eq!(origin("deploy").origin, SkillOrigin::Project);
    assert_eq!(origin("deploy").shadows, None);
    assert_eq!(origin(DESIGN).origin, SkillOrigin::Project);
    assert_eq!(origin(DESIGN).shadows, Some(SkillOrigin::Library));
    assert_eq!(origin(BRAND_KIT).origin, SkillOrigin::Library);
    assert!(!origin(BRAND_KIT).shadowed);

    let project_only = skills.list(Some(SkillScope::Project)).unwrap();
    assert_eq!(project_only.len(), 2);
    let library_only = skills.list(Some(SkillScope::Library)).unwrap();
    assert_eq!(library_only.len(), 7);
    assert!(
        library_only
            .iter()
            .find(|s| s.name.0 == DESIGN)
            .unwrap()
            .shadowed
    );

    let no_project = Skills::library(dir.path());
    assert!(matches!(
        no_project.list(Some(SkillScope::Project)),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        no_project.read(Some(SkillScope::Project), &SkillName(DESIGN.into())),
        Err(Error::Invalid(_))
    ));
    let fallback = builtin_section(&[EXECUTIVE_SUMMARY], &[]);
    assert!(fallback.len() <= SKILLS_LIMIT);
}
