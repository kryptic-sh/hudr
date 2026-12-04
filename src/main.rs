#![forbid(unsafe_code)]

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clap::Parser;
use hudr::cli::{Cli, Command, RenderArgs, write_completions, write_man};

fn run_render(args: &RenderArgs) -> ExitCode {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        let _ = writeln!(
            io::stderr(),
            "hudr reads harness JSON from stdin; run 'hudr preview' or 'hudr --help'"
        );
        return ExitCode::from(2);
    }

    let mut stdout = io::stdout().lock();
    if let Err(err) = hudr::run_render_from_reader(stdin.lock(), &mut stdout, args) {
        let _ = writeln!(io::stderr(), "hudr: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    // Fast path: when invoked with no arguments by a harness statusline hook,
    // skip building the clap command tree altogether.
    if std::env::args_os().len() == 1 {
        return run_render(&RenderArgs::default());
    }

    let cli = Cli::parse();
    if let Err(err) = cli.validate() {
        err.exit();
    }

    if let Some(shell) = cli.completions {
        let mut stdout = io::stdout().lock();
        if let Err(err) = write_completions(shell, &mut stdout) {
            let _ = writeln!(io::stderr(), "hudr: failed to write completions: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if cli.man {
        let mut stdout = io::stdout().lock();
        if let Err(err) = write_man(&mut stdout) {
            let _ = writeln!(io::stderr(), "hudr: failed to write man page: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(cmd) = cli.command {
        let name = match cmd {
            Command::Codex { .. } => "codex",
            Command::Preview { .. } => "preview",
            Command::Doctor => "doctor",
        };
        let _ = writeln!(
            io::stderr(),
            "hudr: '{name}' is not implemented yet (planned for Phase 04)"
        );
        return ExitCode::FAILURE;
    }

    run_render(&cli.render)
}
