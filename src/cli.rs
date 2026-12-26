//! Command-line argument definitions, shell completion generation, and man page
//! rendering for `hudr`.

use std::io::{
    self,
    Write,
};
use std::path::{
    Path,
    PathBuf,
};

use clap::{
    Args,
    CommandFactory,
    Parser,
    Subcommand,
    ValueEnum,
};

use crate::config::ConfigOverrides;
use crate::state::HarnessKind;
use crate::theme::{
    ColorMode,
    IconMode,
};

/// `hudr`'s command line. Its `--help` summary is the package `description` in
/// `Cargo.toml` (`about` with no value), not this comment.
#[derive(Debug, Parser)]
#[command(name = "hudr", version, about, long_about = None)]
pub struct Cli {
    /// Subcommand to run instead of reading harness JSON from stdin.
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Render-mode overrides (used when no subcommand is given).
    #[command(flatten)]
    pub render: RenderArgs,

    /// Emit shell completions to stdout and exit.
    #[arg(long, value_enum, value_name = "SHELL", exclusive = true)]
    pub completions: Option<ShellArg>,

    /// Emit the roff man page to stdout and exit.
    #[arg(long, exclusive = true)]
    pub man: bool,

    /// Write the man pages of hudr and its subcommands into DIR and exit.
    #[arg(long, value_name = "DIR", exclusive = true)]
    pub man_dir: Option<PathBuf>,
}

/// Options that apply when rendering a status bar from stdin JSON.
#[derive(Debug, Default, Clone, Args)]
pub struct RenderArgs {
    /// Path to `hudr` TOML config file (overrides `$HUDR_CONFIG` and XDG path).
    #[arg(short = 'c', long = "config", value_name = "PATH", global = true)]
    pub config: Option<PathBuf>,

    /// Override terminal width in columns.
    #[arg(short = 'w', long = "width", value_name = "COLS")]
    pub width: Option<u16>,

    /// Force a specific harness adapter instead of auto-detecting from JSON.
    #[arg(long, value_enum, default_value_t = HarnessArg::Auto)]
    pub harness: HarnessArg,

    /// Override color output mode (`$NO_COLOR` is honored in `auto`).
    #[arg(long, value_enum, global = true)]
    pub color: Option<ColorArg>,

    /// Override icon glyph set.
    #[arg(long, value_enum, global = true)]
    pub icons: Option<IconsArg>,
}

impl RenderArgs {
    /// This command line as [`ConfigOverrides`], the plain form the library
    /// applies on top of file config.
    pub fn overrides(&self) -> ConfigOverrides {
        ConfigOverrides {
            color: self.color.map(ColorMode::from),
            icons: self.icons.map(IconMode::from),
            harness: self.harness.kind(),
        }
    }
}

/// Top-level subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Generate or sync Codex CLI `[tui].status_line` configuration.
    Codex {
        #[command(subcommand)]
        action: CodexCommand,
    },
    /// Render built-in sample payloads using your live `hudr` configuration.
    Preview {
        /// Render a single harness fixture instead of all sample presets.
        #[arg(long, value_enum)]
        harness: Option<HarnessArg>,

        /// Override preview width in columns.
        #[arg(short = 'w', long = "width", value_name = "COLS")]
        width: Option<u16>,
    },
    /// Validate `hudr` config, test local git discovery, and inspect harness setup.
    Doctor,
}

/// Subcommands under `hudr codex`.
#[derive(Debug, Subcommand)]
pub enum CodexCommand {
    /// Surgically update `[tui].status_line` in Codex `config.toml`.
    Sync {
        /// Target Codex `config.toml` path (overrides `$CODEX_HOME/config.toml`).
        #[arg(long = "codex-config", value_name = "PATH")]
        codex_config: Option<PathBuf>,

        /// Print the updated TOML document to stdout without modifying disk.
        #[arg(long, conflicts_with = "check")]
        dry_run: bool,

        /// Exit non-zero if Codex `config.toml` drifts from `hudr` config.
        #[arg(long)]
        check: bool,
    },
    /// Print the generated Codex `[tui]` status_line snippet to stdout.
    Print {
        /// Print `-c 'tui.status_line=...'` CLI override flags instead of TOML.
        #[arg(long)]
        flags: bool,
    },
}

/// Harness adapter selector.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum HarnessArg {
    #[default]
    Auto,
    Agy,
    Claude,
    Hrdr,
    Codex,
    Generic,
}

impl HarnessArg {
    /// The harness to force for a render, or `None` to auto-detect it from the
    /// payload.
    pub fn kind(self) -> Option<HarnessKind> {
        match self {
            Self::Auto => None,
            Self::Agy => Some(HarnessKind::Antigravity),
            Self::Claude => Some(HarnessKind::Claude),
            Self::Hrdr => Some(HarnessKind::Hrdr),
            Self::Codex => Some(HarnessKind::Codex),
            Self::Generic => Some(HarnessKind::Generic),
        }
    }
}

/// ANSI color emission mode override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorArg {
    Auto,
    Always,
    #[value(name = "256")]
    Ansi256,
    Never,
}

impl From<ColorArg> for ColorMode {
    fn from(arg: ColorArg) -> Self {
        match arg {
            ColorArg::Auto => Self::Auto,
            ColorArg::Always => Self::Always,
            ColorArg::Ansi256 => Self::Ansi256,
            ColorArg::Never => Self::Never,
        }
    }
}

/// Icon set override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum IconsArg {
    Nerd,
    Unicode,
    Ascii,
    None,
}

impl From<IconsArg> for IconMode {
    fn from(arg: IconsArg) -> Self {
        match arg {
            IconsArg::Nerd => Self::Nerd,
            IconsArg::Unicode => Self::Unicode,
            IconsArg::Ascii => Self::Ascii,
            IconsArg::None => Self::None,
        }
    }
}

/// Supported completion target shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ShellArg {
    Bash,
    Zsh,
    Fish,
    Powershell,
    Elvish,
    Nushell,
}

impl Cli {
    /// Reject combinations clap's `exclusive = true` does not catch on its own
    /// (`--completions`, `--man` or `--man-dir` combined with a subcommand).
    ///
    /// # Errors
    ///
    /// An [`ArgumentConflict`] naming the flag, for such a combination.
    ///
    /// [`ArgumentConflict`]: clap::error::ErrorKind::ArgumentConflict
    pub fn validate(&self) -> Result<(), clap::Error> {
        if self.command.is_some() {
            for (given, flag) in [
                (self.completions.is_some(), "--completions <SHELL>"),
                (self.man, "--man"),
                (self.man_dir.is_some(), "--man-dir <DIR>"),
            ] {
                if given {
                    return Err(Self::command().error(
                        clap::error::ErrorKind::ArgumentConflict,
                        format!("the argument '{flag}' cannot be used with a subcommand"),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Write shell completion definitions for `shell` to `out`.
///
/// # Errors
///
/// None: a failure to write panics.
///
/// # Panics
///
/// If writing to `out` fails, since `clap_complete::generate` does.
pub fn write_completions(shell: ShellArg, out: &mut impl Write) -> io::Result<()> {
    let mut cmd = Cli::command();
    match shell {
        ShellArg::Bash => {
            clap_complete::generate(clap_complete::Shell::Bash, &mut cmd, "hudr", out)
        }
        ShellArg::Zsh => clap_complete::generate(clap_complete::Shell::Zsh, &mut cmd, "hudr", out),
        ShellArg::Fish => {
            clap_complete::generate(clap_complete::Shell::Fish, &mut cmd, "hudr", out)
        }
        ShellArg::Powershell => {
            clap_complete::generate(clap_complete::Shell::PowerShell, &mut cmd, "hudr", out)
        }
        ShellArg::Elvish => {
            clap_complete::generate(clap_complete::Shell::Elvish, &mut cmd, "hudr", out)
        }
        ShellArg::Nushell => {
            clap_complete::generate(clap_complete_nushell::Nushell, &mut cmd, "hudr", out)
        }
    }
    Ok(())
}

/// Write the roff man page `hudr.1`, as [`write_man_dir`] writes it, to `out`.
///
/// # Errors
///
/// If writing to `out` fails.
pub fn write_man(out: &mut impl Write) -> io::Result<()> {
    // No `help` subcommand, as in `generate_to`: it has no page to point at.
    let man = clap_mangen::Man::new(Cli::command().disable_help_subcommand(true));
    man.render(out)
}

/// Write the man page of `hudr` and of each of its subcommands into `dir`,
/// which must exist: `hudr.1`, `hudr-codex.1`, `hudr-codex-sync.1` and so on.
///
/// # Errors
///
/// If a page cannot be created or written, as in a `dir` that does not exist.
/// The pages before it stay.
pub fn write_man_dir(dir: &Path) -> io::Result<()> {
    clap_mangen::generate_to(Cli::command(), dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clap_command_debug_assertions_pass() {
        Cli::command().debug_assert();
    }

    #[test]
    fn completions_and_man_emit_non_empty_output() {
        for shell in [
            ShellArg::Bash,
            ShellArg::Zsh,
            ShellArg::Fish,
            ShellArg::Powershell,
            ShellArg::Elvish,
            ShellArg::Nushell,
        ] {
            let mut buf = Vec::new();
            write_completions(shell, &mut buf).unwrap();
            assert!(!buf.is_empty(), "empty completion output for {shell:?}");
        }

        let mut man_buf = Vec::new();
        write_man(&mut man_buf).unwrap();
        let man_text = String::from_utf8(man_buf).unwrap();
        assert!(man_text.contains(".TH hudr 1"), "missing roff header");
    }

    #[test]
    fn completions_and_man_are_mutually_exclusive_with_other_args() {
        assert!(Cli::try_parse_from(["hudr", "--completions", "bash", "--man"]).is_err());
        assert!(Cli::try_parse_from(["hudr", "--man", "--width", "80"]).is_err());
        assert!(Cli::try_parse_from(["hudr", "--man-dir", "d", "--man"]).is_err());
        assert!(Cli::try_parse_from(["hudr", "--man-dir", "d", "--completions", "bash"]).is_err());
        assert!(Cli::try_parse_from(["hudr", "--man-dir", "d", "--width", "80"]).is_err());

        let with_subcmd = Cli::try_parse_from(["hudr", "--completions", "bash", "doctor"]).unwrap();
        assert!(with_subcmd.validate().is_err());

        let man_with_subcmd = Cli::try_parse_from(["hudr", "--man", "doctor"]).unwrap();
        assert!(man_with_subcmd.validate().is_err());

        let man_dir_with_subcmd =
            Cli::try_parse_from(["hudr", "--man-dir", "d", "doctor"]).unwrap();
        assert!(man_dir_with_subcmd.validate().is_err());

        let global_cfg = Cli::try_parse_from(["hudr", "--config", "a.toml", "doctor"]).unwrap();
        assert!(global_cfg.validate().is_ok());
        assert_eq!(global_cfg.render.config, Some(PathBuf::from("a.toml")));

        assert!(
            Cli::try_parse_from(["hudr", "codex", "sync", "--dry-run", "--check"]).is_err(),
            "--dry-run and --check must be mutually exclusive"
        );
    }
}
