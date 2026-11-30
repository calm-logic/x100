//! Daemon-owned repository and review calls. Ref publication belongs to Git transport.
mod command;
mod mutate;
mod observe;
use Forge::{GitHub, GitLab};
pub use command::ForgeClient;
use serde_json::{Value, json};
use x100_core::{forge::*, git::CommitId};
type Result<T, E = ForgeError> = std::result::Result<T, E>;

fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}
fn project(r: &ForgeRepository) -> String {
    match r.forge() {
        GitHub => format!("repos/{}", r.full_name()),
        GitLab => format!("projects/{}", enc(&r.full_name())),
    }
}
fn reviews(r: &ForgeRepository) -> String {
    format!(
        "{}/{}",
        project(r),
        match r.forge() {
            GitHub => "pulls",
            GitLab => "merge_requests",
        }
    )
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.pointer(key)
        .and_then(Value::as_str)
        .ok_or(ForgeError::Indeterminate)
}
fn number(v: &Value, key: &str) -> Result<u64> {
    v.pointer(key)
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or(ForgeError::Indeterminate)
}
fn oid(s: &str) -> Result<CommitId> {
    if s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(CommitId(s.to_ascii_lowercase()))
    } else {
        Err(ForgeError::Indeterminate)
    }
}
fn check_refs(refs: &ReviewRefs) -> Result<()> {
    for s in [&refs.head, &refs.target] {
        if s.len() > 512
            || s.starts_with('-')
            || s.contains("..")
            || s.ends_with('.')
            || !s
                .split('/')
                .all(|part| valid_part(part) && !part.ends_with(".lock"))
        {
            return Err(ForgeError::Invalid);
        }
    }
    if refs.head == refs.target {
        return Err(ForgeError::Invalid);
    }
    Ok(())
}

impl ForgeClient {
    async fn get(&self, r: &ForgeRepository, path: &str) -> Result<Value> {
        self.api(r.forge(), r.host(), "GET", path, None, false)
            .await
    }
    async fn write(
        &self,
        r: &ForgeRepository,
        method: &str,
        path: &str,
        body: Value,
    ) -> Result<Value> {
        self.api(r.forge(), r.host(), method, path, Some(body), true)
            .await
    }
    pub async fn account(&self, forge: Forge, host: &str) -> Result<String> {
        let v = self.api(forge, host, "GET", "user", None, false).await?;
        let s = field(
            &v,
            if forge == GitHub {
                "/login"
            } else {
                "/username"
            },
        )?;
        if !valid_part(s) {
            return Err(ForgeError::Indeterminate);
        }
        Ok(s.into())
    }
    async fn project_info(&self, r: &ForgeRepository) -> Result<Value> {
        let v = self.get(r, &project(r)).await?;
        check_project(r, &v)?;
        Ok(v)
    }
    pub async fn lookup(&self, r: &ForgeRepository) -> Result<ForgeRepository> {
        self.project_info(r).await.map(|_| r.clone())
    }
    pub async fn lookup_private(&self, r: &ForgeRepository) -> Result<ForgeRepository> {
        let v = self.project_info(r).await?;
        check_private(r, &v)?;
        Ok(r.clone())
    }
    pub async fn create_private(&self, r: &ForgeRepository) -> Result<ForgeRepository> {
        let account = self.account(r.forge(), r.host()).await?;
        let ns = r.namespace().join("/");
        let (path, body) = match r.forge() {
            GitHub => {
                let path = if ns == account {
                    "user/repos".into()
                } else {
                    format!("orgs/{ns}/repos")
                };
                (path, json!({"name":r.name(),"private":true}))
            }
            GitLab => {
                let mut body = json!({"path":r.name(),"name":r.name(),"visibility":"private"});
                if ns != account {
                    let group = self.get(r, &format!("groups/{}", enc(&ns))).await?;
                    if field(&group, "/full_path")? != ns {
                        return Err(ForgeError::Conflict);
                    }
                    body["namespace_id"] = number(&group, "/id")?.into();
                }
                ("projects".into(), body)
            }
        };
        let v = self.write(r, "POST", &path, body).await?;
        check_project(r, &v)?;
        check_private(r, &v)?;
        Ok(r.clone())
    }

    pub async fn find(
        &self,
        r: &ForgeRepository,
        refs: &ReviewRefs,
    ) -> Result<Option<ReviewObservation>> {
        check_refs(refs)?;
        let query = match r.forge() {
            GitHub => format!(
                "state=all&head={}&base={}",
                enc(&format!("{}:{}", r.namespace()[0], refs.head)),
                enc(&refs.target)
            ),
            GitLab => format!(
                "scope=all&state=all&source_branch={}&target_branch={}",
                enc(&refs.head),
                enc(&refs.target)
            ),
        };
        let v = self
            .get(r, &format!("{}?{query}&per_page=100", reviews(r)))
            .await?;
        let rows = v.as_array().ok_or(ForgeError::Indeterminate)?;
        if rows.len() >= 100 {
            return Err(ForgeError::Ambiguous);
        }
        let mut found = None;
        for row in rows {
            let matches = match r.forge() {
                GitHub => {
                    field(row, "/head/repo/full_name")? == r.full_name()
                        && field(row, "/base/repo/full_name")? == r.full_name()
                        && field(row, "/head/ref")? == refs.head
                        && field(row, "/base/ref")? == refs.target
                }
                GitLab => {
                    number(row, "/source_project_id")? == number(row, "/target_project_id")?
                        && field(row, "/source_branch")? == refs.head
                        && field(row, "/target_branch")? == refs.target
                }
            };
            if matches
                && found
                    .replace(number(
                        row,
                        if r.forge() == GitHub {
                            "/number"
                        } else {
                            "/iid"
                        },
                    )?)
                    .is_some()
            {
                return Err(ForgeError::Ambiguous);
            }
        }
        match found {
            Some(n) => self.read(r, refs, n).await.map(Some),
            None => Ok(None),
        }
    }
}
fn check_project(r: &ForgeRepository, v: &Value) -> Result<()> {
    if field(
        v,
        match r.forge() {
            GitHub => "/full_name",
            GitLab => "/path_with_namespace",
        },
    )? != r.full_name()
    {
        return Err(ForgeError::Conflict);
    }
    Ok(())
}

fn check_private(r: &ForgeRepository, v: &Value) -> Result<()> {
    match r.forge() {
        GitHub => match (
            v.get("private").and_then(Value::as_bool),
            v.get("visibility"),
        ) {
            (Some(true), None) => Ok(()),
            (Some(true), Some(vis)) => match vis.as_str() {
                Some("private") => Ok(()),
                Some("public" | "internal") => Err(ForgeError::Conflict),
                _ => Err(ForgeError::Indeterminate),
            },
            (Some(false), _) => Err(ForgeError::Conflict),
            (None, _) => Err(ForgeError::Indeterminate),
        },
        GitLab => match v.get("visibility").and_then(Value::as_str) {
            Some("private") => Ok(()),
            Some("public" | "internal") => Err(ForgeError::Conflict),
            _ => Err(ForgeError::Indeterminate),
        },
    }
}
