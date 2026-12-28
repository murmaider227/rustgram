//! The short time and date for `LC_TIME`. The C library has only long ones, and those only of the
//! locales that are installed; Qt has its own table from the Unicode CLDR, and so does this.

use crate::time_format::SystemTimeFormat;

const TABLE: &str = include_str!("locale_formats.txt");

pub(crate) fn read() -> Option<SystemTimeFormat> {
    by_environment(|name| std::env::var(name).ok())
}

/// `QUnixSystemLocaleData`: the first of these that is set.
fn by_environment(var: impl Fn(&str) -> Option<String>) -> Option<SystemTimeFormat> {
    ["LC_ALL", "LC_TIME", "LANG"]
        .into_iter()
        .filter_map(var)
        .find(|value| !value.is_empty())
        .and_then(|locale| of_locale(&locale))
}

/// `"en_US.UTF-8"`, `"sr_RS@latin"`; `None` for `"C"`, `"POSIX"` and what the table has not.
fn of_locale(locale: &str) -> Option<SystemTimeFormat> {
    let name = locale.split(['.', '@']).next()?;
    let language = name.split('_').next()?;
    let row = |name: &str| {
        TABLE.lines().find_map(|line| {
            let (of, rest) = line.split_once('\t')?;
            (of == name).then_some(rest)
        })
    };
    let mut fields = row(name).or_else(|| row(language))?.split('\t');
    let mut field = || fields.next().unwrap_or_default().to_owned();
    Some(SystemTimeFormat {
        time: field(),
        date: field(),
        am: field(),
        pm: field(),
        months: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formats(locale: &str) -> Option<(String, String, String)> {
        of_locale(locale).map(|format| (format.time, format.date, format.pm))
    }

    fn row(time: &str, date: &str, pm: &str) -> Option<(String, String, String)> {
        Some((time.to_owned(), date.to_owned(), pm.to_owned()))
    }

    #[test]
    fn locales_have_the_formats_of_their_country() {
        assert_eq!(formats("en_US.UTF-8"), row("h:mm tt", "M/d/yy", "PM"));
        assert_eq!(formats("en_GB.UTF-8"), row("HH:mm", "dd/MM/yyyy", ""));
        assert_eq!(formats("de_DE@euro"), row("HH:mm", "dd.MM.yy", ""));
        assert_eq!(formats("uk_UA"), row("HH:mm", "dd.MM.yy", ""));
        assert_eq!(formats("ko_KR.UTF-8"), row("tt h:mm", "yy. M. d.", "오후"));
        assert_eq!(formats("C.UTF-8"), None);
        assert_eq!(formats("POSIX"), None);
        assert_eq!(formats(""), None);
    }

    #[test]
    fn the_first_variable_that_is_set_counts() {
        let with = |set: &'static [(&str, &str)]| {
            by_environment(|name| {
                let found = set.iter().find(|(of, _)| *of == name);
                found.map(|(_, value)| (*value).to_owned())
            })
            .map(|format| format.date)
        };
        let german = Some("dd.MM.yy".to_owned());
        assert_eq!(with(&[("LANG", "en_US"), ("LC_TIME", "de_DE")]), german);
        assert_eq!(with(&[("LC_TIME", "en_US"), ("LC_ALL", "de_DE")]), german);
        assert_eq!(with(&[("LC_ALL", ""), ("LANG", "de_DE")]), german);
        assert_eq!(with(&[("LC_TIME", "C"), ("LANG", "de_DE")]), None);
        assert_eq!(with(&[]), None);
    }

    #[test]
    fn every_row_is_whole() {
        for line in TABLE.lines().filter(|line| !line.starts_with('#')) {
            let fields: Vec<_> = line.split('\t').collect();
            let half = fields[1].contains("tt");
            assert_eq!(fields.len(), if half { 5 } else { 3 }, "{line}");
            assert!(
                fields[1].contains("mm") || fields[1].contains('m'),
                "{line}"
            );
            let date = ["d", "M", "y"];
            assert!(date.iter().all(|part| fields[2].contains(part)), "{line}");
        }
    }
}
