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
    let workspace = manifest
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("name"));
    named(
        package
            .or(workspace)
            .and_then(|n| n.as_str())
            .map(str::to_owned),
    )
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
        let line = line.trim_start();
        line.starts_with('#')
            .then(|| named(Some(line.trim_start_matches('#').trim().to_owned())))
            .flatten()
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

        std::fs::write(dir.join("README.md"), "intro\n\n## Heading Two\n").unwrap();
        assert_eq!(infer(&dir).as_deref(), Some("Heading Two"));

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
