use std::path::Path;

pub(super) fn infer(dir: &Path) -> Option<String> {
    cargo_name(dir)
        .or_else(|| package_json_name(dir))
        .or_else(|| pyproject_name(dir))
        .or_else(|| readme_heading(dir))
        .or_else(|| folder_name(dir))
}

fn cargo_name(dir: &Path) -> Option<String> {
    let manifest = read_toml(&dir.join("Cargo.toml"))?;
    let package = manifest.get("package").and_then(|p| p.get("name"));
    let workspace = manifest.get("workspace").and_then(|w| w.get("package"));
    let name = package
        .or_else(|| workspace.and_then(|p| p.get("name")))
        .and_then(|n| n.as_str())
        .map(str::to_owned);
    named(name).or_else(|| repository_name(workspace))
}

fn repository_name(workspace: Option<&toml::Value>) -> Option<String> {
    let url = workspace?.get("repository")?.as_str()?;
    let last = url.trim().trim_end_matches('/').rsplit('/').next()?;
    named(Some(last.trim_end_matches(".git").to_owned()))
}

fn package_json_name(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    named(value.get("name")?.as_str().map(str::to_owned))
}

fn pyproject_name(dir: &Path) -> Option<String> {
    let manifest = read_toml(&dir.join("pyproject.toml"))?;
    let project = manifest.get("project").and_then(|p| p.get("name"));
    let poetry = manifest
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("name"));
    named(
        project
            .or(poetry)
            .and_then(|n| n.as_str())
            .map(str::to_owned),
    )
}

fn readme_heading(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("README.md")).ok()?;
    text.lines().find_map(|line| {
        let title = line.trim_start().strip_prefix("# ")?;
        named(Some(title.to_owned()))
    })
}

fn folder_name(dir: &Path) -> Option<String> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    named(Some(name))
}

fn read_toml(path: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

fn named(name: Option<String>) -> Option<String> {
    name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::infer;

    #[test]
    fn metadata_is_read_in_order_then_the_folder_name() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("folder"));

        std::fs::write(dir.join("README.md"), "intro\n\n# Heading One\n").unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("Heading One"));

        std::fs::write(dir.join("README.md"), "# Readme Title\n").unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("Readme Title"));

        std::fs::write(
            dir.join("pyproject.toml"),
            "[project]\nname = \"py-name\"\n",
        )
        .unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("py-name"));

        std::fs::write(dir.join("package.json"), r#"{"name": "node-name"}"#).unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("node-name"));

        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = []\n\n[workspace.package]\nname = \"ws-name\"\n",
        )
        .unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("ws-name"));

        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \" cargo-name \"\n",
        )
        .unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("cargo-name"));
    }

    #[test]
    fn this_repository_shape_is_named_by_its_repository() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("x100-in");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.package]\nrepository = \"https://github.com/calm-logic/x100\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("README.md"),
            "## Contents\n\n- [Guide](docs/guide.md)\n",
        )
        .unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("x100"));
    }

    #[test]
    fn a_repository_url_names_by_its_last_component() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\n\n[workspace.package]\nrepository = \"git@host:team/tool.git/\"\n",
        )
        .unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("tool"));
    }

    #[test]
    fn only_a_level_one_heading_names_a_project() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("README.md"), "## Contents\n### Setup\n#Tight\n").unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("folder"));

        std::fs::write(dir.join("README.md"), "## Contents\n# Real Title\n").unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("Real Title"));
    }

    #[test]
    fn an_unreadable_or_blank_source_is_passed_over() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("folder");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "not = [toml").unwrap();
        std::fs::write(dir.join("package.json"), r#"{"name": "  "}"#).unwrap();
        std::fs::write(dir.join("README.md"), "#\n# Shown\n").unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("Shown"));
    }
}
