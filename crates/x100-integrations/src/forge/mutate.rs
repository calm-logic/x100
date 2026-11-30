use super::*;

fn prose(forge: Forge, text: &str) -> Result<String> {
    if text.len() > 64 * 1024
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(ForgeError::Invalid);
    }
    // Quick actions are parsed from raw Markdown lines. Encode the leading slash before submission.
    Ok(if forge == GitLab {
        text.split('\n')
            .map(|line| {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix('/') {
                    format!("{}&#47;{}", &line[..line.len() - trimmed.len()], rest)
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        text.into()
    })
}

fn location(l: &InlineLocation) -> Result<()> {
    for p in [&l.old_path, &l.new_path] {
        if p.len() > 4096
            || p.chars().any(char::is_control)
            || p.split('/').any(|s| matches!(s, "" | ".." | "."))
        {
            return Err(ForgeError::Invalid);
        }
    }
    if l.line == 0 {
        Err(ForgeError::Invalid)
    } else {
        Ok(())
    }
}

impl ForgeClient {
    pub async fn open(
        &self,
        r: &ForgeRepository,
        refs: &ReviewRefs,
        title: &str,
        body: &str,
    ) -> Result<ReviewObservation> {
        check_refs(refs)?;
        let title = prose(r.forge(), title)?;
        let body = prose(r.forge(), body)?;
        let input = match r.forge() {
            GitHub => json!({"head":refs.head,"base":refs.target,"title":title,"body":body}),
            GitLab => {
                json!({"source_branch":refs.head,"target_branch":refs.target,"title":title,"description":body})
            }
        };
        let created = self.write(r, "POST", &reviews(r), input).await?;
        let n = number(
            &created,
            if r.forge() == GitHub {
                "/number"
            } else {
                "/iid"
            },
        )?;
        self.read(r, refs, n)
            .await
            .map_err(|_| ForgeError::Indeterminate)
    }
    async fn pinned(&self, p: &ReviewObservation) -> Result<DiffRefs> {
        let expected = p.diff.as_ref().ok_or(ForgeError::Conflict)?;
        let fresh = self.read(&p.repository, &p.refs, p.number).await?;
        if fresh.head != p.head
            || fresh.diff.as_ref() != Some(expected)
            || expected.head != p.head
            || p.target_tip.is_none()
            || fresh.target_tip != p.target_tip
            || matches!(fresh.status, ReviewStatus::Closed | ReviewStatus::Merged)
        {
            return Err(ForgeError::Conflict);
        }
        Ok(expected.clone())
    }
    async fn after_write(&self, p: &ReviewObservation) -> Result<ReviewObservation> {
        self.read(&p.repository, &p.refs, p.number)
            .await
            .map_err(|_| ForgeError::Indeterminate)
    }
    pub async fn update(
        &self,
        p: &ReviewObservation,
        title: &str,
        body: &str,
    ) -> Result<ReviewObservation> {
        let r = &p.repository;
        let title = prose(r.forge(), title)?;
        let body = prose(r.forge(), body)?;
        self.read(r, &p.refs, p.number).await?;
        let (method, input) = match r.forge() {
            GitHub => ("PATCH", json!({"title":title,"body":body})),
            GitLab => ("PUT", json!({"title":title,"description":body})),
        };
        self.write(r, method, &format!("{}/{}", reviews(r), p.number), input)
            .await?;
        self.after_write(p).await
    }
    pub async fn review(
        &self,
        p: &ReviewObservation,
        verdict: Verdict,
        body: &str,
        at: Option<&InlineLocation>,
    ) -> Result<()> {
        let r = &p.repository;
        if let Some(l) = at {
            location(l)?
        }
        let body = prose(r.forge(), body)?;
        let path = format!("{}/{}", reviews(r), p.number);
        let diff = self.pinned(p).await?;
        let (path, input) = match r.forge() {
            GitHub => {
                let event = match verdict {
                    Verdict::Approve => "APPROVE",
                    Verdict::Comment => "COMMENT",
                    Verdict::RequestChanges => "REQUEST_CHANGES",
                };
                let mut input = json!({"commit_id":diff.head,"event":event});
                if let Some(l) = at {
                    input["comments"] = json!([{"path":l.new_path,"line":l.line,"side":if l.side==Side::New{"RIGHT"}else{"LEFT"},"body":body}])
                } else {
                    input["body"] = body.into()
                }
                (format!("{path}/reviews"), input)
            }
            GitLab => match (verdict, at) {
                (Verdict::Approve, None) if body.is_empty() => {
                    (format!("{path}/approve"), json!({"sha":diff.head}))
                }
                (Verdict::Comment, Some(l)) => {
                    let mut pos = json!({"position_type":"text","base_sha":diff.base,"start_sha":diff.start,"head_sha":diff.head,"old_path":l.old_path,"new_path":l.new_path});
                    pos[if l.side == Side::New {
                        "new_line"
                    } else {
                        "old_line"
                    }] = l.line.into();
                    (
                        format!("{path}/discussions"),
                        json!({"body":body,"position":pos}),
                    )
                }
                _ => return Err(ForgeError::Unsupported),
            },
        };
        let v = self.write(r, "POST", &path, input).await?;
        if r.forge() == GitHub {
            let expected = match verdict {
                Verdict::Approve => "APPROVED",
                Verdict::Comment => "COMMENTED",
                Verdict::RequestChanges => "CHANGES_REQUESTED",
            };
            if field(&v, "/state")? != expected || oid(field(&v, "/commit_id")?)? != diff.head {
                return Err(ForgeError::Indeterminate);
            }
        } else if verdict == Verdict::Approve {
            if v["user_has_approved"] != true {
                return Err(ForgeError::Indeterminate);
            }
        } else {
            let position = v
                .pointer("/notes/0/position")
                .ok_or(ForgeError::Indeterminate)?;
            if oid(field(position, "/head_sha")?)? != diff.head
                || oid(field(position, "/base_sha")?)? != diff.base
                || oid(field(position, "/start_sha")?)? != diff.start
            {
                return Err(ForgeError::Indeterminate);
            }
        }
        Ok(())
    }
    pub async fn merge(&self, p: &ReviewObservation) -> Result<ReviewObservation> {
        let diff = self.pinned(p).await?;
        let r = &p.repository;
        self.write(
            r,
            "PUT",
            &format!("{}/{}/merge", reviews(r), p.number),
            json!({"sha":diff.head}),
        )
        .await?;
        let observed = self.after_write(p).await?;
        if observed.status != ReviewStatus::Merged {
            return Err(ForgeError::Indeterminate);
        }
        Ok(observed)
    }
    pub async fn close(&self, p: &ReviewObservation) -> Result<ReviewObservation> {
        let r = &p.repository;
        self.read(r, &p.refs, p.number).await?;
        let (method, body) = match r.forge() {
            GitHub => ("PATCH", json!({"state":"closed"})),
            GitLab => ("PUT", json!({"state_event":"close"})),
        };
        self.write(r, method, &format!("{}/{}", reviews(r), p.number), body)
            .await?;
        let observed = self.after_write(p).await?;
        if observed.status != ReviewStatus::Closed {
            return Err(ForgeError::Indeterminate);
        }
        Ok(observed)
    }
}
