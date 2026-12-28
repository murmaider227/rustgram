//! The short time and date of the system (`QLocale::system()`): Windows with what the person
//! changed in its settings, Linux by `LC_TIME`.

/// What the system says, in the letters of Windows (`"h:mm tt"`, `"M/d/yyyy"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemTimeFormat {
    /// The short time.
    pub time: String,
    /// The short date.
    pub date: String,
    /// Before noon.
    pub am: String,
    /// After noon.
    pub pm: String,
    /// The twelve short names of the months; empty when the date has none.
    pub months: Vec<String>,
}

/// Asks the system; `None` when it has no opinion.
#[must_use]
pub fn read() -> Option<SystemTimeFormat> {
    #[cfg(windows)]
    {
        win::read()
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux::time_format::read()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Calls `changed` with the new formats each time the person changes them in the settings of the
/// system while the program runs. Only Windows does that; on Linux they stay as they were at the
/// start of the program.
pub fn watch(changed: impl Fn(SystemTimeFormat) + Send + 'static) {
    #[cfg(windows)]
    win::watch(changed);
    #[cfg(not(windows))]
    drop(changed);
}

#[cfg(windows)]
mod win {
    use std::time::Duration;

    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Globalization::{
        GetLocaleInfoEx, LOCALE_S1159, LOCALE_S2359, LOCALE_SABBREVMONTHNAME1, LOCALE_SSHORTDATE,
        LOCALE_SSHORTTIME,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RegCloseKey,
        RegNotifyChangeKeyValue, RegOpenKeyExW,
    };
    use windows_core::{PCWSTR, w};

    use super::SystemTimeFormat;

    /// The settings write several values one after another.
    const SETTLE: Duration = Duration::from_millis(300);

    fn locale_text(kind: u32) -> Option<String> {
        let mut buf = [0u16; 128];
        // SAFETY: Valid output buffer for GetLocaleInfoEx (NULL = LOCALE_NAME_USER_DEFAULT, with
        // what the user has changed).
        let len = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buf)) };
        let len = usize::try_from(len).ok()?.checked_sub(1)?;
        Some(String::from_utf16_lossy(buf.get(..len)?))
    }

    pub(super) fn read() -> Option<SystemTimeFormat> {
        let date = locale_text(LOCALE_SSHORTDATE)?;
        let months = if date.contains("MMM") {
            // The twelve names have numbers one after another.
            (0..12)
                .map(|month| locale_text(LOCALE_SABBREVMONTHNAME1 + month))
                .collect::<Option<_>>()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Some(SystemTimeFormat {
            time: locale_text(LOCALE_SSHORTTIME)?,
            date,
            am: locale_text(LOCALE_S1159).unwrap_or_default(),
            pm: locale_text(LOCALE_S2359).unwrap_or_default(),
            months,
        })
    }

    pub(super) fn watch(changed: impl Fn(SystemTimeFormat) + Send + 'static) {
        let run = move || {
            let mut key = HKEY::default();
            // SAFETY: `key` is a valid place for the handle, the name ends with a zero.
            let opened = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    w!("Control Panel\\International"),
                    Some(0),
                    KEY_NOTIFY,
                    &mut key,
                )
            };
            if opened != ERROR_SUCCESS {
                tracing::warn!(?opened, "changes of the time format are not seen");
                return;
            }
            let mut last = read();
            // SAFETY: The key is open; without an event the call waits for the next change.
            while unsafe {
                RegNotifyChangeKeyValue(key, true, REG_NOTIFY_CHANGE_LAST_SET, None, false)
            } == ERROR_SUCCESS
            {
                std::thread::sleep(SETTLE);
                let now = read();
                if now != last {
                    last.clone_from(&now);
                    if let Some(now) = now {
                        changed(now);
                    }
                }
            }
            // SAFETY: The key was opened above and is not used any more.
            let _ = unsafe { RegCloseKey(key) };
        };
        let started = std::thread::Builder::new()
            .name("time-format".to_owned())
            .spawn(run);
        if let Err(error) = started {
            tracing::warn!(%error, "changes of the time format are not seen");
        }
    }
}
