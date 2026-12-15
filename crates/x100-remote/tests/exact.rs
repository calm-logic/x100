mod common;

use std::fs;

use common::*;
use proptest::prelude::*;
use x100_remote::standin::{Standin, quoted};
use x100_remote::{Address, Outcome, Ssh};

fn awkward() -> impl Strategy<Value = String> {
    let any_text = any::<char>()
        .prop_filter("no NUL", |c| *c != '\0')
        .prop_map(String::from);
    let piece = prop_oneof![known_to_be_awkward(), any_text];
    proptest::collection::vec(piece, 1..12).prop_map(|pieces| pieces.concat())
}

fn awkward_name() -> impl Strategy<Value = String> {
    proptest::collection::vec(known_to_be_awkward(), 1..8)
        .prop_map(|pieces| pieces.concat().replace('/', "|"))
        .prop_filter("a name of its own", |name| name != "." && name != "..")
}

fn known_to_be_awkward() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("'".to_owned()),
        Just("\"".to_owned()),
        Just("\n".to_owned()),
        Just("$HOME".to_owned()),
        Just("$(id)".to_owned()),
        Just("`id`".to_owned()),
        Just("\\".to_owned()),
        Just("--".to_owned()),
        Just("!".to_owned()),
        Just("~".to_owned()),
        Just("%s*?[a]{b,c}".to_owned()),
        Just("\r\t\u{1}\u{1e}\u{7f}".to_owned()),
        "[ -~]{1,6}",
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    #[test]
    fn the_command_and_its_directory_reach_the_shell_exactly(text in awkward(), name in awkward_name()) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let folder = tempfile::tempdir().unwrap();
            let standin = Standin::in_folder(&folder.path().join("mac"));
            let ssh = Ssh::open(&folder.path().join("data")).unwrap().with_programs(standin.programs());
            let address = Address { host: "mini".parse().unwrap(), user: None, port: None };
            let target = confirmed(&ssh, address).await;
            let directory = standin.home().join(&name);
            fs::create_dir(&directory).unwrap();

            let mut shows = command(&format!("printf '%s\\n' {}\n: >here", quoted(&text)));
            shows.directory = name.parse().unwrap();
            let (outcome, output) = run(&ssh, &target, &shows).await.unwrap();
            assert_eq!(output.stdout.bytes, format!("{text}\n").as_bytes());
            assert_eq!(outcome, Outcome::Exited(0));
            assert!(directory.join("here").exists(), "it did not run in {name:?}");
            assert_eq!(standin.wrong_calls(), Vec::<String>::new());
        });
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quoted_here_document_preserves_unicode_and_shell_punctuation() {
    let mac = Mac::new().await;
    let body = "x¡ it's \"$HOME\" $(id) \\\nsecond line\n";
    let shows = command(&format!("cat <<'END'\n{body}END\n"));
    let (outcome, output) = run(&mac.ssh, &mac.target, &shows).await.unwrap();
    assert_eq!(outcome, Outcome::Exited(0));
    assert_eq!(output.stdout.bytes, body.as_bytes());
}

fn command_that_may_start_like_an_option() -> impl Strategy<Value = String> {
    let start = prop_oneof![
        Just("-"),
        Just("--"),
        Just("+"),
        Just("-c"),
        Just("-x"),
        Just("+e"),
        Just("-o"),
        Just("-s"),
        Just("")
    ];
    let piece = prop_oneof![
        Just(" "),
        Just("\n"),
        Just("; "),
        Just(" | cat"),
        Just(" || "),
        Just("echo hi"),
        Just("echo -n 'a  b'"),
        Just("\"$(echo sub)\""),
        Just("c"),
        Just("-"),
        Just("# note"),
        Just("false"),
        Just("exit 3"),
        Just("'"),
        Just("\\"),
        Just("é")
    ];
    (start, proptest::collection::vec(piece, 0..6))
        .prop_map(|(start, pieces)| format!("{start}{}", pieces.concat()))
        .prop_filter("a command is not empty", |text| !text.is_empty())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn a_command_does_what_a_script_of_the_same_text_does(text in command_that_may_start_like_an_option()) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let mac = Mac::new().await;
            let script = mac.folder.path().join("script");
            fs::write(&script, &text).unwrap();
            let expected = std::process::Command::new("/bin/sh")
                .arg(&script)
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            let (outcome, output) = run(&mac.ssh, &mac.target, &command(&text)).await.unwrap();
            assert_eq!(text_of(&output.stdout.bytes), text_of(&expected.stdout));
            let Outcome::Exited(code) = outcome else {
                panic!("{outcome:?}");
            };
            let the_shells_own_error = expected.status.code() == Some(2);
            if the_shells_own_error {
                assert_ne!(code, 0);
            } else {
                assert_eq!(Some(i32::from(code)), expected.status.code());
            }
        });
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_starts_like_an_option_is_a_command() {
    let mac = Mac::new().await;
    for text in ["-x echo no", "+x echo no", "-c 'echo no'", "--", "-"] {
        let (outcome, output) = run(&mac.ssh, &mac.target, &command(text)).await.unwrap();
        assert_eq!(outcome, Outcome::Exited(127), "{text}");
        assert_eq!(text_of(&output.stdout.bytes), "", "{text}");
    }
}
