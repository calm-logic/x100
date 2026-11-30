use super::*;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use x100_core::time::Timestamp;

const PULL: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){nameWithOwner pullRequest(number:$number){number title updatedAt state isDraft reviewDecision headRefName headRefOid headRepository{nameWithOwner} baseRefName baseRefOid baseRef{target{oid}} mergeCommit{oid}}}}";

fn stamp(s: &str) -> Result<Timestamp> {
    let t = OffsetDateTime::parse(s, &Rfc3339).map_err(|_| ForgeError::Indeterminate)?;
    Ok(Timestamp::from_millis(
        (t.unix_timestamp_nanos() / 1_000_000)
            .try_into()
            .map_err(|_| ForgeError::Indeterminate)?,
    ))
}
fn title(v: &Value) -> Result<String> {
    let s = field(v, "/title")?;
    Ok(x100_core::review::tail(s, 1, 512))
}
fn optional_oid(v: &Value, path: &str) -> Result<Option<CommitId>> {
    v.pointer(path)
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().ok_or(ForgeError::Indeterminate).and_then(oid))
        .transpose()
}
impl ForgeClient {
    pub async fn read(
        &self,
        r: &ForgeRepository,
        refs: &ReviewRefs,
        n: u64,
    ) -> Result<ReviewObservation> {
        check_refs(refs)?;
        if n == 0 {
            return Err(ForgeError::Invalid);
        }
        match r.forge() {
            GitHub => self.github_read(r, refs, n).await,
            GitLab => self.gitlab_read(r, refs, n).await,
        }
    }
    async fn github_read(
        &self,
        r: &ForgeRepository,
        refs: &ReviewRefs,
        n: u64,
    ) -> Result<ReviewObservation> {
        let q =
            json!({"query":PULL,"variables":{"owner":r.namespace()[0],"name":r.name(),"number":n}});
        let data = self
            .api(GitHub, r.host(), "POST", "graphql", Some(q), false)
            .await?;
        if data.get("errors").is_some() {
            return Err(ForgeError::Indeterminate);
        }
        if field(&data, "/data/repository/nameWithOwner")? != r.full_name() {
            return Err(ForgeError::Conflict);
        }
        let p = data
            .pointer("/data/repository/pullRequest")
            .ok_or(ForgeError::Indeterminate)?;
        if p.is_null() {
            return Err(ForgeError::Absent);
        }
        if number(p, "/number")? != n
            || field(p, "/headRepository/nameWithOwner")? != r.full_name()
            || field(p, "/baseRefName")? != refs.target
            || field(p, "/headRefName")? != refs.head
        {
            return Err(ForgeError::Conflict);
        }
        let head = oid(field(p, "/headRefOid")?)?;
        let start = oid(field(p, "/baseRefOid")?)?;
        let status = match field(p, "/state")? {
            "MERGED" => ReviewStatus::Merged,
            "CLOSED" => ReviewStatus::Closed,
            "OPEN" if p["isDraft"] == true => ReviewStatus::Draft,
            "OPEN" => match p["reviewDecision"].as_str() {
                Some("APPROVED") => ReviewStatus::Approved,
                Some("CHANGES_REQUESTED") => ReviewStatus::ChangesRequested,
                None | Some("REVIEW_REQUIRED") => ReviewStatus::Open,
                _ => return Err(ForgeError::Unsupported),
            },
            _ => return Err(ForgeError::Unsupported),
        };
        let diff = if matches!(status, ReviewStatus::Closed | ReviewStatus::Merged) {
            None
        } else {
            match self
                .get(
                    r,
                    &format!("{}/compare/{}...{}?per_page=1", project(r), start.0, head.0),
                )
                .await
            {
                Ok(v) => Some(DiffRefs {
                    base: oid(field(&v, "/merge_base_commit/sha")?)?,
                    start,
                    head: head.clone(),
                }),
                Err(ForgeError::Absent) => None,
                Err(e) => return Err(e),
            }
        };
        Ok(ReviewObservation {
            repository: r.clone(),
            refs: refs.clone(),
            number: n,
            url: format!("https://{}/{}/pull/{n}", r.host(), r.full_name()),
            title: title(p)?,
            head,
            diff,
            target_tip: optional_oid(p, "/baseRef/target/oid")?,
            status,
            updated_at: stamp(field(p, "/updatedAt")?)?,
            merge_commit: optional_oid(p, "/mergeCommit/oid")?,
        })
    }

    async fn gitlab_read(
        &self,
        r: &ForgeRepository,
        refs: &ReviewRefs,
        n: u64,
    ) -> Result<ReviewObservation> {
        let id = number(&self.project_info(r).await?, "/id")?;
        let path = format!("{}/{n}", reviews(r));
        let p = self.get(r, &path).await?;
        if number(&p, "/iid")? != n
            || number(&p, "/source_project_id")? != id
            || number(&p, "/target_project_id")? != id
            || field(&p, "/source_branch")? != refs.head
            || field(&p, "/target_branch")? != refs.target
        {
            return Err(ForgeError::Conflict);
        }
        let head = oid(field(&p, "/sha")?)?;
        let diff = match p.get("diff_refs").filter(|v| !v.is_null()) {
            Some(d) if d.is_object() => match (
                optional_oid(d, "/base_sha")?,
                optional_oid(d, "/start_sha")?,
                optional_oid(d, "/head_sha")?,
            ) {
                (Some(base), Some(start), Some(pin)) if pin == head => Some(DiffRefs {
                    base,
                    start,
                    head: pin,
                }),
                _ => None,
            },
            Some(_) => return Err(ForgeError::Indeterminate),
            None => None,
        };
        let status = match field(&p, "/state")? {
            "merged" => ReviewStatus::Merged,
            "closed" => ReviewStatus::Closed,
            "opened" if p["draft"] == true => ReviewStatus::Draft,
            "opened" if p["detailed_merge_status"] == "requested_changes" => {
                ReviewStatus::ChangesRequested
            }
            "opened" => {
                let approvals = self.get(r, &format!("{path}/approvals")).await?;
                let who = approvals["approved_by"]
                    .as_array()
                    .ok_or(ForgeError::Indeterminate)?;
                if !who.is_empty()
                    && approvals["approved"]
                        .as_bool()
                        .ok_or(ForgeError::Indeterminate)?
                {
                    ReviewStatus::Approved
                } else {
                    ReviewStatus::Open
                }
            }
            _ => return Err(ForgeError::Unsupported),
        };
        let target_tip = match self
            .get(
                r,
                &format!("{}/repository/branches/{}", project(r), enc(&refs.target)),
            )
            .await
        {
            Ok(v) => Some(oid(field(&v, "/commit/id")?)?),
            Err(ForgeError::Absent) => None,
            Err(e) => return Err(e),
        };
        Ok(ReviewObservation {
            repository: r.clone(),
            refs: refs.clone(),
            number: n,
            url: format!(
                "https://{}/{}/-/merge_requests/{n}",
                r.host(),
                r.full_name()
            ),
            title: title(&p)?,
            head,
            diff,
            target_tip,
            status,
            updated_at: stamp(field(&p, "/updated_at")?)?,
            merge_commit: optional_oid(&p, "/merge_commit_sha")?,
        })
    }
}
