mod common;

use std::process::Command;

use common::*;
use x100_remote::standin::Standin;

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
    let output = Command::new("/bin/sh")
        .args(["-c", &format!("{PROCESSES}\n{script}")])
        .env("PATH", path)
        .output()
        .unwrap();
    text_of(&output.stdout)
}

fn look(tools: &[(&str, &str)], known: &str, alive: &str) -> Look {
    let said = shell(
        tools,
        &format!(
            "kill() {{ case ' {alive} ' in *\" $2 \"*) ;; *) return 1 ;; esac; }}\n\
             export OWN=$$\nme=$$ base=1 holder=40 ours='{known}'\n\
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
    let ends = "kill() { echo \"$@\"; }\nend_the_others() { left=0; }\nwrite_down() { :; }\n\
                holder=40 ours='140:5 '\nend_it_all stopped\n\
                echo then\nours='140:5 40:6 '\nend_it_all stopped";
    assert_eq!(shell(&[], ends), "then\n-KILL 40\n");
}
