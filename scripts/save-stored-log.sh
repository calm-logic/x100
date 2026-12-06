#!/usr/bin/env bash
# Saves what this build's daemon stores as replay fixtures for the stored-log test
# (crates/x100-store/tests/stored_logs.rs), so every later build is checked against it.
#
# Run it from a clean checkout of the commit that changed a stored shape: a stored event, a
# transcript entry, a terminal chunk or the daemon's log. It plays each scenario below through
# a real daemon on the fake harness, as x100d's tests do, keeps the daemon's databases, and
# writes one fixture per scenario to crates/x100-store/tests/stored_logs/NAME/, with the paths
# of this machine replaced by neutral ones. Commit the new directory with the change.
#
# Usage: scripts/save-stored-log.sh [NAME]
#   NAME  the fixture directory, by default the short hash of HEAD.
# Environment: X100_FIXTURES="memory scratchpad" saves only the named scenarios, for a change that
#   touches the shape of some events and not the rest.
#   X100_CAPTURED_STORES can name databases already kept by passing tests of this build.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
# The fixtures say which commit wrote them, so that commit must be what is built.
if ! git -C "$root" diff --quiet HEAD; then
  echo "commit or stash your changes first: the fixtures name HEAD as the build that wrote them" >&2
  exit 2
fi
name=${1:-$(git -C "$root" rev-parse --short HEAD)}
out=$root/crates/x100-store/tests/stored_logs/$name
[[ -e $out ]] && { echo "$out exists" >&2; exit 2; }

# fixture  test file  test: the daemon tests whose logs between them hold the most kinds of
# event. A test missing from an older checkout is skipped.
scenarios="
sources        project_sources sources_are_ready_on_return_and_creation_spends_no_turn
builder-issues protocol paused_builder_edits_record_revisions_and_notices_without_starting_a_turn
questions      questions     decision_cards_and_their_options_survive_restart_and_only_the_answered_card_closes
fernleaf       fernleaf      fernleaf_runs_through_the_daemon
discard        discard_planned the_chief_discards_a_planned_branch_and_keeps_its_history
beginning      beginning     the_project_is_ready_before_chat_and_its_conversation_survives_restart
held           gate          a_held_action_survives_a_restart_and_can_be_decided
high-risk      gate          at_high_risk_only_a_deploy_waits_for_the_builder_and_the_rest_goes_through
memory         memory        remember_and_load_skill_round_trip_through_the_files_and_each_is_a_commit_and_an_event
scratchpad     memory        the_scratchpad_is_recorded_survives_a_driver_replacement_and_is_promoted_with_its_source
compaction     reflection_commits reflection_commits_corrections_skill_edits_and_compaction
vault          vault         a_reference_works_only_where_allowed_and_the_value_is_found_nowhere
handoff        handoff       a_killed_driver_is_taken_over_by_the_other_provider_which_finishes_the_task
driver-failed  process       a_driver_that_fails_is_recorded_with_its_reason_and_its_message_is_kept
expose         expose        a_server_an_agent_exposes_answers_on_the_builders_loopback_until_its_process_ends
deploy         integrations  a_deploy_from_the_chat_waits_for_approve_and_the_ceo_is_told_the_address_or_why_not
decision       decision      the_threshold_decides_which_answers_are_raised_and_survives_a_restart
files          protocol      projects_files_tasks_and_settings_work_through_the_protocol
controls       protocol      the_builders_controls_for_drivers_work_through_the_protocol
capacity       capacity      a_nearly_spent_window_queues_new_workers_until_its_reset_then_starts_them_in_order
limit          capacity      a_limit_through_the_daemon_spends_the_login_until_the_time_in_the_zone_it_names
objective      objective     a_daemon_killed_while_a_round_is_scored_scores_it_once_when_it_starts_again
unanswered     unanswered    a_message_the_chief_leaves_unanswered_brings_a_reminder_then_a_notice_in_the_chat
signals        signals       a_flat_climb_with_a_work_sent_back_reflects_on_its_stall_by_itself
rating         rating        each_provider_rates_the_first_message
waiting        waiting       each_kind_a_run_makes_is_in_the_list_across_projects_and_leaves_when_handled
stop           control       stopping_a_task_ends_its_drivers_keeps_its_work_and_tells_its_delegator
pause          control       a_paused_project_starts_no_turn_holds_its_timers_and_resumes_where_it_was
refused        needs_drivers a_refusal_that_persists_reaches_the_builder_after_the_limit_and_clears_by_itself
crashes        needs_drivers a_chief_whose_drivers_failed_three_times_is_listed_until_a_turn_of_its_ends
reshape        reshape       with_the_setting_on_the_stalls_reflection_adds_a_lead_that_round_four_works_with
approved       reshape       with_the_setting_off_the_same_change_waits_for_approve_and_gives_the_same_team
review         review        a_held_merge_shows_its_diff_and_a_line_comment_comes_back_up_the_tree
check          review        a_failing_check_stops_the_landing_and_the_worker_is_told_why
check-every    review        a_failing_check_on_a_workers_merge_tells_the_worker_why
review-again   review        an_approved_merge_made_again_on_a_moved_main_with_another_change_waits_for_review_again
dogfood        dogfood       a_repository_opens_as_a_project_and_a_worker_builds_tests_and_lands_a_change
access-at      access        a_file_and_a_folder_named_with_at_are_every_agents_of_the_project_and_no_one_elses
access-request access        a_path_written_plainly_or_wanted_by_an_agent_is_seen_only_once_the_builder_approves
environment-http environment_http environment_operations_are_scoped_approved_disclosed_and_recovered
"

mkdir -p "$root/target/tmp"
kept=$(mktemp -d "$root/target/tmp/stored-log.XXXXXX")
trap 'rm -rf "$kept"' EXIT

cd "$root"
cargo build -q -p x100-store --example save_stored_log
while read -r fixture file test; do
  [[ -z $fixture ]] && continue
  if [[ -n ${X100_FIXTURES:-} && " $X100_FIXTURES " != *" $fixture "* ]]; then
    continue
  fi
  if ! grep -rqs "fn $test(" crates/x100d/tests/; then
    echo "skipped $fixture: no test $test here"
    continue
  fi
  if [[ -z ${X100_CAPTURED_STORES:-} ]]; then
    X100_KEEP_STORES=$kept cargo test -q -p x100d --test "$file" -- --exact "$test" </dev/null
  fi
  cargo run -q -p x100-store --example save_stored_log -- "${X100_CAPTURED_STORES:-$kept}/$test" "$out/$fixture"
done <<<"$scenarios"

git log -1 --format='%H %cs %s' >"$out/BUILD"

# The neutral paths stand in for this machine's; anything else that names it is a leak.
# A sandbox's own home, `.../sb/<id>/home/`, is a path of the test's directory and not one.
leaks='(?<![\w.-])(/home/(?!builder/)|/Users/|/root/|/tmp/)|BEGIN [A-Z ]*PRIVATE KEY|sk-ant-|ghp_|github_pat_'
leaks+="|\\b$(id -un)\\b"
# An agent's sandbox is named x100 (bubblewrap's --hostname), which every log names as the program.
[[ $(hostname) != x100 ]] && leaks+="|$(hostname)"
# Captured first: under pipefail, `head` closing the pipe early would fail the check and hide a leak.
found=$(grep -rnoP "$leaks" "$out" | head -5 || true)
if [[ -n $found ]]; then
  echo "$found"
  echo "the fixtures above name this machine: fix the renames in save_stored_log.rs" >&2
  exit 1
fi
echo "saved $out"
