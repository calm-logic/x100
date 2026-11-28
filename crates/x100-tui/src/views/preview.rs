//! The Preview tab: a link to the development build, and registered Local / Homebox environments.

use x100_core::environment::EnvironmentKind;

use super::Ctx;
use crate::page::{DIM, Page};

pub fn page(c: &Ctx) -> Page {
    let mut page = Page::new();
    match c.p.project().and_then(|p| p.preview.as_deref()) {
        Some(url) => {
            page.text("The development build is at:");
            page.text(format!("  {url}"));
            page.styled("Open it in your browser.", DIM);
        }
        None => {
            page.text("No development build is running yet. When an agent starts one, its address is here.");
        }
    }
    let envs: Vec<_> = c.p.environments().collect();
    if !envs.is_empty() {
        page.blank().heading("Environments");
        for env in envs {
            let kind = match &env.kind {
                EnvironmentKind::Local { .. } => "local",
                EnvironmentKind::Homebox { .. } => "homebox",
            };
            let url = env
                .url
                .as_deref()
                .map(|u| format!(" · {u}"))
                .unwrap_or_default();
            page.text(format!(
                "  {} ({kind}, {:?}, {:?}){url}",
                env.name, env.purpose, env.status
            ));
        }
    }
    page
}
