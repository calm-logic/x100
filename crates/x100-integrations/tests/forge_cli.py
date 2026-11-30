#!/usr/bin/env python3
"""Scripted responses for forge.rs. Each child owns its directory."""
import json
import os
from pathlib import Path
import sys

root = Path(os.environ["X100_FORGE_TEST_CHILD"])
mode = (root / "mode").read_text()
_, api, host_flag, host, method_flag, method, include, path, *extra = sys.argv
assert (api, host_flag, host, method_flag, include) == ("api", "--hostname", "forge.test", "--method", "--include")
assert os.getcwd() == "/" and os.environ["GIT_TERMINAL_PROMPT"] == "0"
assert extra in ([], ["--header", "Content-Type: application/json", "--input", "-"])
body = json.load(sys.stdin) if extra else None
if method != "GET" and path != "graphql":
    with (root / "writes").open("a") as f:
        print(json.dumps({"path": path, "body": body}), file=f)

full = "owner/example"
gh = "repos/" + full
gl = "projects/owner%2Fexample"
head, start, base = [c * 40 for c in "abc"]
target = "elsewhere" if mode == "retarget" else "main"
tip = "d" * 40 if mode == "target_moved" else start
time = "2024-01-01T00:00:00Z"
project = {"id": 3, "full_name": full, "path_with_namespace": full}
if mode == "public":
    project.update({"private": False, "visibility": "public"})
elif mode in ("internal", "visibility_unrecognized"):
    project.update({"private": True, "visibility": "internal" if mode == "internal" else "unknown"})
elif mode != "visibility_unknown":
    project.update({"private": True, "visibility": "private"})
mr = {"title": "Review", "source_project_id": 3, "target_project_id": 3,
      "draft":mode=="draft","detailed_merge_status":"requested_changes" if mode=="changes" else "mergeable",
      "iid": 1, "source_branch": "team/work","target_branch": target, "sha": head,
      "state": mode if mode in ("merged", "closed") else "opened", "updated_at": time,
      "diff_refs": {"base_sha": base, "head_sha": head, "start_sha": start}}
if mode == "diff_omitted":
    del mr["diff_refs"]
elif mode in ("diff_null", "diff_empty", "diff_nonobject"):
    mr["diff_refs"] = {"diff_null": None, "diff_empty": {}, "diff_nonobject": []}[mode]
elif mode.startswith("pending_"):
    mr["diff_refs"][mode[len("pending_"):]] = None
elif mode == "bad_partial":
    mr["diff_refs"] = {"start_sha": "bad"}
elif mode == "bad_stale":
    mr["diff_refs"].update(head_sha=start, base_sha=42)
status = 200
if mode == "auth":
    status, result = 401, {"message": "private failure text"}
elif path == "user":
    result = {"login": "owner", "username": "owner"}
elif path in (gh, gl, "user/repos", "projects"):
    result = project
elif "?" in path and "per_page=100" in path:
    assert ("head=owner%3Ateam%2Fwork&base=main" in path or "source_branch=team%2Fwork&target_branch=main" in path)
    row = mr if path.startswith(gl) else {"number": 1, "head": {"ref":"team/work","repo":project}, "base":{"ref":"main","repo":project}}
    result = [row, row] if mode == "duplicates" else []
elif path == "graphql":
    assert body["variables"] == {"owner": "owner","name": "example","number": 1}
    pr = {"number": 1,"headRefName":"team/work","headRepository":{"nameWithOwner": full},"baseRefName":target,
          "headRefOid":head,"baseRefOid":start,"baseRef":{"target":{"oid":tip}},
          "state":mode.upper() if mode in ("merged","closed") else "OPEN",
          "title":"Review","updatedAt":time,"isDraft":mode=="draft","reviewDecision":{"approved":"APPROVED","changes":"CHANGES_REQUESTED"}.get(mode,"REVIEW_REQUIRED")}
    result = {"data":{"repository":{"nameWithOwner":full,"pullRequest":pr}}}
elif "/compare/" in path:
    result = {"merge_base_commit":{"sha":base}}
elif "/repository/branches/" in path:
    result = {"commit":{"id":tip}}
elif path.endswith("/approvals"):
    result = {"approved_by":[{"user":{"id":7}}] if mode=="approved" else [], "approved": mode=="approved"}
elif path.endswith("/approve") or (body or {}).get("event") == "APPROVE":
    if mode=="eligible":
        result={"commit_id":head,"state":"APPROVED","user_has_approved":True}
    else:
        status, result = (422 if path.endswith("/reviews") else 403), {"message":"author cannot approve"}
elif path.endswith("/reviews"):
    result = {"commit_id":head,"state":{"COMMENT":"COMMENTED","REQUEST_CHANGES":"CHANGES_REQUESTED"}[body["event"]]}
elif path.endswith("/discussions"):
    result = {"id":"discussion", "notes":[{"position":body["position"]}]}
elif path.endswith("/merge"):
    (root / "mode").write_text("merged")
    result = {"merged": True}
elif path in (gh+"/pulls", gl+"/merge_requests"):
    result = {"number":1,"iid":1}
elif path in (gh+"/pulls/1",gl+"/merge_requests/1"):
    if body and ("state_event" in body or "state" in body):
        (root / "mode").write_text("closed")
    result = mr
else:
    raise AssertionError(path)
print(f"HTTP/2.0 {status}\r\nContent-Type: application/json\r\n\r\n" + json.dumps(result), end="")
sys.exit(int(status >= 400))
