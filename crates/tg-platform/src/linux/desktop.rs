//! `.desktop` files: start at login and the `tg://` / `tonsite://` handlers.
//!
//! Port of `GenerateDesktopFile`, `AutostartToggle` and `InstallLauncher` in
//! `Telegram/SourceFiles/platform/linux/specific_linux.cpp`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{PlatformError, Result};
use crate::registration::UrlSchemeDescriptor;

/// Name of our desktop entry without `.desktop`; also the Wayland `app_id` and the icon name.
pub const DESKTOP_ID: &str = "io.github.murmaider227.rustgram";

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .ok_or_else(|| PlatformError::InvalidArgument("HOME is not set".to_owned()))
}

/// `$variable`, or `~/<fallback>` when it is unset or relative (XDG base directory specification).
fn xdg_dir(variable: &str, fallback: &str) -> Result<PathBuf> {
    match std::env::var_os(variable).map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => Ok(dir),
        _ => Ok(home_dir()?.join(fallback)),
    }
}

/// Folder of the entries started at login.
pub(crate) fn autostart_dir() -> Result<PathBuf> {
    Ok(xdg_dir("XDG_CONFIG_HOME", ".config")?.join("autostart"))
}

fn applications_dir() -> Result<PathBuf> {
    Ok(xdg_dir("XDG_DATA_HOME", ".local/share")?.join("applications"))
}

/// What desktop entries must start: the AppImage file itself, not its temporary mount.
#[must_use]
pub fn executable_for_shortcuts(executable: &Path) -> PathBuf {
    match std::env::var_os("APPIMAGE").map(PathBuf::from) {
        Some(image) if image.is_absolute() && image.is_file() => image,
        _ => executable.to_path_buf(),
    }
}

/// Quotes one `Exec` argument (Desktop Entry Specification, "The Exec key"). `%` is doubled because it
/// starts a field code, and every backslash is doubled once more because the value is a string.
fn quote_exec(argument: &str) -> Result<String> {
    if argument.chars().any(char::is_control) {
        return Err(PlatformError::InvalidArgument(
            "a control character in a command line".to_owned(),
        ));
    }
    let mut out = String::with_capacity(argument.len() + 2);
    out.push('"');
    for c in argument.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

fn exec_line(executable: &Path, arguments: &[String], suffix: &str) -> Result<String> {
    let executable = executable.to_str().ok_or_else(|| {
        PlatformError::InvalidArgument("the program path is not valid UTF-8".to_owned())
    })?;
    let mut line = quote_exec(executable)?;
    for argument in arguments {
        line.push(' ');
        line.push_str(&quote_exec(argument)?);
    }
    line.push_str(suffix);
    Ok(line)
}

/// Replaces `path` in one step, so a crash never leaves half a file.
fn write_atomically(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension(format!("desktop.{}", std::process::id()));
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path).map_err(|err| {
        let _ = std::fs::remove_file(&temporary);
        err.into()
    })
}

fn remove_if_present(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}

/// The value of `key` in the `[Desktop Entry]` group.
fn entry_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then_some(value.trim())
        })
}

pub(crate) fn autostart_entry(executable: &Path, arguments: &[String]) -> Result<String> {
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Rustgram\nExec={}\nIcon={DESKTOP_ID}\nTerminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_line(&executable_for_shortcuts(executable), arguments, "")?
    ))
}

pub(crate) fn set_autostart_in(
    dir: &Path,
    executable: &Path,
    arguments: &[String],
    enabled: bool,
) -> Result<()> {
    let path = dir.join(format!("{DESKTOP_ID}.desktop"));
    if enabled {
        write_atomically(&path, &autostart_entry(executable, arguments)?)
    } else {
        remove_if_present(&path).map(|_| ())
    }
}

/// The registered command, or `None` when the entry is absent or switched off by the desktop's own settings.
pub(crate) fn autostart_command_in(dir: &Path) -> Result<Option<String>> {
    let text = match std::fs::read_to_string(dir.join(format!("{DESKTOP_ID}.desktop"))) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let off = entry_value(&text, "Hidden") == Some("true")
        || entry_value(&text, "X-GNOME-Autostart-enabled") == Some("false");
    Ok(entry_value(&text, "Exec")
        .filter(|_| !off)
        .map(str::to_owned))
}

fn scheme_entry_name(desc: &UrlSchemeDescriptor) -> String {
    format!("{DESKTOP_ID}.{}.desktop", desc.protocol)
}

fn scheme_entry(desc: &UrlSchemeDescriptor) -> Result<String> {
    if desc.protocol.is_empty()
        || !desc
            .protocol
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(PlatformError::InvalidArgument(format!(
            "not a link scheme: {:?}",
            desc.protocol
        )));
    }
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon={DESKTOP_ID}\nTerminal=false\nNoDisplay=true\n\
         MimeType=x-scheme-handler/{};\n",
        desc.display_app_name,
        exec_line(
            &executable_for_shortcuts(&desc.executable),
            &crate::autostart::parse_command_line_args(&desc.arguments),
            " -- %u"
        )?,
        desc.protocol
    ))
}

fn xdg_mime(arguments: &[&str]) -> Result<String> {
    let output = Command::new("xdg-mime").args(arguments).output()?;
    if !output.status.success() {
        return Err(PlatformError::Registry(format!(
            "xdg-mime {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(crate) fn check_url_scheme(desc: &UrlSchemeDescriptor) -> Result<bool> {
    let name = scheme_entry_name(desc);
    let written = std::fs::read_to_string(applications_dir()?.join(&name)).ok();
    if written.as_deref() != Some(scheme_entry(desc)?.as_str()) {
        return Ok(false);
    }
    let kind = format!("x-scheme-handler/{}", desc.protocol);
    Ok(xdg_mime(&["query", "default", &kind])? == name)
}

pub(crate) fn register_url_scheme(desc: &UrlSchemeDescriptor) -> Result<()> {
    let name = scheme_entry_name(desc);
    let dir = applications_dir()?;
    write_atomically(&dir.join(&name), &scheme_entry(desc)?)?;
    let kind = format!("x-scheme-handler/{}", desc.protocol);
    xdg_mime(&["default", &name, &kind])?;
    // Only speeds up the lookup in some desktops; many systems do not have the program.
    let _ = Command::new("update-desktop-database").arg(&dir).status();
    Ok(())
}

/// Removes our own entry only, so another program that took the scheme over keeps it.
pub(crate) fn unregister_url_scheme(desc: &UrlSchemeDescriptor) -> Result<bool> {
    remove_if_present(&applications_dir()?.join(scheme_entry_name(desc)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_arguments_are_quoted_for_desktop_entries() {
        assert_eq!(quote_exec("/opt/My App/x").unwrap(), "\"/opt/My App/x\"");
        assert_eq!(quote_exec("100%").unwrap(), "\"100%%\"");
        assert_eq!(quote_exec("a$b").unwrap(), r#""a\\$b""#);
        assert_eq!(quote_exec(r"a\b").unwrap(), r#""a\\\\b""#);
        assert!(quote_exec("a\nExec=evil").is_err());
    }

    #[test]
    fn autostart_entry_is_written_read_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let autostart = dir.path().join("autostart");
        assert_eq!(autostart_command_in(&autostart).unwrap(), None);
        let arguments = vec!["-autostart".to_owned()];
        set_autostart_in(&autostart, Path::new("/opt/rustgram"), &arguments, true).unwrap();
        assert_eq!(
            autostart_command_in(&autostart).unwrap().as_deref(),
            Some("\"/opt/rustgram\" \"-autostart\"")
        );
        set_autostart_in(&autostart, Path::new("/opt/rustgram"), &arguments, false).unwrap();
        assert_eq!(autostart_command_in(&autostart).unwrap(), None);
        set_autostart_in(&autostart, Path::new("/opt/rustgram"), &arguments, false).unwrap();
    }

    #[test]
    fn an_entry_switched_off_by_the_desktop_counts_as_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{DESKTOP_ID}.desktop"));
        for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            std::fs::write(&path, format!("[Desktop Entry]\nExec=/x\n{off}\n")).unwrap();
            assert_eq!(autostart_command_in(dir.path()).unwrap(), None);
        }
    }

    #[test]
    fn scheme_entries_name_one_scheme_and_refuse_others() {
        let mut desc = UrlSchemeDescriptor::tg(PathBuf::from("/opt/rustgram"), None);
        let text = scheme_entry(&desc).unwrap();
        assert_eq!(entry_value(&text, "MimeType"), Some("x-scheme-handler/tg;"));
        assert_eq!(entry_value(&text, "Exec"), Some("\"/opt/rustgram\" -- %u"));
        desc.protocol = "tg;text/html".to_owned();
        assert!(scheme_entry(&desc).is_err());
    }
}
