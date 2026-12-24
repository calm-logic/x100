mod assets;
mod error;
mod format;
mod git;
mod repo;
mod skills;

use std::path::{Path, PathBuf};

pub use assets::{
    AssetMount, BUILTIN_ASSETS, BuiltinAsset, HELPER_FILE, HELPER_SKILL, HELPER_SKILLS,
    SANDBOX_ASSETS_ROOT, assets_for, host_asset_dir, install_helper, installed_helper,
    materialize_assets, prune_assets, sandbox_asset_dir, sandbox_helper_dir,
};
pub use error::{Error, Result};
pub use skills::{
    BRAND_KIT, BRAND_VOICE, BUILD_AND_VERIFY, BUILTIN, DESIGN, EXECUTIVE_SUMMARY, ORCHESTRATE,
    ORCHESTRATE_PLAN, Seeded, Skill, builtin_section, format_loaded, library_dir,
    project_skills_dir, validate_name,
};

use repo::Repo;

pub const SKILLS_LIMIT: usize = 6 * 1024;
pub const SKILL_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct Skills {
    library: Repo,
    project: Option<Repo>,
    data_dir: Option<PathBuf>,
    assets_in_place: bool,
}

impl Skills {
    pub fn library(data_dir: &Path) -> Skills {
        Skills {
            library: Repo::at(library_dir(data_dir)),
            project: None,
            data_dir: Some(data_dir.to_owned()),
            assets_in_place: false,
        }
    }

    pub fn for_project(data_dir: &Path, project_dir: &Path) -> Skills {
        Skills {
            library: Repo::at(library_dir(data_dir)),
            project: Some(Repo::at(project_skills_dir(project_dir))),
            data_dir: Some(data_dir.to_owned()),
            assets_in_place: false,
        }
    }

    pub fn from_dirs(library: PathBuf, project: Option<PathBuf>) -> Skills {
        Skills {
            library: Repo::at(library),
            project: project.map(Repo::at),
            data_dir: None,
            assets_in_place: false,
        }
    }

    pub fn assets_in_place(self) -> Skills {
        Skills {
            assets_in_place: true,
            ..self
        }
    }
}
