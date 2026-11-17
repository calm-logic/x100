//! A daemon of another build for the tests of each interface: the one the owner ran on
//! 2026-11-14, whose whole part here is its answer to a hello.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;

/// Answers every hello on `socket` as the build of 2026-11-14 did, until the socket is removed.
pub fn old_daemon(socket: &Path) {
    let listener = UnixListener::bind(socket).expect("the socket is free");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut line = String::new();
            if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let id = serde_json::from_str::<serde_json::Value>(&line).unwrap()["id"].clone();
            let welcome = serde_json::json!({
                "jsonrpc": "2.0", "id": id, "result": {"daemon": "0.0.0", "protocol": 1}
            });
            let _ = writeln!(stream, "{welcome}");
        }
    });
}
