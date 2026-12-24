use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Result, io};
use crate::format;
use crate::skills::BRAND_KIT;

pub const SANDBOX_ASSETS_ROOT: &str = "/x100/skills";
pub const HELPER_SKILL: &str = "orchestrate";
pub const HELPER_SKILLS: [&str; 2] = ["orchestrate-plan", HELPER_SKILL];
pub const HELPER_FILE: &str = "orchestrate-helper";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinAsset {
    pub skill: &'static str,
    pub path: &'static str,
    pub bytes: &'static [u8],
}

pub const BUILTIN_ASSETS: &[BuiltinAsset] = &[
    BuiltinAsset {
        skill: BRAND_KIT,
        path: "templates/README.md",
        bytes: include_bytes!("../skills/brand-kit/templates/README.md"),
    },
    BuiltinAsset {
        skill: BRAND_KIT,
        path: "templates/tokens.css",
        bytes: include_bytes!("../skills/brand-kit/templates/tokens.css"),
    },
    BuiltinAsset {
        skill: BRAND_KIT,
        path: "templates/wordmark.svg",
        bytes: include_bytes!("../skills/brand-kit/templates/wordmark.svg"),
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetMount {
    pub skill: &'static str,
    pub host: PathBuf,
    pub sandbox: PathBuf,
}

pub fn sandbox_asset_dir(skill: &str) -> Option<PathBuf> {
    BUILTIN_ASSETS
        .iter()
        .any(|a| a.skill == skill)
        .then(|| Path::new(SANDBOX_ASSETS_ROOT).join(skill))
}

pub fn host_asset_dir(data_dir: &Path, skill: &str) -> Option<PathBuf> {
    if needs_helper(skill) {
        return installed_helper(data_dir);
    }
    let assets = assets_for(skill);
    (!assets.is_empty()).then(|| assets_root(data_dir).join(skill).join(digest_of(&assets)))
}

pub fn needs_helper(skill: &str) -> bool {
    HELPER_SKILLS.contains(&skill)
}

pub fn sandbox_helper_dir() -> PathBuf {
    Path::new(SANDBOX_ASSETS_ROOT).join(HELPER_SKILL)
}

pub fn installed_helper(data_dir: &Path) -> Option<PathBuf> {
    let root = assets_root(data_dir).join(HELPER_SKILL);
    fs::read_dir(&root)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| {
            !dir.file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
        })
        .find(|dir| dir.join(HELPER_FILE).is_file())
}

pub fn install_helper(data_dir: &Path, binary: Option<&Path>) -> Result<()> {
    let _one = MATERIALIZING.lock().unwrap_or_else(|e| e.into_inner());
    let root = assets_root(data_dir).join(HELPER_SKILL);
    let Some(binary) = binary else {
        return remove_tree(&root);
    };
    let bytes = fs::read(binary).map_err(io(binary))?;
    let target = root.join(format::sha256_hex(&bytes));
    if fs::read(target.join(HELPER_FILE)).is_ok_and(|on_disk| on_disk == bytes) {
        return prune_except(&root, &target);
    }
    fs::create_dir_all(&root).map_err(io(&root))?;
    let tmp = root.join(format!(".tmp-{}", std::process::id()));
    remove_tree(&tmp)?;
    fs::create_dir_all(&tmp).map_err(io(&tmp))?;
    let file = tmp.join(HELPER_FILE);
    fs::write(&file, &bytes).map_err(io(&file))?;
    set_mode(&file, 0o555)?;
    remove_tree(&target)?;
    fs::rename(&tmp, &target).map_err(io(&target))?;
    prune_except(&root, &target)
}

fn prune_except(root: &Path, keep: &Path) -> Result<()> {
    for entry in fs::read_dir(root).map_err(io(root))? {
        let path = entry.map_err(io(root))?.path();
        if path != keep {
            remove_tree(&path)?;
        }
    }
    Ok(())
}

pub fn assets_for(skill: &str) -> Vec<&'static BuiltinAsset> {
    BUILTIN_ASSETS.iter().filter(|a| a.skill == skill).collect()
}

static MATERIALIZING: Mutex<()> = Mutex::new(());

fn by_skill() -> BTreeMap<&'static str, Vec<&'static BuiltinAsset>> {
    let mut grouped: BTreeMap<&'static str, Vec<&'static BuiltinAsset>> = BTreeMap::new();
    for asset in BUILTIN_ASSETS {
        grouped.entry(asset.skill).or_default().push(asset);
    }
    grouped
}

fn assets_root(data_dir: &Path) -> PathBuf {
    data_dir.join("skill-assets")
}

pub fn prune_assets(data_dir: &Path) -> Result<()> {
    let _one = MATERIALIZING.lock().unwrap_or_else(|e| e.into_inner());
    let root = assets_root(data_dir);
    if !root.is_dir() {
        return Ok(());
    }
    let current: BTreeMap<&str, String> = by_skill()
        .into_iter()
        .map(|(skill, assets)| (skill, digest_of(&assets)))
        .collect();
    for skill in fs::read_dir(&root).map_err(io(&root))? {
        let skill_dir = skill.map_err(io(&root))?.path();
        let name = skill_dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == HELPER_SKILL {
            continue;
        }
        let Some(keep) = current.get(name) else {
            remove_tree(&skill_dir)?;
            continue;
        };
        for version in fs::read_dir(&skill_dir).map_err(io(&skill_dir))? {
            let version_dir = version.map_err(io(&skill_dir))?.path();
            if version_dir.file_name().and_then(|n| n.to_str()) != Some(keep) {
                remove_tree(&version_dir)?;
            }
        }
    }
    Ok(())
}

pub fn materialize_assets(data_dir: &Path) -> Result<Vec<AssetMount>> {
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let _one = MATERIALIZING.lock().unwrap_or_else(|e| e.into_inner());

    let by_skill = by_skill();
    let root = assets_root(data_dir);
    let mut mounts = Vec::with_capacity(by_skill.len());
    for (skill, assets) in by_skill {
        let digest = digest_of(&assets);
        let skill_root = root.join(skill);
        let target = skill_root.join(&digest);
        if !matches_on_disk(&target, &assets) {
            fs::create_dir_all(&skill_root).map_err(io(&skill_root))?;
            let tmp = skill_root.join(format!(
                ".tmp-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = remove_tree(&tmp);
            write_assets(&tmp, &assets)?;
            if target.exists() {
                remove_tree(&target)?;
            }
            if let Err(err) = fs::rename(&tmp, &target) {
                let _ = remove_tree(&tmp);
                if !matches_on_disk(&target, &assets) {
                    return Err(io(&target)(err));
                }
            }
        }
        mounts.push(AssetMount {
            skill,
            host: target,
            sandbox: Path::new(SANDBOX_ASSETS_ROOT).join(skill),
        });
    }
    if let Some(host) = installed_helper(data_dir) {
        mounts.push(AssetMount {
            skill: HELPER_SKILL,
            host,
            sandbox: sandbox_helper_dir(),
        });
    }
    Ok(mounts)
}

fn digest_of(assets: &[&BuiltinAsset]) -> String {
    let mut buf = Vec::new();
    for asset in assets {
        buf.extend_from_slice(asset.path.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&(asset.bytes.len() as u64).to_le_bytes());
        buf.extend_from_slice(asset.bytes);
    }
    format::sha256_hex(&buf)
}

fn matches_on_disk(dir: &Path, assets: &[&BuiltinAsset]) -> bool {
    if !dir.is_dir() {
        return false;
    }
    for asset in assets {
        let Ok(bytes) = fs::read(dir.join(asset.path)) else {
            return false;
        };
        if bytes != asset.bytes {
            return false;
        }
    }
    true
}

fn write_assets(dir: &Path, assets: &[&BuiltinAsset]) -> Result<()> {
    fs::create_dir_all(dir).map_err(io(dir))?;
    for asset in assets {
        let path = dir.join(asset.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        fs::write(&path, asset.bytes).map_err(io(&path))?;
        set_read_only(&path)?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(io(path))
}

#[cfg(unix)]
fn set_read_only(path: &Path) -> Result<()> {
    set_mode(path, 0o444)
}

#[cfg(not(unix))]
fn set_mode(path: &Path, _mode: u32) -> Result<()> {
    set_read_only(path)
}

#[cfg(not(unix))]
fn set_read_only(path: &Path) -> Result<()> {
    let mut perms = fs::metadata(path).map_err(io(path))?.permissions();
    perms.set_readonly(true);
    fs::set_permissions(path, perms).map_err(io(path))
}

fn remove_tree(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    make_writable(path);
    fs::remove_dir_all(path).map_err(io(path))
}

fn make_writable(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            make_writable(&entry.path());
        }
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
    #[cfg(not(unix))]
    {
        let mut perms = meta.permissions();
        perms.set_readonly(false);
        let _ = fs::set_permissions(path, perms);
    }
}
