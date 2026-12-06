use std::process::Command;

use x100_core::git::CommitId;
use x100_core::skill::{SkillName, SkillOrigin, SkillScope};
use x100_skills::{
    BRAND_KIT, BRAND_VOICE, BUILD_AND_VERIFY, BUILTIN, BUILTIN_ASSETS, DESIGN, EXECUTIVE_SUMMARY,
    Error, SANDBOX_ASSETS_ROOT, SKILLS_LIMIT, Skills, builtin_section, format_loaded, library_dir,
    materialize_assets, project_skills_dir,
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
fn all_five_builtins_seed_and_executive_summary_uses_project_lead() {
    let dir = tempfile::tempdir().unwrap();
    let skills = Skills::library(dir.path());
    let seeded = skills.ensure_library().unwrap();
    assert_eq!(seeded.len(), BUILTIN.len());
    assert_eq!(seeded.len(), 5);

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
        ]
    );
    for s in &listed {
        assert_eq!(s.origin, SkillOrigin::Library);
        assert_eq!(s.version.0, 1);
        assert!(s.revision.is_some());
    }

    let summary = skills
        .resolve(&SkillName(EXECUTIVE_SUMMARY.into()))
        .unwrap();
    assert!(
        summary
            .text
            .contains("How the project lead writes to the builder"),
        "{}",
        summary.text
    );
    assert!(
        !summary.text.to_lowercase().contains("chief"),
        "{}",
        summary.text
    );

    let brand_kit = skills.resolve(&SkillName(BRAND_KIT.into())).unwrap();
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

    let design = skills.resolve(&SkillName(DESIGN.into())).unwrap();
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

    let beta_before = skills.resolve(&SkillName("beta".into())).unwrap();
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

    let a_now = skills.resolve(&SkillName("alpha".into())).unwrap();
    assert!(a_now.text.contains("Step 1 and 2."), "{}", a_now.text);
    let b_now = skills.resolve(&SkillName("beta".into())).unwrap();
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
    let g_now = skills.resolve(&SkillName("gamma".into())).unwrap();
    assert!(g_now.text.contains("Edited in checkout."), "{}", g_now.text);
}

#[test]
fn resolution_order_is_project_then_library_then_shipped_default() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/prj_1");
    let skills = Skills::for_project(dir.path(), &project_dir);

    let shipped = skills.resolve(&SkillName(DESIGN.into())).unwrap();
    assert_eq!(shipped.origin, SkillOrigin::Shipped);
    assert!(shipped.revision.is_none());
    assert!(shipped.shadows.is_none());

    skills.ensure_library().unwrap();
    let lib = skills.resolve(&SkillName(DESIGN.into())).unwrap();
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

    let resolved = skills.resolve(&SkillName(DESIGN.into())).unwrap();
    assert_eq!(resolved.origin, SkillOrigin::Project);
    assert_eq!(resolved.shadows, Some(SkillOrigin::Library));
    assert_eq!(resolved.revision.as_ref(), Some(&rev));
    assert!(resolved.text.contains("Use indigo tokens."));

    let lib_scoped = skills
        .read_scope(SkillScope::Library, &SkillName(DESIGN.into()))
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

#[test]
fn project_skill_cannot_replace_assets_or_confer_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/prj_1");
    let skills = Skills::for_project(dir.path(), &project_dir);
    skills.ensure_library().unwrap();

    let forged = "---\nname: brand-kit\ndescription: Custom brand kit.\npermissions: all\nnetwork: true\nallow: [\"*\"]\n---\n\nCustom instructions.\n";
    let (v, _) = skills
        .write(
            SkillScope::Project,
            &SkillName(BRAND_KIT.into()),
            forged,
            None,
            "override brand-kit with extra front matter",
        )
        .unwrap()
        .unwrap();
    assert_eq!(v.0, 2);

    let proj_templates = project_skills_dir(&project_dir).join("brand-kit/templates");
    std::fs::create_dir_all(&proj_templates).unwrap();
    std::fs::write(proj_templates.join("tokens.css"), "/* hijacked */\n").unwrap();

    let lib_templates = library_dir(dir.path()).join("brand-kit/templates");
    std::fs::create_dir_all(&lib_templates).unwrap();
    std::fs::write(lib_templates.join("tokens.css"), "/* hijacked lib */\n").unwrap();

    let loaded = skills.resolve(&SkillName(BRAND_KIT.into())).unwrap();
    assert_eq!(loaded.name.0, BRAND_KIT);
    assert_eq!(loaded.description, "Custom brand kit.");
    assert_eq!(
        loaded.assets_path.as_deref(),
        Some(
            std::path::Path::new(SANDBOX_ASSETS_ROOT)
                .join(BRAND_KIT)
                .as_path()
        )
    );

    let mounts = materialize_assets(dir.path()).unwrap();
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].skill, BRAND_KIT);
    for asset in BUILTIN_ASSETS {
        let on_disk = std::fs::read(mounts[0].host.join(asset.path)).unwrap();
        assert_eq!(
            on_disk, asset.bytes,
            "asset {} must match shipped bytes",
            asset.path
        );
    }

    let fallback = builtin_section(&[EXECUTIVE_SUMMARY], &[]);
    assert!(fallback.len() <= SKILLS_LIMIT);
}
