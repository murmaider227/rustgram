//! System facts and "open with the default program" on Linux.
//!
//! Port of `Telegram/lib_base/base/platform/linux/base_info_linux.cpp` and
//! `base_file_utilities_linux.cpp`.

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::{PlatformError, Result};
use crate::system_info::PowerStatus;

/// The value of `key` in an `os-release` file, without its quotes.
fn os_release_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        let value = value.trim().trim_matches(['"', '\'']);
        (name.trim() == key && !value.is_empty()).then(|| value.to_owned())
    })
}

/// For example `Linux Debian GNU/Linux 13 Wayland`, like tdesktop's `SystemVersionPretty`.
pub(crate) fn system_version_pretty() -> String {
    let text = std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default();
    let session = if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        Some("Wayland")
    } else {
        std::env::var_os("DISPLAY").map(|_| "X11")
    };
    version_text(&text, session)
}

fn version_text(os_release: &str, session: Option<&str>) -> String {
    let mut parts = vec!["Linux".to_owned()];
    parts.extend(os_release_value(os_release, "NAME"));
    parts.extend(os_release_value(os_release, "VERSION_ID"));
    parts.extend(session.map(str::to_owned));
    parts.join(" ")
}

/// Product name of the computer from its firmware, or `Desktop`.
pub(crate) fn device_model_pretty() -> String {
    const PLACEHOLDERS: [&str; 4] = [
        "system product name",
        "to be filled by o.e.m.",
        "default string",
        "none",
    ];
    ["product_name", "board_name"]
        .iter()
        .filter_map(|name| std::fs::read_to_string(format!("/sys/class/dmi/id/{name}")).ok())
        .map(|name| name.trim().to_owned())
        .find(|name| {
            !name.is_empty() && !PLACEHOLDERS.contains(&name.to_ascii_lowercase().as_str())
        })
        .unwrap_or_else(|| "Desktop".to_owned())
}

/// `uk_UA.UTF-8` → (`uk`, `UA`).
fn split_locale(locale: &str) -> Option<(&str, &str)> {
    let base = locale.split(['.', '@']).next()?;
    let (language, country) = base.split_once('_').unwrap_or((base, ""));
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
    ((2..=3).contains(&language.len()) && plain(language) && plain(country))
        .then_some((language, country))
}

fn locale(category: &str) -> String {
    ["LC_ALL", category, "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}

pub(crate) fn system_language() -> String {
    match split_locale(&locale("LC_MESSAGES")) {
        Some((language, "")) => language.to_owned(),
        Some((language, country)) => format!("{language}-{country}"),
        None => "en".to_owned(),
    }
}

pub(crate) fn system_country() -> String {
    split_locale(&locale("LC_ADDRESS"))
        .map(|(_, country)| country.to_ascii_uppercase())
        .unwrap_or_default()
}

fn supply_value(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name))
        .ok()
        .map(|value| value.trim().to_owned())
}

/// Reads `/sys/class/power_supply`; `None` on a computer without a battery.
pub(crate) fn power_status() -> Option<PowerStatus> {
    power_status_in(Path::new("/sys/class/power_supply"))
}

fn power_status_in(root: &Path) -> Option<PowerStatus> {
    let mut percent = None;
    let mut discharging = false;
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        // A mouse or headset battery has the scope "Device".
        if supply_value(&dir, "type").as_deref() != Some("Battery")
            || supply_value(&dir, "scope").as_deref() == Some("Device")
        {
            continue;
        }
        percent = percent.or_else(|| supply_value(&dir, "capacity")?.parse::<u8>().ok());
        discharging |= supply_value(&dir, "status").as_deref() == Some("Discharging");
    }
    percent.map(|percent| PowerStatus {
        on_battery: discharging,
        has_battery: true,
        battery_percent: Some(percent.min(100)),
        battery_saver_enabled: None,
    })
}

/// Starts `xdg-open` for an already checked link or path and does not wait for it.
pub(crate) fn xdg_open(target: &OsStr) -> Result<()> {
    if target.is_empty() || target.as_encoded_bytes().starts_with(b"-") {
        return Err(PlatformError::InvalidArgument("nothing to open".to_owned()));
    }
    let mut child = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::Builder::new()
        .name("xdg-open".to_owned())
        .spawn(move || match child.wait() {
            Ok(status) if !status.success() => tracing::warn!("xdg-open failed: {status}"),
            Ok(_) => {}
            Err(err) => tracing::warn!("xdg-open: {err}"),
        })?;
    Ok(())
}

/// Opens a file or folder. A relative path is made absolute, so it cannot look like an option.
pub(crate) fn open_file(path: &Path) -> Result<()> {
    xdg_open(std::path::absolute(path)?.as_os_str())
}

/// Opens the folder that holds `path`.
pub(crate) fn show_in_folder(path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    let folder = if path.is_dir() {
        path.as_path()
    } else {
        path.parent().unwrap_or(&path)
    };
    xdg_open(folder.as_os_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_names_the_distribution_and_session() {
        let text = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\n";
        assert_eq!(
            version_text(text, Some("Wayland")),
            "Linux Debian GNU/Linux 13 Wayland"
        );
        assert_eq!(version_text("", None), "Linux");
    }

    #[test]
    fn locales_split_into_language_and_country() {
        assert_eq!(split_locale("uk_UA.UTF-8"), Some(("uk", "UA")));
        assert_eq!(split_locale("de"), Some(("de", "")));
        assert_eq!(split_locale("sr_RS@latin"), Some(("sr", "RS")));
        assert_eq!(split_locale("C.UTF-8"), None);
        assert_eq!(split_locale(""), None);
    }

    #[test]
    fn battery_is_read_and_device_batteries_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let supply = |name: &str, values: &[(&str, &str)]| {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            for (key, value) in values {
                std::fs::write(folder.join(key), format!("{value}\n")).unwrap();
            }
        };
        assert_eq!(power_status_in(dir.path()), None);
        supply(
            "mouse",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "5")],
        );
        assert_eq!(power_status_in(dir.path()), None);
        supply(
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "63"),
                ("status", "Discharging"),
            ],
        );
        let status = power_status_in(dir.path()).unwrap();
        assert_eq!(status.battery_percent, Some(63));
        assert!(status.on_battery && status.has_battery);
    }

    #[test]
    fn an_option_is_never_passed_to_xdg_open() {
        assert!(xdg_open(OsStr::new("--help")).is_err());
        assert!(xdg_open(OsStr::new("")).is_err());
    }
}
