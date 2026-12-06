//! Navigation shared by the desktop and terminal project pickers.

use x100_proto::{ProjectSource, RepositoryProvider};

pub fn connected(list: &x100_proto::IntegrationList) -> (bool, bool) {
    let github = list
        .github
        .connected
        .as_ref()
        .is_some_and(|c| c.way == x100_core::integration::GitHubWay::LocalGh)
        && list
            .github
            .ways
            .contains(&x100_proto::GitHubMethod::LocalGh);
    (github, list.gitlab.connected)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    New,
    Local,
    Repository,
    GitHub,
    GitLab,
}

impl Choice {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New project",
            Self::Local => "Local folder",
            Self::Repository => "Repository",
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::New => "Start a new Git repository from a name",
            Self::Local => "Browse a folder on disk",
            Self::Repository => "Clone from GitHub or GitLab",
            Self::GitHub => "Clone a GitHub repository",
            Self::GitLab => "Clone a GitLab repository",
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct ProjectPicker {
    pub providers: bool,
    pub input: Option<Choice>,
    pub text: String,
    pub selected: usize,
    pub error: Option<String>,
    pub busy: bool,
}

impl ProjectPicker {
    pub fn rows(&self) -> Vec<Choice> {
        use Choice::*;
        let choices: &[Choice] = if self.providers {
            &[GitHub, GitLab]
        } else {
            &[New, Local, Repository]
        };
        let search = self.text.to_lowercase();
        choices
            .iter()
            .copied()
            .filter(|c| c.label().to_lowercase().contains(&search))
            .collect()
    }

    pub fn prompt(&self) -> &'static str {
        match self.input {
            Some(Choice::New) => "Project name",
            Some(Choice::Local) => "Absolute folder path",
            Some(_) => "Owner/repository",
            None => "Search...",
        }
    }

    pub fn back(&mut self) -> bool {
        if self.input.take().is_none() {
            if !self.providers {
                return false;
            }
            self.providers = false;
        }
        self.clear();
        true
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.selected = 0;
        self.error = None;
    }

    pub fn select(&mut self, choice: Choice, github: bool, gitlab: bool) {
        match choice {
            Choice::GitHub if !github => {
                self.error =
                    Some("Setup Required. Connect local gh in Settings under Integrations.".into())
            }
            Choice::GitLab if !gitlab => {
                self.error = Some(
                    "Setup Required. Run glab auth login, then connect GitLab in Settings.".into(),
                )
            }
            _ => {
                self.clear();
                if choice == Choice::Repository {
                    self.providers = true;
                } else {
                    self.input = Some(choice);
                }
            }
        }
    }

    pub fn source(&self) -> Result<ProjectSource, String> {
        let value = self.text.trim();
        if value.is_empty() {
            return Err(format!("Enter a value for {}.", self.prompt()));
        }
        match self.input {
            Some(Choice::New) => Ok(ProjectSource::New { name: value.into() }),
            Some(Choice::Local) => Ok(ProjectSource::Local { path: value.into() }),
            Some(choice @ (Choice::GitHub | Choice::GitLab)) => {
                let (owner, repo) = value
                    .rsplit_once('/')
                    .filter(|(o, r)| !o.is_empty() && !r.is_empty())
                    .ok_or("Enter the repository as owner/repo.")?;
                Ok(ProjectSource::Repository {
                    provider: if choice == Choice::GitLab {
                        RepositoryProvider::GitLab
                    } else {
                        RepositoryProvider::GitHub
                    },
                    owner: owner.into(),
                    repo: repo.into(),
                })
            }
            _ => Err("Choose a source.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_and_filtering_each_level_preserves_the_requested_source() {
        use Choice::*;
        let mut picker = ProjectPicker::default();
        assert_eq!(picker.rows(), [New, Local, Repository]);
        picker.text = "PoSi".into();
        assert_eq!(picker.rows(), [Repository]);
        picker.select(Repository, false, false);
        assert_eq!(picker.rows(), [GitHub, GitLab]);
        picker.select(GitLab, false, false);
        assert!(picker.error.as_ref().unwrap().contains("glab auth login"));
        picker.select(GitLab, false, true);
        picker.text = "broken".into();
        assert!(picker.source().is_err());
        picker.text = "one/two/three".into();
        assert_eq!(
            picker.source().unwrap(),
            ProjectSource::Repository {
                provider: RepositoryProvider::GitLab,
                owner: "one/two".into(),
                repo: "three".into(),
            }
        );
        assert!(picker.back());
        assert_eq!(picker.rows(), [GitHub, GitLab]);
        assert!(picker.back());
        assert_eq!(picker.rows(), [New, Local, Repository]);
        assert!(!picker.back());
    }
}
