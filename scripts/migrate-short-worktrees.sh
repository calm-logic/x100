#!/usr/bin/env bash
# One-off migration: renames x100's agent worktrees from whole ids to the short names this build
# uses (`x100_store::Git::worktree_path`), so a daemon of this build finds the work in them.
#
#   .x100/worktrees/agt_<ULID>             ->  .x100/worktrees/<a>
#   .x100/worktrees/agt_<ULID>-tsk_<ULID>  ->  .x100/worktrees/<a>-<t>
#
# where <a> and <t> are the last ten characters of each ULID, lowercase. For each project it:
#   1. moves each old-named worktree with `git worktree move`, which keeps uncommitted work and
#      git's own record of the worktree;
#   2. rewrites the worktree path a sandbox's private git store keeps (`.x100/git/*/worktree`),
#      by which the daemon finds the store of a worktree;
#   3. moves Claude Code's stored sessions for the worktree (`projects/<the cwd, its
#      non-alphanumerics as dashes>/`) to the new path's folder, since Claude Code finds a session
#      to `--resume` by the working directory. It looks where x100's sandboxes keep them under the
#      data directory, and in each `--sessions` directory (a Claude Code config directory, such as
#      `~/.claude` for a terminal driver that ran with `run_without_sandbox`). It only lists and
#      moves folders there; it reads no file in them.
# Branch names keep whole ids and are not touched. Each step is idempotent: a second run moves
# nothing. Nothing else is touched.
#
# Run it with the daemon stopped, before starting a daemon of this build:
#   scripts/migrate-short-worktrees.sh [--data DIR] [--sessions DIR]... PROJECT_DIR...
#     PROJECT_DIR     a project's code folder, the one holding `.x100/worktrees`
#     --data DIR      the daemon's data directory; by default $X100_DATA_DIR, else
#                     ${XDG_DATA_HOME:-~/.local/share}/x100
#     --sessions DIR  another Claude Code config directory to move sessions in
#
# Delete this script, and its test (crates/x100-store/tests/migrate_short_worktrees.rs), in the
# change after it has been run.
set -euo pipefail

data=${X100_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/x100}
sessions=()
projects=()
while (($#)); do
  case $1 in
    --data) data=${2:?--data needs a directory}; shift 2 ;;
    --sessions) sessions+=("${2:?--sessions needs a directory}"); shift 2 ;;
    -h|--help) sed -n '2,32p' "$0"; exit 0 ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) projects+=("$1"); shift ;;
  esac
done
((${#projects[@]})) || { echo "name at least one project folder" >&2; exit 2; }

# A running daemon has the worktrees open and would make them again under the new names.
if [[ -f $data/x100d.pid ]]; then
  pid=$(<"$data/x100d.pid")
  comm=$(ps -p "$pid" -o comm= 2>/dev/null || true)
  # macOS's `ps` names the program by its whole path.
  if [[ $pid =~ ^[0-9]+$ && ${comm##*/} == x100d* ]]; then
    echo "the daemon (pid $pid) is running on $data: stop it first" >&2
    exit 2
  fi
fi

ulid='[0-9A-Z]{26}'
lower() { tr '[:upper:]' '[:lower:]' <<<"$1"; }
short() { lower "${1: -10}"; }
# Claude Code's folder for a working directory: every character not a letter or digit a dash.
key() { sed 's/[^a-zA-Z0-9]/-/g' <<<"$1"; }
# The new name for an old one, or nothing if `$1` is not an old name.
new_name() {
  if [[ $1 =~ ^agt_($ulid)-tsk_($ulid)$ ]]; then
    echo "$(short "${BASH_REMATCH[1]}")-$(short "${BASH_REMATCH[2]}")"
  elif [[ $1 =~ ^agt_($ulid)$ ]]; then
    short "${BASH_REMATCH[1]}"
  fi
}

# The folders Claude Code keeps sessions in: a sandboxed driver's own (`<sandbox home>/d/
# x100-sessions/<harness>`), an uncontained one's, a terminal driver's login in a sandbox, and
# those named.
session_roots=()
shopt -s nullglob
for p in "$data"/sb/*/home/d/x100-sessions/*/projects \
         "$data"/sb/uncontained/x100-sessions/*/projects \
         "$data"/sb/*/logins/*/projects; do
  session_roots+=("$p")
done
for s in "${sessions[@]}"; do
  [[ -d $s/projects ]] && session_roots+=("$s/projects")
done

moved=0
for project in "${projects[@]}"; do
  [[ -d $project/.x100 ]] || { echo "$project has no .x100 folder: not an x100 project" >&2; exit 2; }
  base=$(cd "$project/.x100/worktrees" 2>/dev/null && pwd -P) || base=""
  # The paths x100 may have used for the worktrees folder: as named, and with links resolved.
  bases=()
  [[ -d $project/.x100/worktrees ]] && bases+=("$(cd "$project" && pwd -L)/.x100/worktrees")
  [[ -n $base && $base != "${bases[0]:-}" ]] && bases+=("$base")

  # 1. The worktrees.
  for dir in "$project"/.x100/worktrees/*/; do
    old=$(basename "$dir")
    new=$(new_name "$old")
    [[ -n $new ]] || continue
    if [[ -e $project/.x100/worktrees/$new ]]; then
      echo "both $old and $new are in $project/.x100/worktrees: left as they are" >&2
      exit 1
    fi
    git -C "$project" worktree move "$project/.x100/worktrees/$old" "$project/.x100/worktrees/$new"
    echo "moved worktree $project/.x100/worktrees/$old -> $new"
    moved=$((moved + 1))
  done

  # 2. The private git stores' record of their worktree.
  for file in "$project"/.x100/git/*/worktree; do
    [[ -f $file && ! -L $file ]] || continue
    path=$(<"$file")
    old=$(basename "$path")
    new=$(new_name "$old")
    [[ -n $new ]] || continue
    parent=$(dirname "$path")
    [[ -n $base && $(cd "$parent" 2>/dev/null && pwd -P) == "$base" ]] || continue
    tmp="$file.migrate.$$"
    printf '%s' "$parent/$new" >"$tmp"
    mv -f "$tmp" "$file"
    echo "rewrote $file -> $parent/$new"
    moved=$((moved + 1))
  done

  # 3. Claude Code's sessions.
  for b in "${bases[@]}"; do
    prefix=$(key "$b/")
    for root in "${session_roots[@]}"; do
      for dir in "$root"/"$prefix"agt-*/; do
        old_key=$(basename "$dir")
        rest=${old_key#"$prefix"}
        # The old name as Claude Code wrote it: `agt-<ULID>` or `agt-<ULID>-tsk-<ULID>`.
        if [[ $rest =~ ^agt-($ulid)-tsk-($ulid)$ ]]; then
          new_key=$prefix$(short "${BASH_REMATCH[1]}")-$(short "${BASH_REMATCH[2]}")
        elif [[ $rest =~ ^agt-($ulid)$ ]]; then
          new_key=$prefix$(short "${BASH_REMATCH[1]}")
        else
          continue
        fi
        if [[ ! -e $root/$new_key ]]; then
          mv "$root/$old_key" "$root/$new_key"
        else
          # Both are there: a driver of the new build already started a session. Bring the old
          # ones beside it, never over one.
          for f in "$root/$old_key"/* "$root/$old_key"/.[!.]*; do
            name=$(basename "$f")
            if [[ -e $root/$new_key/$name ]]; then
              echo "$root/$new_key/$name is there already: $f left where it is" >&2
            else
              mv "$f" "$root/$new_key/$name"
            fi
          done
          rmdir "$root/$old_key" 2>/dev/null || true
        fi
        echo "moved sessions $root/$old_key -> $new_key"
        # A session left behind above stays under the old name and is said again next run.
        moved=$((moved + 1))
      done
    done
  done
done
echo "$moved moved"
