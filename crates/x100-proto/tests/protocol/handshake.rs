//! The handshake that keeps two builds from talking: the build id covers the sources it claims
//! to, the version changes with the handshake's shape, and each side's reading of the other.

#[path = "../../build_id.rs"]
mod build_id;

use std::path::Path;

use serde_json::{Value, json};
use x100_proto::handshake::{Side, check_hello, welcome};
use x100_proto::{BUILD, ErrorCode, Hello, Mismatch, PROTOCOL_VERSION, Welcome};

#[test]
fn the_build_id_is_the_hash_of_the_sources_as_they_are_now() {
    let now = build_id::build_id(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(
        BUILD, now,
        "build.rs did not run again after a source changed"
    );
    let files = build_id::sources(Path::new(env!("CARGO_MANIFEST_DIR")));
    for covered in [
        "x100-core/src/event/project.rs",
        "x100-proto/src/types/daemon.rs",
    ] {
        assert!(
            files.iter().any(|f| f.ends_with(covered)),
            "{covered} is not in the build id"
        );
    }
}

/// Sorted: the workspace may build serde_json with `preserve_order`, which keeps field order.
fn keys(v: Value) -> Vec<String> {
    let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

#[test]
fn the_handshake_is_the_shape_its_version_names() {
    let hello = Hello {
        client: "x100".into(),
        protocol: PROTOCOL_VERSION,
        build: BUILD.into(),
        replace_if_idle: false,
    };
    let shapes = (
        PROTOCOL_VERSION,
        keys(serde_json::to_value(hello).unwrap()),
        keys(serde_json::to_value(welcome()).unwrap()),
    );
    // A build reads another's hello and welcome only as far as `protocol` and `build`, so their
    // shape is the one thing every build must agree on. If this fails, raise PROTOCOL_VERSION and
    // write the new shape here.
    assert_eq!(
        shapes,
        (
            3,
            vec![
                "build".into(),
                "client".into(),
                "protocol".into(),
                "replace_if_idle".into(),
            ],
            vec![
                "build".into(),
                "pid".into(),
                "protocol".into(),
                "replacing".into(),
            ],
        )
    );
}

#[test]
fn the_daemon_reads_any_builds_hello_and_refuses_another_build_with_its_welcome() {
    let ours = json!({"client": "x100", "protocol": PROTOCOL_VERSION, "build": BUILD});
    assert_eq!(check_hello(&ours), Ok(()));

    // A client from before builds were compared, and one of this protocol but another build.
    for theirs in [
        json!({"client": "x100-app", "protocol": 1}),
        json!({"client": "x100-app", "protocol": PROTOCOL_VERSION, "build": "000000000000"}),
    ] {
        let refused = check_hello(&theirs).unwrap_err();
        assert_eq!(refused.code, ErrorCode::UnsupportedProtocol);
        assert!(refused.message.contains(BUILD), "{}", refused.message);
        let data: Welcome = serde_json::from_value(*refused.data.unwrap()).unwrap();
        assert_eq!(
            (data.protocol, data.build),
            (PROTOCOL_VERSION, BUILD.into())
        );
    }
}

#[test]
fn a_client_names_both_builds_and_what_to_do() {
    assert_eq!(
        Mismatch::of_daemon(&serde_json::to_value(welcome()).unwrap()),
        None
    );

    // The daemon the owner ran on 2026-11-14 answered this.
    let old = Mismatch::of_daemon(&json!({"protocol": 1, "daemon": "0.0.0"})).unwrap();
    assert_eq!(
        old.to_string(),
        format!(
            "this x100 is build {BUILD} and the daemon is a build of protocol 1, from before \
             builds were compared, and they must be the same build: stop the daemon (x100d) and \
             start x100 again, which starts the daemon built with it"
        )
    );

    let other = Mismatch::of_daemon(
        &json!({"protocol": PROTOCOL_VERSION, "build": "000000000000", "pid": 4242}),
    )
    .unwrap();
    assert_eq!(other.daemon_pid, Some(4242));
    let text = other.to_string();
    assert!(
        text.contains(&format!("this x100 is build {BUILD}"))
            && text.contains("the daemon is build 000000000000")
            && text.contains("stop the daemon (kill 4242)")
            && text.contains("or use the x100 built with the daemon"),
        "{text}"
    );

    let busy = Mismatch::of_daemon(&json!({
        "protocol": PROTOCOL_VERSION,
        "build": "000000000000",
        "pid": 4242,
        "busy": "1 other client connected"
    }))
    .unwrap();
    assert_eq!(busy.busy.as_deref(), Some("1 other client connected"));
    assert!(
        busy.to_string()
            .contains("not restarted automatically because 1 other client connected"),
        "{busy}"
    );

    let newer = Mismatch::of_daemon(&json!({"protocol": PROTOCOL_VERSION + 1, "build": "x"}));
    assert!(
        newer
            .unwrap()
            .to_string()
            .contains("use the x100 built with the daemon, or stop the daemon (x100d)")
    );
    assert_eq!(Side::read(&json!({})).protocol, 0);
}
