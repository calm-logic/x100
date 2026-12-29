#[path = "../tests/stored_logs/fixture.rs"]
mod fixture;

use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [kept, to] = args.as_slice() else {
        eprintln!("usage: save_stored_log KEPT FIXTURE");
        std::process::exit(2);
    };
    let roots: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kept.join("kept.json")).unwrap()).unwrap();
    let env_dir = PathBuf::from(roots["env_dir"].as_str().expect("the test's directory"));
    let target = env_dir.parent().and_then(Path::parent).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = source.canonicalize().unwrap();
    let mut rename: Vec<(String, String)> = vec![
        (text(&env_dir), "/work/test".into()),
        (text(target), "/work/target".into()),
        (text(&source), "/work/x100".into()),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        rename.push((text(Path::new(&home)), "/home/builder".into()));
    }
    let clipped: Vec<(String, String)> = rename
        .iter()
        .flat_map(|(from, to)| {
            from.char_indices()
                .map(|(i, _)| i)
                .filter(|&i| i >= MIN_CLIPPED)
                .map(move |i| (format!("{}…", &from[..i]), format!("{to}…")))
        })
        .collect();
    rename.extend(clipped);
    rename.extend(own_address().map(|ip| (ip.to_string(), "10.0.0.2".into())));
    let host = nix::unistd::gethostname().unwrap_or_default();
    let host = host.to_string_lossy();
    if !["", "x100"].contains(&&*host) {
        rename.push((host.into_owned(), "computer".into()));
    }
    rename.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));

    fixture::dump(kept, to, &rename);

    let replayed = tempfile::tempdir().unwrap();
    fixture::restore(to, replayed.path());
    let facts = fixture::facts(replayed.path()).unwrap_or_else(|e| panic!("{e}"));
    let text = serde_json::to_string_pretty(&facts).unwrap() + "\n";
    std::fs::write(to.join(fixture::FACTS), text).unwrap();
    println!("saved {}", to.display());
}

const MIN_CLIPPED: usize = 6;

fn own_address() -> Option<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect("192.0.2.1:9").ok()?;
    Some(probe.local_addr().ok()?.ip())
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
