#!/usr/bin/env bash
# Saves what this build's daemon stores as fixtures for the stored-log test
# (crates/x100-store/tests/stored_logs.rs), which checks that a build reads what it writes.
#
# Run it from a clean checkout of the commit that changed a stored shape: a stored event, a
# thread item, a terminal chunk or the daemon's log. It plays each scenario below through
# a real daemon on the fake harness, as x100d's tests do, keeps the daemon's databases, and
# writes one fixture per scenario to crates/x100-store/tests/stored_logs/NAME/, with the paths
# and the network address of this machine replaced by neutral ones. Commit the new directory with the change.
#
# Usage: scripts/save-stored-log.sh [NAME]
#   NAME  the fixture directory, by default the short hash of HEAD.
# Environment: X100_FIXTURES="fernleaf held" saves only the named scenarios.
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

# fixture  test file  test: the daemon tests whose logs between them hold rows of every kind a
# daemon stores: the daemon's log, project events, thread items and terminal chunks.
scenarios="
fernleaf       fernleaf      fernleaf_runs_through_the_daemon
held           gate          a_held_action_survives_a_restart_and_can_be_decided
private        gate          approving_a_request_to_a_name_does_not_approve_the_private_address_it_leads_to
not_sent       gate          a_private_address_tried_again_waits_once_and_the_log_says_nothing_was_sent
terminal       threads       what_a_terminal_connection_showed_only_on_its_screen_is_not_in_the_thread_but_is_in_its_terminal
needs          waiting       each_need_is_one_card_in_its_projects_lead_thread_and_settles_in_place
harness        needs_leases  a_harness_card_stays_open_across_a_restart_and_settles_once
remote         remote_run    a_command_runs_once_on_the_machine_and_is_one_block_in_the_thread
conversations  questions     project_conversations_keep_their_own_questions_across_restart
after_merge    after_merge   a_failed_run_is_told_to_the_project_lead_and_stays_told_after_a_restart
pipeline       after_merge   a_release_pipeline_is_kept_across_a_restart_with_the_after_merge_command_first
background     background    a_restart_tells_an_agent_whose_turn_left_background_work_running_once
agents_review  agents_review finished_work_is_reviewed_once_and_reads_the_same_after_a_restart
review_after   agents_review finished_work_is_reviewed_once_and_reads_the_same_after_a_restart
lead_lands     agents_review what_the_lead_landed_itself_reads_the_same_after_a_restart
long_pause     handoff_restart a_project_with_long_pauses_keeps_the_long_cache_after_a_restart
unreported     handoff_restart a_lead_told_that_every_part_is_in_is_not_told_again_after_a_restart
last_part      handoff_restart the_last_part_told_that_the_others_are_in_is_not_told_again_after_a_restart
accounts       accounts      accounts_of_every_kind_read_the_same_after_a_restart
gateway        gateway       revoking_a_phone_ends_its_session_and_its_sign_in
computers      computers     a_shared_phone_leaves_with_its_computer_unless_it_was_paired_here_too
revoked        computers     revoking_a_phone_names_the_computer_that_could_not_be_told
outside        computers     agents_on_two_linked_computers_write_to_each_other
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
    echo "no test $test for $fixture" >&2
    exit 1
  fi
  if [[ -z ${X100_CAPTURED_STORES:-} ]]; then
    X100_KEEP_STORES=$kept scripts/test.sh -- -p x100d --test "$file" -- --exact "$test" </dev/null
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
# Perl, not `grep -P`, which macOS lacks: a check that cannot run must stop the script.
found=$(LEAKS=$leaks find "$out" -type f -exec perl -ne \
  'while (/$ENV{LEAKS}/g) { print "$ARGV:$.:$&\n" } close ARGV if eof' {} +)
if [[ -n $found ]]; then
  echo "${found:0:2000}"
  echo "the fixtures above name this machine: fix the renames in save_stored_log.rs" >&2
  exit 1
fi
echo "saved $out"
