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

fn gathered(table: &str, known: &str, holder: &str) -> Vec<String> {
    let folder = tempfile::tempdir().unwrap();
    let standin = Standin::in_folder(folder.path());
    standin.replace_tool("ps", "sed \"s/OWN/$OWN/g; /^$/d\" \"${0%/*}/table\"");
    std::fs::write(standin.tools().join("table"), table).unwrap();
    let script = format!(
        "{PROCESSES}\nexport OWN=$$\nbase=1 holder={holder} ours='{known}'\ngather\necho \"$ours\""
    );
    let path = format!(
        "{}:{}",
        standin.tools().display(),
        std::env::var("PATH").unwrap()
    );
    let output = Command::new("/bin/sh")
        .args(["-c", &script])
        .env("PATH", path)
        .output()
        .unwrap();
    assert_eq!(text_of(&output.stderr), "");
    let mut found: Vec<String> = text_of(&output.stdout)
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect();
    found.sort();
    found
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
        gathered(ORDINARY, "40", "40"),
        each(&[(40, 90), (41, 89), (42, 88), (43, 87), (44, 86)])
    );
}

#[test]
fn a_process_found_before_is_kept_by_its_start_and_a_reused_number_is_not() {
    let same = format!("40 70:{}", started(7200) + 1);
    assert_eq!(
        gathered(ORDINARY, &same, "40").last().unwrap(),
        &format!("71:{}", started(1))
    );
    let another = format!("40 70:{}", started(7200) - 2);
    assert_eq!(
        gathered(ORDINARY, &another, "40"),
        gathered(ORDINARY, "40", "40")
    );
}

#[test]
fn without_the_holder_its_group_is_still_found_but_not_under_a_reused_number() {
    let gone = ORDINARY.replace("   40  OWN   40 S     01:30\n", "");
    let known = format!("40:{}", started(90));
    assert_eq!(
        gathered(&gone, &known, "40"),
        each(&[(41, 89), (42, 88), (43, 87), (44, 86)])
    );
    let reused = ORDINARY.replace(
        "   40  OWN   40 S     01:30\n",
        "   40   70   40 S     00:20\n",
    );
    assert_eq!(gathered(&reused, &known, "40"), Vec::<String>::new());
}

#[test]
fn x100s_own_group_is_left_out_even_when_a_command_joins_it() {
    let joined = ORDINARY.replace("   42   41   42", "   42   41  OWN");
    assert_eq!(
        gathered(&joined, "40", "40"),
        each(&[(40, 90), (41, 89), (42, 88), (44, 86)])
    );
}

#[test]
fn a_table_that_cannot_be_read_forgets_nothing() {
    assert_eq!(gathered("", "40:5 41:6", "40"), ["40:5", "41:6"]);
}
