mod common;

use std::process::Command;

use common::*;
use x100_remote::standin::{Standin, quoted};

const COMMON: &str = include_str!("../src/remote/common.sh");
const PROCESSES: &str = include_str!("../src/remote/processes.sh");

const ORDINARY: &str = "
    1    0    1 Ss 1-00:00:00
  OWN    1  OWN S     01:40
   40  OWN   40 S     01:30
   41   40   40 S     01:29
   42   41   42 S     01:28
   43    1   42 S     01:27
   44    1   40 S     01:26
   45   41   40 Z     01:25
   70    1   70 S  02:00:00
   71   70   70 S     00:01";

struct Look {
    whole: bool,
    ours: Vec<String>,
}

fn shell(tools: &[(&str, &str)], script: &str) -> String {
    let folder = tempfile::tempdir().unwrap();
    let standin = Standin::in_folder(folder.path());
    for (name, tool) in tools {
        standin.replace_tool(name, tool);
    }
    let own = standin.tools().display().to_string();
    let path = format!("{own}:{}", std::env::var("PATH").unwrap());
    let record = quoted(&folder.path().display().to_string());
    let output = Command::new("/bin/sh")
        .args([
            "-c",
            &format!("{COMMON}\nrecord={record}\n{PROCESSES}\n{script}"),
        ])
        .env("PATH", path)
        .output()
        .unwrap();
    text_of(&output.stdout)
}

fn look(tools: &[(&str, &str)], known: &str, alive: &str) -> Look {
    let said = shell(
        tools,
        &format!(
            "kill() {{ case ' -40 {alive} ' in *\" $2 \"*) ;; *) return 1 ;; esac; }}\n\
             export OWN=$$\nme=$$ base=1 holder=40 group=40 ours='{known}'\n\
             if gather; then echo whole; else echo failed; fi\necho \"$ours\""
        ),
    );
    let (look, ours) = said.split_once('\n').unwrap();
    let mut ours: Vec<String> = ours.split_ascii_whitespace().map(str::to_owned).collect();
    ours.sort();
    Look {
        whole: look == "whole",
        ours,
    }
}

fn prints(table: &str) -> String {
    format!("sed \"s/OWN/$OWN/g; /^$/d\" <<'x'\n{table}\nx")
}

fn gathered(table: &str, known: &str) -> Vec<String> {
    let look = look(&[("ps", &prints(table))], known, "");
    assert!(look.whole);
    look.ours
}

fn started(age: u32) -> u32 {
    24 * 3600 - age
}

fn each(processes: &[(u32, u32)]) -> Vec<String> {
    processes
        .iter()
        .map(|(pid, age)| format!("{pid}:{}", started(*age)))
        .collect()
}

#[test]
fn descendants_and_the_members_of_their_groups_are_gathered_and_no_one_else() {
    assert_eq!(
        gathered(ORDINARY, "40"),
        each(&[(40, 90), (41, 89), (42, 88), (43, 87), (44, 86)])
    );
}

#[test]
fn a_process_found_before_is_kept_by_its_start_and_a_reused_number_is_not() {
    let same = format!("40 70:{}", started(7200) + 1);
    assert_eq!(
        gathered(ORDINARY, &same).last().unwrap(),
        &format!("71:{}", started(1))
    );
    let another = format!("40 70:{}", started(7200) - 2);
    assert_eq!(gathered(ORDINARY, &another), gathered(ORDINARY, "40"));
}

#[test]
fn without_the_holder_its_group_is_still_found_but_not_under_a_reused_number() {
    let gone = ORDINARY.replace("   40  OWN   40 S     01:30\n", "");
    let known = format!("40:{}", started(90));
    assert_eq!(
        gathered(&gone, &known),
        each(&[(41, 89), (42, 88), (43, 87), (44, 86)])
    );
    let reused = ORDINARY.replace(
        "   40  OWN   40 S     01:30\n",
        "   40   70   40 S     00:20\n",
    );
    assert_eq!(gathered(&reused, &known), Vec::<String>::new());
}

#[test]
fn x100s_own_group_is_left_out_even_when_a_command_joins_it() {
    let joined = ORDINARY.replace("   42   41   42", "   42   41  OWN");
    assert_eq!(
        gathered(&joined, "40"),
        each(&[(40, 90), (41, 89), (42, 88), (44, 86)])
    );
}

fn without(table: &str, pid: &str) -> String {
    let others = |line: &&str| line.split_ascii_whitespace().next() != Some(pid);
    let lines: Vec<&str> = table.lines().filter(others).collect();
    lines.join("\n")
}

#[test]
fn a_look_that_is_not_whole_changes_nothing() {
    let table = prints(ORDINARY);
    let cut_short = format!("{table}\nexit 1");
    let no_base = prints(&without(ORDINARY, "1"));
    let no_supervisor = prints(&without(ORDINARY, "OWN"));
    let no_child = prints(&without(ORDINARY, "42"));
    let only_the_start = ORDINARY.lines().take(3).collect::<Vec<_>>().join("\n");
    let only_the_start = prints(&only_the_start);
    let negative = prints(&ORDINARY.replace(" 0", " -0"));
    let one_negative = prints(&ORDINARY.replace("01:28", "-01:-28"));
    let looks: [(&str, &[(&str, &str)]); 11] = [
        ("nothing", &[("ps", "exit 0")]),
        ("a failure", &[("ps", "exit 1")]),
        ("words", &[("ps", "echo out of memory")]),
        ("a table cut short by a failure", &[("ps", &cut_short)]),
        ("no process 1", &[("ps", &no_base)]),
        ("no supervisor", &[("ps", &no_supervisor)]),
        ("one that lives is missing", &[("ps", &no_child)]),
        ("only the start of the table", &[("ps", &only_the_start)]),
        ("ages below zero", &[("ps", &negative)]),
        ("one age below zero", &[("ps", &one_negative)]),
        (
            "an awk that fails",
            &[("ps", &table), ("awk", "cat >/dev/null; exit 2")],
        ),
    ];
    let known = format!("40:{} 42:{}", started(90), started(88));
    let mut wrong = Vec::new();
    for (what, tools) in looks {
        let look = look(tools, &known, "40 42");
        if look.whole || look.ours != each(&[(40, 90), (42, 88)]) {
            wrong.push((what, look.whole, look.ours));
        }
    }
    assert_eq!(wrong, vec![]);
}

#[test]
fn a_line_that_means_nothing_is_passed_over() {
    let odd = format!("{ORDINARY}\nps: what is this\n 99\n 46 40 40 S soon\n -1 40 40 S 00:01");
    assert_eq!(gathered(&odd, "40"), gathered(ORDINARY, "40"));
}

#[test]
fn one_that_died_is_let_go() {
    let known = format!("40:{} 45:{} 46:{}", started(90), started(85), started(84));
    assert_eq!(gathered(ORDINARY, &known), gathered(ORDINARY, "40"));
}

#[test]
fn the_holder_is_told_from_one_whose_number_ends_like_its_own() {
    let ends = "kill() { echo \"$@\"; }\n\
                others_are_left() { left=0; ours='140:5 '; }\n\
                left=0 holder=40 ours='140:5 '\nend_the_holder\n\
                echo then\nours='140:5 40:6 '\nend_the_holder";
    assert_eq!(shell(&[], ends), "then\n-KILL 40\n");
}

#[test]
fn nothing_is_counted_as_gone_while_the_holder_could_still_start_it() {
    let looks = "kill() { [ \"$1\" = -0 ] || echo \"$@\"; [ \"$1 $2\" != '-TERM 50' ] || fifty=; }\nsleep() { :; }\n\
                 ready_to_look() { :; }\ntries=3 holder=40 group=40 started=yes knows_all=yes look=0\n\
                 gather() { look=$((look + 1)); case $look in 1) ours='40:1 ' ;; 2) ours='40:1 50:2 ' ;; \
                 3) ours='50:2 ' fifty='50:2 ' ;; *) ours=$fifty ;; esac; }\n\
                 end_it_all stopped\necho \"$word\"";
    assert_eq!(
        shell(&[], looks),
        "-KILL 40\n-KILL 40\n-TERM 50\nover 0 stopped\n"
    );
}

#[test]
fn a_holder_that_will_not_die_leaves_the_count_unknown() {
    let stays = "kill() { :; }\nsleep() { :; }\ngather() { ours='40:1 '; }\n\
                 tries=3 holder=40 group=40 started=yes knows_all=yes\nend_it_all stopped\necho \"$word\"";
    assert_eq!(shell(&[], stays), "over unknown stopped\n");
}

#[test]
fn a_group_that_was_once_empty_is_never_searched_again() {
    let known = format!("40:{}", started(90));
    let gone = ORDINARY.replace("   40  OWN   40 S     01:30\n", "");
    let script = |alive: &str| {
        format!(
            "kill() {{ [ {alive} = yes ]; }}\nexport OWN=$$\nme=$$ base=1 holder=40 group=40 ours='{known}'\n\
             gather\nkill() {{ :; }}\ngather\necho $ours"
        )
    };
    let tools = [("ps", prints(&gone))];
    let tools: Vec<(&str, &str)> = tools.iter().map(|(n, t)| (*n, t.as_str())).collect();
    assert_ne!(shell(&tools, &script("yes")), "\n");
    assert_eq!(shell(&tools, &script("no")), "\n");
}

#[test]
fn the_ticker_does_not_revive_a_group_the_supervisor_saw_empty() {
    let table = prints(&without(ORDINARY, "40"));
    let script = format!(
        "kill() {{ return 1; }}\nexport OWN=$$\nme=$$ base=1 holder=40 group=40 knows_all=yes ours='42:{}'\n\
         gather || exit 1\nholder= group= ours=\nread_list || exit 1\n\
         kill() {{ :; }}\ngather || exit 1\necho \"$holder:$group\" $ours",
        started(88)
    );
    let said = shell(&[("ps", &table)], &script);
    let (saved, ours) = said.split_once(' ').unwrap();
    assert_eq!(saved, "40:");
    let mut found: Vec<_> = ours.split_ascii_whitespace().collect();
    found.sort();
    assert_eq!(found, each(&[(42, 88), (43, 87)]));
}

#[test]
fn the_list_left_for_the_ticker_is_the_last_one_or_none() {
    let table = prints(ORDINARY);
    let leaves = "kill() { [ \"$2\" = -40 ]; }\nexport OWN=$$\nme=$$ base=1 holder=40 group=40 ours=40 knows_all=yes\n\
                  gather\nread -r first group rest <\"$record/list\"\necho \"$first:$group\" $rest\n\
                  ours=\nchmod 500 \"$record\"\ngather\necho \"$(cat \"$record/list\")\"\nchmod 700 \"$record\"\n\
                  knows_all= ours=40\nrm \"$record/list\"\ngather\n[ -e \"$record/list\" ] || echo none";
    let said = shell(&[("ps", &table)], leaves);
    let lines: Vec<&str> = said.lines().collect();
    let mut listed: Vec<&str> = lines[0].split_ascii_whitespace().collect();
    listed.sort();
    let mut all = each(&[(40, 90), (41, 89), (42, 88), (43, 87), (44, 86)]);
    all.insert(0, "40:40".to_owned());
    all.sort();
    assert_eq!(listed, all);
    assert_eq!(lines[1..], ["", "none"]);
}

#[test]
fn a_list_that_could_not_be_written_leaves_nothing_in_what_x100_reads_next() {
    let said = shell(
        &[],
        "trap '' XFSZ\nulimit -f 0\nholder=$$ group= ours=$$ knows_all=yes left_list= base=1\n\
         leave_a_list\nstill_there $$ && echo alive\n[ -s \"$record/list\" ] || echo no list",
    );
    assert_eq!(said, "alive\nno list\n");
}
