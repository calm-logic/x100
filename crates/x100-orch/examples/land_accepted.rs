//! The one-off transition to landings on main: lands on main, through the landing guard, every
//! accepted task whose work is not there yet, and lists the rest for the builder. Run it with
//! the daemon stopped, then delete it in the next change:
//!
//! ```sh
//! cargo run -p x100-orch --example land_accepted -- \
//!     ~/.local/share/x100/projects/<project>/store.sqlite /path/to/the/project
//! ```
//!
//! It reads the project's log read-only. It moves main in the repository named, so a dry run
//! points it at a clone of the project with its branches.

use std::path::PathBuf;

use x100_core::fold::ProjectState;
use x100_orch::{Transitioned, land_accepted};
use x100_store::Git;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(store), Some(repo)) = (args.next(), args.next()) else {
        eprintln!("usage: land_accepted <store.sqlite> <repository>");
        std::process::exit(2);
    };
    let state: ProjectState = match x100_store::fold_read_only(&PathBuf::from(store)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("could not read the project's log: {e}");
            std::process::exit(1);
        }
    };
    let git = Git::new(PathBuf::from(repo));
    let scratch = std::env::temp_dir().join(format!("x100-land-accepted-{}", std::process::id()));
    let done = land_accepted(&state, &git, &scratch);
    for d in &done {
        println!("{d}");
    }
    let count = |f: fn(&Transitioned) -> bool| done.iter().filter(|d| f(d)).count();
    println!(
        "{} landed, {} already on main, {} listed for the builder",
        count(|d| matches!(d, Transitioned::Landed { .. })),
        count(|d| matches!(d, Transitioned::OnMain { .. })),
        count(|d| matches!(d, Transitioned::Listed { .. })),
    );
}
