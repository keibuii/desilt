//! Every command on a made-up home, to try the ones that remove something as well.
//! `scripts/demo.sh` runs it, and `docs/demo.md` says what to try.
//!
//! It removes nothing outside of that home, which is one fixed folder inside `target`. The tools
//! are made up too, and `clean` always deletes, as macOS would move the files to the real Trash.

#[cfg(target_os = "macos")]
mod caches;
#[cfg(target_os = "macos")]
mod home;
#[cfg(target_os = "macos")]
mod program;
#[cfg(target_os = "macos")]
mod projects;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod tests_projects;

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    program::main()
}

/// The program has nothing to show elsewhere yet.
#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::FAILURE
}
