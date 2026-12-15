mod common;

use std::fs;

use common::*;
use proptest::prelude::*;
use x100_remote::standin::Standin;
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

            let mut shows = command(&format!("cat <<'x100 end'\n{text}\nx100 end\n: >here"));
            shows.directory = name.parse().unwrap();
            let (outcome, output) = run(&ssh, &target, &shows).await.unwrap();
            assert_eq!(text_of(&output.stdout.bytes), format!("{text}\n"));
            assert_eq!(outcome, Outcome::Exited(0));
            assert!(directory.join("here").exists(), "it did not run in {name:?}");
            assert_eq!(standin.wrong_calls(), Vec::<String>::new());
        });
    }
}
