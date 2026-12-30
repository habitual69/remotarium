//! Remotarium without a window, for servers.
use remotarium_app::{peek::worker, remote::terminal};
use std::process::ExitCode;

/// Limits the memory of the helper that reads files for the preview, and nothing else.
#[global_allocator]
static MEMORY: worker::Limited = worker::Limited;

fn main() -> ExitCode {
    if worker::serve() {
        return ExitCode::SUCCESS;
    }
    terminal::main()
}
