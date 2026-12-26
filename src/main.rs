#![forbid(unsafe_code)]

use std::io::{
    self,
    IsTerminal,
    Write,
};
use std::path::Path;
use std::process::ExitCode;
use std::time::{
    SystemTime,
    UNIX_EPOCH,
};

use clap::{
    CommandFactory,
    Parser,
};
use hudr::cli::{
    Cli,
    CodexCommand,
    Command,
    HarnessArg,
    RenderArgs,
    write_completions,
    write_man,
    write_man_dir,
};
use hudr::codex::{
    self,
    SyncMode,
    SyncOutcome,
};
use hudr::config::Config;
use hudr::{
    doctor,
    logfile,
    paths,
    preview,
};

fn run_render(args: &RenderArgs) -> ExitCode {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        let _ = writeln!(
            io::stderr(),
            "hudr reads harness JSON from stdin; run 'hudr preview' or 'hudr --help'"
        );
        return ExitCode::from(2);
    }

    // Nothing reaches stderr and the exit status is always success: a harness
    // may mishandle stderr, and Antigravity CLI turns the statusline off after
    // repeated failures. Problems go to the log instead.
    let mut stdout = io::stdout().lock();
    for problem in hudr::run_render_best_effort(stdin.lock(), &mut stdout, args) {
        log(&problem);
    }
    ExitCode::SUCCESS
}

/// Whether `err` is a render command line clap rejected, rather than `--help`
/// or `--version` (which clap reports as errors too) or a misspelled
/// subcommand. clap reports any stray word as an unknown subcommand, so only
/// one close to a real subcommand name (clap suggests it) counts as a typo.
fn is_misuse(err: &clap::Error) -> bool {
    use clap::error::{
        ContextKind,
        ErrorKind,
    };
    match err.kind() {
        ErrorKind::DisplayHelp
        | ErrorKind::DisplayVersion
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => false,
        ErrorKind::InvalidSubcommand => err.get(ContextKind::SuggestedSubcommand).is_none(),
        _ => true,
    }
}

/// Whether the command line asked for a render: it names no subcommand and
/// none of `--completions`, `--man` and `--man-dir`. Conservative, so a flag
/// value that happens to spell a subcommand name counts as one.
fn meant_as_render() -> bool {
    let cmd = Cli::command();
    let names: Vec<&str> = cmd
        .get_subcommands()
        .flat_map(|sub| std::iter::once(sub.get_name()).chain(sub.get_all_aliases()))
        .chain(["help"])
        .collect();
    std::env::args_os().skip(1).all(|arg| {
        let arg = arg.to_string_lossy();
        !names.contains(&arg.as_ref())
            && !["--completions", "--man", "--man-dir"]
                .iter()
                .any(|flag| arg == *flag || arg.starts_with(&format!("{flag}=")))
    })
}

/// Best effort: append `message` to the log at [`paths::hudr_log_path`]. A
/// log that cannot be written must not cost the status bar.
fn log(message: &str) {
    let Some(path) = paths::hudr_log_path() else {
        return;
    };
    // A clock set before 1970 is logged as 1970.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = logfile::append(&path, message, now);
}

/// The config for a subcommand. This prints an error itself, so the caller only
/// has to exit with a failure.
fn load_config(args: &RenderArgs) -> Result<Config, ExitCode> {
    let cfg_path = paths::hudr_config_path(args.config.as_deref());
    match Config::load_from(cfg_path.as_deref()) {
        Ok((mut cfg, _)) => {
            cfg.apply_overrides(&args.overrides());
            Ok(cfg)
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "hudr: {err}");
            Err(ExitCode::FAILURE)
        }
    }
}

fn run_subcommand(cmd: Command, render_args: &RenderArgs) -> ExitCode {
    match cmd {
        Command::Codex { action } => run_codex(action, render_args),
        Command::Preview { harness, width } => run_preview(harness, width, render_args),
        Command::Doctor => run_doctor(render_args),
    }
}

fn run_codex(action: CodexCommand, render_args: &RenderArgs) -> ExitCode {
    let Ok(cfg) = load_config(render_args) else {
        return ExitCode::FAILURE;
    };
    let mut stdout = io::stdout().lock();
    match action {
        CodexCommand::Print { flags } => run_codex_print(&cfg, flags, &mut stdout),
        CodexCommand::Sync {
            codex_config,
            dry_run,
            check,
        } => {
            let mode = if check {
                SyncMode::Check
            } else if dry_run {
                SyncMode::DryRun
            } else {
                SyncMode::Write
            };
            run_codex_sync(&cfg, codex_config.as_deref(), mode, &mut stdout)
        }
    }
}

fn run_codex_print(cfg: &Config, flags: bool, stdout: &mut impl Write) -> ExitCode {
    let spec = codex::build_codex_status_line(cfg);
    let text = if flags {
        codex::format_cli_flags(&spec)
    } else {
        codex::format_toml_snippet(&spec)
    };
    if let Err(err) = stdout.write_all(text.as_bytes()) {
        let _ = writeln!(io::stderr(), "hudr: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run_codex_sync(
    cfg: &Config,
    codex_config: Option<&Path>,
    mode: SyncMode,
    stdout: &mut impl Write,
) -> ExitCode {
    let Some(target) = paths::codex_config_path(codex_config) else {
        let _ = writeln!(
            io::stderr(),
            "hudr: {}",
            codex::CodexError::MissingTargetPath
        );
        return ExitCode::FAILURE;
    };
    match codex::sync_codex_config(cfg, &target, mode, stdout) {
        Ok(SyncOutcome::DryRun) => ExitCode::SUCCESS,
        // `Updated` and `UpToDate`: the config is already as asked, so a message
        // that cannot be printed is not a failure.
        Ok(SyncOutcome::Updated(p)) => {
            let _ = writeln!(stdout, "synced Codex status_line -> {}", p.display());
            ExitCode::SUCCESS
        }
        Ok(SyncOutcome::UpToDate(p)) => {
            let _ = writeln!(stdout, "Codex status_line up to date: {}", p.display());
            ExitCode::SUCCESS
        }
        Ok(SyncOutcome::Drifted(reason)) => {
            let _ = writeln!(io::stderr(), "hudr: Codex config drifted: {reason}");
            ExitCode::FAILURE
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "hudr: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_preview(
    harness: Option<HarnessArg>,
    width: Option<u16>,
    render_args: &RenderArgs,
) -> ExitCode {
    let Ok(cfg) = load_config(render_args) else {
        return ExitCode::FAILURE;
    };
    let mut stdout = io::stdout().lock();
    if let Err(err) = preview::run_preview(&cfg, harness, width.or(render_args.width), &mut stdout)
    {
        let _ = writeln!(io::stderr(), "hudr: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run_doctor(render_args: &RenderArgs) -> ExitCode {
    let mut stdout = io::stdout().lock();
    match doctor::run_doctor(render_args.config.as_deref(), &mut stdout) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            let _ = writeln!(io::stderr(), "hudr: {err}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    // Fast path: when invoked with no arguments by a harness statusline hook,
    // skip building the clap command tree altogether.
    if std::env::args_os().len() == 1 {
        return run_render(&RenderArgs::default());
    }

    let cli = match Cli::try_parse().and_then(|cli| cli.validate().map(|()| cli)) {
        Ok(cli) => cli,
        // A harness pipes its payload in and must not see a failing
        // statusline over flags it was set up with wrong: log them and render
        // with the default arguments. A person at a terminal, and any other
        // command (a subcommand, `--completions`, `--man`, `--man-dir`), gets
        // the error.
        Err(err) if !io::stdin().is_terminal() && is_misuse(&err) && meant_as_render() => {
            log(&format!(
                "invalid command line: {}; rendered with the default arguments",
                err.to_string().trim_end()
            ));
            return run_render(&RenderArgs::default());
        }
        Err(err) => err.exit(),
    };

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

    if let Some(dir) = &cli.man_dir {
        if let Err(err) = write_man_dir(dir) {
            let _ = writeln!(
                io::stderr(),
                "hudr: failed to write man pages to {}: {err}",
                dir.display()
            );
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(cmd) = cli.command {
        return run_subcommand(cmd, &cli.render);
    }

    run_render(&cli.render)
}
