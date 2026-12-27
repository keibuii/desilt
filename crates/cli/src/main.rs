//! Command-line entry point. Only reads the environment and wires the other crates together.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    macos::main()
}

/// There is nothing to clean elsewhere yet.
#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "macos")]
mod macos {
    use std::env;
    use std::io::{self, IsTerminal};
    use std::path::PathBuf;
    use std::process::ExitCode;

    use clap::Parser;
    use desilt::args::Args;
    use desilt::prompt::Terminal;
    use desilt::{App, AppError, Console, render};
    use desilt_core::ports::PortError;
    use desilt_core::rule;
    use desilt_platform::MacPlatform;

    pub(super) fn main() -> ExitCode {
        let args = match Args::try_parse() {
            Ok(args) => args,
            Err(error) => return refused(&error),
        };
        match start(args) {
            Ok(code) => code,
            Err(error) => failed(&error),
        }
    }

    fn start(args: Args) -> Result<ExitCode, AppError> {
        let app = App {
            rules: rule::embedded(),
            project_rules: rule::embedded_projects(),
            platform: platform().map_err(AppError::Platform)?,
        };
        let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
        let mut console = Console {
            out: &mut io::stdout().lock(),
            interactive,
            prompt: &mut Terminal,
        };
        desilt::run(args, &app, &mut console)
    }

    /// The platform of the home and the search path that the environment names.
    fn platform() -> Result<MacPlatform, PortError> {
        let home = env::var_os("HOME").filter(|home| !home.is_empty());
        let home = home.ok_or_else(|| PortError::Other(render::home_not_set()))?;
        let home = PathBuf::from(home);
        let search_path = env::var_os("PATH").unwrap_or_default();
        MacPlatform::new(&home, search_path)
            .map_err(|error| PortError::Other(render::unusable_home(&home, &error)))
    }

    /// Help and version come this way too.
    fn refused(error: &clap::Error) -> ExitCode {
        // There is nowhere left to say that printing failed.
        let _ = error.print();
        ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2))
    }

    fn failed(error: &AppError) -> ExitCode {
        let code = match error {
            // Whoever reads has seen enough, as `head` does.
            AppError::Output(cause) if cause.kind() == io::ErrorKind::BrokenPipe => {
                return ExitCode::SUCCESS;
            }
            AppError::Usage(_) => 2,
            AppError::Platform(_)
            | AppError::Unshown(_)
            | AppError::Prompt(_)
            | AppError::TooSmall
            | AppError::Tool(_)
            | AppError::Writers(_)
            | AppError::Output(_) => 1,
        };
        // There is nowhere left to say that printing failed.
        let _ = render::error(&mut io::stderr(), error);
        ExitCode::from(code)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn binary_name_matches_the_app_name() {
        assert_eq!(env!("CARGO_BIN_NAME"), desilt_core::APP_NAME);
    }
}
