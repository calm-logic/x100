//! `x100`: the terminal interface. A full screen on the daemon's state through `x100-client`, and
//! single commands for scripts. It holds no state of its own beyond what is open.

mod agent_edits;
mod answers;
pub mod app;
pub mod args;
pub mod cli;
pub mod daemon_settings;
mod draw;
pub mod input;
pub mod integrations;
mod keys;
pub mod logfeed;
pub mod look;
pub mod msg;
pub mod needs;
mod objective_edits;
pub mod page;
mod pages;
mod project_picker;
pub mod remember;
mod review;
pub mod run;
pub mod thread;
pub mod views;
