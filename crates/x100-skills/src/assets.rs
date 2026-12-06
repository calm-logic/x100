use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::error::{Result, io};
use crate::skills::BRAND_KIT;

pub const SANDBOX_ASSETS_ROOT: &str = "/x100/skills";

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

pub fn assets_for(skill: &str) -> Vec<&'static BuiltinAsset> {
    BUILTIN_ASSETS
        .iter()
        .filter(|a| a.skill == skill)
        .collect()
}

pub fn materialize_assets(data_dir: &Path) -> Result<Vec<AssetMount>> {
    static MATERIALIZING: Mutex<()> = Mutex::new(());
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let _one = MATERIALIZING.lock().unwrap_or_else(|e| e.into_inner());

    let mut by_skill: BTreeMap<&'static str, Vec<&'static BuiltinAsset>> = BTreeMap::new();
    for asset in BUILTIN_ASSETS {
        by_skill.entry(asset.skill).or_default().push(asset);
    }

    let root = data_dir.join("skill-assets");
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
    Ok(mounts)
}

fn digest_of(assets: &[&BuiltinAsset]) -> String {
    let mut hasher = Sha256::new();
    for asset in assets {
        hasher.update(asset.path.as_bytes());
        hasher.update([0]);
        hasher.update((asset.bytes.len() as u64).to_le_bytes());
        hasher.update(asset.bytes);
    }
    let out = hasher.finalize();
    let mut hex = String::with_capacity(out.len() * 2);
    for b in out {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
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
fn set_read_only(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o444)).map_err(io(path))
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
