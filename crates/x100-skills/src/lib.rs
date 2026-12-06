mod assets;
mod error;
mod format;
mod git;
mod repo;
mod skills;

use std::path::{Path, PathBuf};

pub use assets::{
    AssetMount, BUILTIN_ASSETS, BuiltinAsset, SANDBOX_ASSETS_ROOT, assets_for, materialize_assets,
    prune_assets, sandbox_asset_dir,
};
pub use error::{Error, Result};
pub use skills::{
    BRAND_KIT, BRAND_VOICE, BUILD_AND_VERIFY, BUILTIN, DESIGN, EXECUTIVE_SUMMARY, Seeded, Skill,
    builtin_section, format_loaded, library_dir, project_skills_dir, validate_name,
};

use repo::Repo;

pub const SKILLS_LIMIT: usize = 6 * 1024;
pub const SKILL_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct Skills {
    library: Repo,
    project: Option<Repo>,
}

impl Skills {
    pub fn library(data_dir: &Path) -> Skills {
        Skills {
            library: Repo::at(library_dir(data_dir)),
            project: None,
        }
    }

    pub fn for_project(data_dir: &Path, project_dir: &Path) -> Skills {
        Skills {
            library: Repo::at(library_dir(data_dir)),
            project: Some(Repo::at(project_skills_dir(project_dir))),
        }
    }

    pub fn from_dirs(library: PathBuf, project: Option<PathBuf>) -> Skills {
        Skills {
            library: Repo::at(library),
            project: project.map(Repo::at),
        }
    }
}
