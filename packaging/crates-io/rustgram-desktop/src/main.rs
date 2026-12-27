//! Installs and starts Rustgram, an unofficial Telegram desktop client. See README.md.

mod install;
mod net;
#[cfg(test)]
mod tests;
mod unpack;

use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use install::{Installer, Platform};

/// The errors are only ever shown to a person.
type Result<T> = std::result::Result<T, String>;

const RELEASES_PAGE: &str = "https://github.com/murmaider227/rustgram/releases";

const HELP: &str = "\
Installs and starts Rustgram, an unofficial Telegram desktop client.
It is not made or endorsed by Telegram.

Usage: rustgram-desktop [command]

Commands:
  (none)             install Rustgram if it is missing, then start it;
                     what follows `--` goes to Rustgram
  install            download, check and unpack the newest release
  update             replace the installed version with the newest release
  path               print the folder Rustgram is installed in
  uninstall [--yes]  remove that folder; --yes does not ask

  -V, --version      print the version of this installer
  -h, --help         print this text

Your Rustgram profile (login, settings) is never touched.
Releases: https://github.com/murmaider227/rustgram/releases";

#[derive(Debug, PartialEq)]
enum Action {
    Start(Vec<OsString>),
    Install,
    Update,
    Path,
    Uninstall { yes: bool },
    Version,
    Help,
}

fn parse(args: &[OsString]) -> Result<Action> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(Action::Start(Vec::new()));
    };
    let action = match (first.to_str(), rest) {
        (Some("--"), _) => Action::Start(rest.to_vec()),
        (Some("install"), []) => Action::Install,
        (Some("update"), []) => Action::Update,
        (Some("path"), []) => Action::Path,
        (Some("uninstall"), []) => Action::Uninstall { yes: false },
        (Some("uninstall"), [yes]) if yes == "--yes" => Action::Uninstall { yes: true },
        (Some("--version" | "-V"), []) => Action::Version,
        (Some("--help" | "-h"), []) => Action::Help,
        _ => {
            let line: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
            return Err(format!("unknown arguments: {}", line.join(" ")));
        }
    };
    Ok(action)
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let action = match parse(&args) {
        Ok(action) => action,
        Err(e) => {
            eprintln!("error: {e}\nSee `rustgram-desktop --help`.");
            return ExitCode::from(2);
        }
    };
    match run(action) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(action: Action) -> Result<ExitCode> {
    match action {
        Action::Help => println!("{HELP}"),
        Action::Version => println!("rustgram-desktop {}", env!("CARGO_PKG_VERSION")),
        Action::Install => installer()?.install()?,
        Action::Update => installer()?.update()?,
        Action::Path => {
            let installer = installer()?;
            if installer.usable()?.is_none() {
                return Err(format!(
                    "Rustgram is not installed; it would go to {}",
                    installer.folder.display()
                ));
            }
            println!("{}", installer.folder.display());
        }
        Action::Uninstall { yes } => installer()?.uninstall(|folder| yes || ask(folder))?,
        Action::Start(args) => return start(&installer()?, &args),
    }
    Ok(ExitCode::SUCCESS)
}

fn installer() -> Result<Installer> {
    let platform = Platform::current()?;
    Ok(Installer::new(folder(|name| env::var_os(name))?, platform))
}

/// The folder for the client, from the environment.
fn folder(var: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
    // The XDG rules say to ignore a path that is not absolute.
    let absolute = |name: &str| {
        var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        absolute("LOCALAPPDATA")
            .ok_or("LOCALAPPDATA is not set")?
            .join("Programs")
    } else {
        absolute("XDG_DATA_HOME")
            .or_else(|| Some(absolute("HOME")?.join(".local").join("share")))
            .ok_or("neither XDG_DATA_HOME nor HOME is set")?
    };
    Ok(base.join("rustgram-desktop"))
}

fn ask(folder: &Path) -> bool {
    eprint!("Remove {} and everything in it? [y/N] ", folder.display());
    let mut answer = String::new();
    io::stdin().read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes")
}

/// Runs the client and waits for it, so that its messages and its exit code reach the caller.
fn start(installer: &Installer, args: &[OsString]) -> Result<ExitCode> {
    if installer.usable()?.is_none() {
        installer.install()?;
    }
    let program = installer.program();
    let status = Command::new(&program)
        .args(args)
        .status()
        .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
    Ok(status.code().map_or(ExitCode::FAILURE, |code| {
        // Unix codes fit; a larger Windows code still has to mean failure.
        ExitCode::from(u8::try_from(code).unwrap_or(1))
    }))
}
