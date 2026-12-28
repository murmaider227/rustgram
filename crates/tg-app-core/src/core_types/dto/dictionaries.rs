//! Pure Hunspell dictionary manifest, zip unpacker, engine, and cloud-source trait.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use tg_storage::{UnpackOptions, UnpackReport, unpack_blob_bytes};

use crate::settings::backend::format_bytes;

/// Official Telegram cloud channel hosting Hunspell dictionary archives (`spellchecker_common.cpp:96`).
pub const DICTIONARIES_MANIFEST_CHANNEL: &str = "tdhbcfiles";

/// Pinned manifest post ID inside [`DICTIONARIES_MANIFEST_CHANNEL`] (`spellchecker_common.cpp:97`).
pub const DICTIONARIES_MANIFEST_POST_ID: i32 = 2949;

/// On-disk dictionary archive format revision (`kDictionariesRev` in `spellchecker_common.cpp:98`).
pub const DICTIONARIES_REV: i32 = 2;

/// Permitted file extensions inside a Hunspell dictionary archive (`kDictExtensions`).
pub const DICT_EXTENSIONS: [&str; 2] = ["dic", "aff"];

/// Maximum search query length in `ManageDictionariesBox` (`kMaxQueryLength = 15`).
pub const MAX_DICTIONARY_QUERY_LEN: usize = 15;

/// Qt6 `QLocale::Language` ID for Serbian (used for the `sr_Cyrl_RS` -> `sr_RS` rename quirk).
pub const LANG_ID_SERBIAN: i32 = 100;

/// Metadata for a single system or cloud Hunspell dictionary (`Spellchecker::Dict`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryEntry {
    /// Stable locale language ID (matching Qt `QLocale::Language` / LWC `(lang * 1000) + country`).
    pub id: i32,
    /// Normalized locale stem used for folder & `.dic`/`.aff` filenames (e.g. `"en_US"`, `"de_DE"`).
    pub locale_code: String,
    /// Human-readable dictionary name (e.g. `"English (US)"`, `"Deutsch"`).
    pub name: String,
    /// Compressed archive size in bytes advertised by the manifest.
    pub size_bytes: u64,
    /// Telegram channel username hosting the dictionary archive (e.g. `"tdhbcfiles"`).
    pub channel: String,
    /// Channel post ID carrying the zipped Hunspell `.dic`/`.aff` document.
    pub post_id: i32,
    /// Whether this dictionary is supplied by the host OS (`ISpellChecker`) rather than downloaded.
    pub is_system: bool,
}

/// Download / activation state for one row in `ManageDictionariesBox` (`Storage::CloudBlob::BlobState`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictionaryState {
    /// Available in the cloud manifest but not yet downloaded to disk.
    Available {
        /// Archive download size in bytes.
        size_bytes: u64,
    },
    /// Actively downloading from Telegram cloud storage.
    Loading {
        /// Bytes received so far.
        loaded_bytes: u64,
        /// Total archive size in bytes.
        total_bytes: u64,
    },
    /// Installed on disk (or system-provided) and currently disabled.
    Ready,
    /// Installed on disk (or system-provided) and currently enabled.
    Active,
    /// Last download or unpack attempt failed.
    Failed(String),
}

impl DictionaryState {
    /// Human-readable status subtitle for a dictionary row (`StateDescription` in `dictionaries_manager.cpp`).
    #[must_use]
    pub fn description(&self) -> String {
        match self {
            Self::Available { size_bytes } => {
                if *size_bytes == 0 {
                    "Available".to_owned()
                } else {
                    format_bytes((*size_bytes).min(i64::MAX as u64) as i64)
                }
            }
            Self::Loading {
                loaded_bytes,
                total_bytes,
            } => {
                if *total_bytes > 0 {
                    let pct = ((*loaded_bytes as f64 / *total_bytes as f64) * 100.0)
                        .round()
                        .clamp(0.0, 100.0);
                    format!("Downloading {pct:.0}%")
                } else {
                    "Downloading...".to_owned()
                }
            }
            Self::Ready => tg_lang::tr::lng_emoji_set_ready(),
            Self::Active => "Enabled".to_owned(),
            Self::Failed(err) => crate::user_error::in_plain_words(&format!("Failed: {err}")),
        }
    }
}

/// Parses a manifest `"channel#postId"` location string (`ParseLocation` in `spellchecker_common.cpp:109`).
#[must_use]
pub fn parse_manifest_location(text: &str) -> Option<(String, i32)> {
    let sep = text.find('#')?;
    if sep == 0 || sep == text.len() - 1 {
        return None;
    }
    let channel = &text[..sep];
    let post_id = text[sep + 1..].parse::<i32>().ok()?;
    if post_id <= 0 {
        return None;
    }
    Some((channel.to_owned(), post_id))
}

/// The numbers the manifest and the settings of Telegram Desktop have for languages
/// (`kManifestIdScheme`): `QLocale::Language` of Qt 6, and `language * 1000 + country` for the
/// countries of English and Portuguese that are not the usual one.
const LOCALES: [(i32, &str); 40] = [
    (9, "sq_AL"),
    (14, "ar_EG"),
    (17, "hy_AM"),
    (35, "be_BY"),
    (45, "bg_BG"),
    (48, "ca_ES"),
    (66, "hr_HR"),
    (67, "cs_CZ"),
    (68, "da_DK"),
    (72, "nl_NL"),
    (75, "en_US"),
    (75_015, "en_AU"),
    (75_041, "en_CA"),
    (75_246, "en_GB"),
    (78, "et_EE"),
    (85, "fr_FR"),
    (94, "de_DE"),
    (96, "el_GR"),
    (103, "he_IL"),
    (105, "hi_IN"),
    (107, "hu_HU"),
    (112, "id_ID"),
    (119, "it_IT"),
    (142, "ko_KR"),
    (155, "lv_LV"),
    (160, "lt_LT"),
    (209, "nb_NO"),
    (228, "fa_IR"),
    (230, "pl_PL"),
    (231, "pt_BR"),
    (231_188, "pt_PT"),
    (235, "ro_RO"),
    (239, "ru_RU"),
    (252, "sr_RS"),
    (262, "sk_SK"),
    (263, "sl_SI"),
    (270, "es_ES"),
    (275, "sv_SE"),
    (298, "tr_TR"),
    (303, "uk_UA"),
];

/// Maps a tdesktop dictionary language ID to its canonical `ll_CC` folder name
/// (`LocaleFromLangId(langId).name()`).
#[must_use]
pub fn locale_code_for_lang_id(lang_id: i32) -> String {
    let known = LOCALES.iter().find(|(id, _)| *id == lang_id);
    known.map_or_else(
        || own_locale_code(lang_id),
        |(_, locale)| (*locale).to_owned(),
    )
}

/// The names for the numbers of [`lang_id_from_bcp47`]. Some of them mean another language in
/// [`LOCALES`].
fn own_locale_code(lang_id: i32) -> String {
    match lang_id {
        31 => "en_US".to_owned(),
        31_224 => "en_GB".to_owned(),
        31_038 => "en_CA".to_owned(),
        31_013 => "en_AU".to_owned(),
        96 => "ru_RU".to_owned(),
        42 => "de_DE".to_owned(),
        37 => "fr_FR".to_owned(),
        107 => "es_ES".to_owned(),
        58 => "it_IT".to_owned(),
        91 => "pt_BR".to_owned(),
        91_171 => "pt_PT".to_owned(),
        90 => "pl_PL".to_owned(),
        30 => "nl_NL".to_owned(),
        120 => "tr_TR".to_owned(),
        125 => "uk_UA".to_owned(),
        100 => "sr_RS".to_owned(),
        25 => "cs_CZ".to_owned(),
        111 => "sv_SE".to_owned(),
        8 => "ar_EG".to_owned(),
        _ => format!("lang_{lang_id}"),
    }
}

/// Converts a system BCP-47 language tag (e.g. `"en-US"`, `"de-DE"`) into a stable dictionary ID.
#[must_use]
pub fn lang_id_from_bcp47(tag: &str) -> i32 {
    let norm = tag.trim().replace('-', "_").to_ascii_lowercase();
    match norm.as_str() {
        "en" | "en_us" => 31,
        "en_gb" => 31_224,
        "en_ca" => 31_038,
        "en_au" => 31_013,
        "ru" | "ru_ru" => 96,
        "de" | "de_de" => 42,
        "fr" | "fr_fr" => 37,
        "es" | "es_es" => 107,
        "it" | "it_it" => 58,
        "pt" | "pt_br" => 91,
        "pt_pt" => 91_171,
        "pl" | "pl_pl" => 90,
        "nl" | "nl_nl" => 30,
        "tr" | "tr_tr" => 120,
        "uk" | "uk_ua" => 125,
        "sr" | "sr_rs" | "sr_cyrl_rs" => LANG_ID_SERBIAN,
        "cs" | "cs_cz" => 25,
        "sv" | "sv_se" => 111,
        "ar" | "ar_eg" => 8,
        _ => {
            // Stable positive synthetic ID for other OS locales.
            let mut hash: u32 = 2166136261;
            for b in norm.bytes() {
                hash ^= u32::from(b);
                hash = hash.wrapping_mul(16777619);
            }
            100_000 + (hash % 800_000) as i32
        }
    }
}

/// Parses the JSON manifest fetched from `tdhbcfiles#2949` (`ParseManifest` in `spellchecker_common.cpp:124`).
///
/// Expected schema:
/// ```json
/// { "dictionaries": [ { "id": 31, "size": 245760, "name": "English (US)", "location": "tdhbcfiles#2950" } ] }
/// ```
pub fn parse_dictionaries_manifest(bytes: &[u8]) -> Result<Vec<DictionaryEntry>, String> {
    let val: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|e| format!("The list of dictionaries could not be read: {e}"))?;
    let arr = val
        .get("dictionaries")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Dictionary manifest missing 'dictionaries' array.".to_owned())?;

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let id = obj.get("id").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let size_bytes = obj
            .get("size")
            .and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0) as u64)))
            .unwrap_or(0);
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_owned();
        let location = obj.get("location").and_then(|v| v.as_str()).unwrap_or("");
        let Some((channel, post_id)) = parse_manifest_location(location) else {
            continue;
        };
        if id == 0 || name.is_empty() {
            continue;
        }
        let locale_code = obj
            .get("locale")
            .and_then(|v| v.as_str())
            .map(str::trim)
            // It becomes the name of a folder.
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .map(str::to_owned)
            .unwrap_or_else(|| locale_code_for_lang_id(id));
        out.push(DictionaryEntry {
            id,
            locale_code,
            name,
            size_bytes,
            channel,
            post_id,
            is_system: false,
        });
    }
    Ok(out)
}

/// Returns the root directory storing unpacked Hunspell dictionaries (`<working_dir>/tdata/dictionaries`).
#[must_use]
pub fn dictionaries_root(working_dir: &Path) -> PathBuf {
    working_dir.join("tdata").join("dictionaries")
}

/// Returns the per-language directory `<root>/<locale_code>`.
#[must_use]
pub fn dict_dir_for_lang(root: &Path, lang_id: i32, locale_code: Option<&str>) -> PathBuf {
    let stem = locale_code
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| locale_code_for_lang_id(lang_id));
    root.join(stem)
}

/// Returns `true` if `name` is an allowed Hunspell dictionary archive entry (`.dic` or `.aff`,
/// matching `kDictExtensions` in `spellchecker_common.cpp`).
#[must_use]
pub fn is_good_dictionary_part_name(name: &str) -> bool {
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() || name.ends_with('/') {
        return false;
    }
    let file_name = trimmed.rsplit('/').next().unwrap_or(trimmed);
    DICT_EXTENSIONS
        .iter()
        .any(|ext| file_name.ends_with(&format!(".{ext}")))
}

/// Flattens any nested `.dic`/`.aff` entries extracted into `target_dir` and applies tdesktop's
/// Serbian stem rename quirk (`sr_Cyrl_RS.{dic,aff}` -> `sr_RS.{dic,aff}`).
pub fn finalize_unpacked_dictionary_dir(
    target_dir: &Path,
    lang_id: i32,
    extracted_files: &[String],
) {
    for rel in extracted_files {
        if let Some((_, file_name)) = rel.rsplit_once('/') {
            let from = target_dir.join(rel);
            let to = target_dir.join(file_name);
            if from.exists() && from != to {
                let _ = std::fs::rename(&from, &to);
            }
            // Best-effort cleanup of now-empty intermediate subdirectories.
            let mut cursor = from.parent();
            while let Some(dir) = cursor {
                if dir == target_dir {
                    break;
                }
                if std::fs::remove_dir(dir).is_err() {
                    break;
                }
                cursor = dir.parent();
            }
        }
    }

    // Serbian archive rename quirk (`spellchecker_common.cpp:617-626`).
    if lang_id == LANG_ID_SERBIAN {
        for ext in DICT_EXTENSIONS {
            let from = target_dir.join(format!("sr_Cyrl_RS.{ext}"));
            let to = target_dir.join(format!("sr_RS.{ext}"));
            if from.exists() && !to.exists() {
                let _ = std::fs::rename(from, to);
            }
        }
    }
}

/// Safely unpacks a zipped Hunspell dictionary archive into `<root>/<locale>/` via
/// `tg_storage::cloud_blob::unpack_blob_bytes` with optional constant-time SHA-256 verification,
/// zip-slip/symlink/size-limit protection, and atomic directory swap.
///
/// Any verification or extraction failure leaves a pre-existing `<root>/<locale>/` directory
/// completely untouched.
pub fn unpack_dictionary_zip_verified(
    zip_bytes: &[u8],
    root: &Path,
    lang_id: i32,
    locale_code: Option<&str>,
    expected_sha256: Option<[u8; 32]>,
) -> Result<(PathBuf, UnpackReport), String> {
    let target_dir = dict_dir_for_lang(root, lang_id, locale_code);
    let options = UnpackOptions {
        expected_sha256,
        ..UnpackOptions::default()
    };
    let report = unpack_blob_bytes(
        zip_bytes,
        &target_dir,
        &options,
        is_good_dictionary_part_name,
    )
    .map_err(|e| format!("Dictionary cloud blob unpack failed: {e}"))?;

    finalize_unpacked_dictionary_dir(&target_dir, lang_id, &report.extracted_files);
    Ok((target_dir, report))
}

/// Safely unpacks a zipped Hunspell dictionary archive into `<root>/<locale>/`, extracting only
/// `.dic` and `.aff` files via `tg_storage::cloud_blob` atomic directory swap
/// (`UnpackDictionary` in `spellchecker_common.cpp:608`).
///
/// Rejects path traversal entries, symlinks, and zip bombs, and applies tdesktop's Serbian stem
/// rename (`sr_Cyrl_RS.{dic,aff}` -> `sr_RS.{dic,aff}`).
pub fn unpack_dictionary_zip(
    zip_bytes: &[u8],
    root: &Path,
    lang_id: i32,
    locale_code: Option<&str>,
) -> Result<PathBuf, String> {
    unpack_dictionary_zip_verified(zip_bytes, root, lang_id, locale_code, None).map(|(dir, _)| dir)
}

/// The name the `.dic` and `.aff` files in `folder` have: that of the archive, which is not always
/// the name of the folder.
fn stem_in(folder: &Path) -> Option<String> {
    let has_text =
        |path: PathBuf| std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0);
    let files = std::fs::read_dir(folder).ok()?;
    let mut stems: Vec<_> = files
        .filter_map(|file| {
            Some(
                file.ok()?
                    .file_name()
                    .to_str()?
                    .strip_suffix(".dic")?
                    .to_owned(),
            )
        })
        .filter(|stem| {
            let part = |ext| folder.join(format!("{stem}.{ext}"));
            DICT_EXTENSIONS.iter().all(|ext| has_text(part(ext)))
        })
        .collect();
    stems.sort();
    stems.into_iter().next()
}

/// Returns `true` if a `.dic` and its `.aff` exist and are non-empty on disk
/// (`DictionaryDownloaded` in `spellchecker_common.cpp:630`).
#[must_use]
pub fn is_dictionary_downloaded(root: &Path, lang_id: i32, locale_code: Option<&str>) -> bool {
    lang_id == 0 || stem_in(&dict_dir_for_lang(root, lang_id, locale_code)).is_some()
}

/// Safely removes a downloaded dictionary folder after validating it contains only `.dic`/`.aff`
/// files with a single shared stem (`RemoveDictionary` / `DeletableDictionaryFolder` in
/// `spellchecker_common.cpp:352-412, 652-665`).
pub fn remove_dictionary(
    root: &Path,
    lang_id: i32,
    locale_code: Option<&str>,
) -> Result<bool, String> {
    if lang_id == 0 {
        return Ok(true);
    }
    let stem = locale_code
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| locale_code_for_lang_id(lang_id));
    if stem.is_empty()
        || stem == "."
        || stem == ".."
        || stem.contains('/')
        || stem.contains('\\')
        || stem.contains(':')
    {
        return Err(format!("Unsafe dictionary folder name: {stem}"));
    }
    let folder = root.join(&stem);
    if !folder.exists() {
        return Ok(true);
    }
    let meta = std::fs::symlink_metadata(&folder)
        .map_err(|e| format!("Cannot inspect dictionary folder: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("Refusing to remove symlinked dictionary directory.".to_owned());
    }

    // Verify only `.dic` / `.aff` files with matching stem live inside `folder`.
    let mut detected_stem: Option<String> = None;
    let mut files_to_delete = Vec::new();
    let entries =
        std::fs::read_dir(&folder).map_err(|e| format!("Cannot read dictionary folder: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Directory iteration error: {e}"))?;
        let ft = entry
            .file_type()
            .map_err(|e| format!("File type error: {e}"))?;
        if ft.is_dir() || ft.is_symlink() {
            return Err(
                "Dictionary folder contains unexpected subdirectory or symlink.".to_owned(),
            );
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((file_stem, ext)) = name.rsplit_once('.') else {
            return Err(format!("Unexpected file without extension: {name}"));
        };
        if !DICT_EXTENSIONS.contains(&ext) {
            return Err(format!("Unexpected non-dictionary file: {name}"));
        }
        if let Some(ref existing) = detected_stem {
            if existing != file_stem {
                return Err(format!("Mismatched dictionary stems in folder: {name}"));
            }
        } else {
            detected_stem = Some(file_stem.to_owned());
        }
        files_to_delete.push(entry.path());
    }

    for file in files_to_delete {
        std::fs::remove_file(&file)
            .map_err(|e| format!("Could not remove '{}': {e}", file.display()))?;
    }
    let _ = std::fs::remove_dir(&folder);
    Ok(!is_dictionary_downloaded(root, lang_id, Some(&stem)))
}

/// Reads the `.rev` marker inside `root` (`ReadDictionariesRev` in `spellchecker_common.cpp:442`).
#[must_use]
pub fn read_dictionaries_rev(root: &Path) -> i32 {
    std::fs::read_to_string(root.join(".rev"))
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

/// Writes [`DICTIONARIES_REV`] to `<root>/.rev` (`WriteDictionariesRev`).
pub fn write_dictionaries_rev(root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    std::fs::write(root.join(".rev"), DICTIONARIES_REV.to_string())
}

// ============================================================================
// Pure-Rust Hunspell `.dic` + `.aff` loader & checker
// ============================================================================

/// Loaded Hunspell dictionary (`<stem>.dic` and `<stem>.aff`), read by all of Hunspell's rules.
#[derive(Clone)]
pub struct HunspellDictionary {
    /// Locale stem (e.g. `"en_US"`).
    pub locale_code: String,
    inner: spellbook::Dictionary,
    scripts: HashSet<Script>,
}

impl std::fmt::Debug for HunspellDictionary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HunspellDictionary")
            .field("locale_code", &self.locale_code)
            .finish_non_exhaustive()
    }
}

/// Writing systems, as far as they tell which dictionary a word is for (`WordScript`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Script {
    Latin,
    Greek,
    Cyrillic,
    Armenian,
    Hebrew,
    Arabic,
    Other(u32),
}

/// The script of the first letter of `word`.
fn script_of(word: &str) -> Option<Script> {
    let letter = word.chars().find(|c| c.is_alphabetic())?;
    Some(match u32::from(letter) {
        0..=0x24F | 0x1E00..=0x1EFF => Script::Latin,
        0x370..=0x3FF | 0x1F00..=0x1FFF => Script::Greek,
        0x400..=0x52F => Script::Cyrillic,
        0x530..=0x58F => Script::Armenian,
        0x590..=0x5FF => Script::Hebrew,
        0x600..=0x77F => Script::Arabic,
        other => Script::Other(other >> 8),
    })
}

/// The text of a dictionary file in the encoding its `SET` line names (ISO 8859-1 without one).
fn decode(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

fn encoding_of(aff: &[u8]) -> &'static encoding_rs::Encoding {
    let named = aff.split(|&b| b == b'\n').find_map(|line| {
        let line = std::str::from_utf8(line)
            .ok()?
            .trim_start_matches('\u{feff}');
        Some(line.strip_prefix("SET ")?.trim().to_lowercase())
    });
    let Some(name) = named else {
        return encoding_rs::WINDOWS_1252;
    };
    let name = name
        .replace("iso8859", "iso-8859")
        .replace("microsoft-cp", "windows-");
    encoding_rs::Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::UTF_8)
}

impl HunspellDictionary {
    /// Loads `<stem>.dic` and `<stem>.aff` from `dir`.
    pub fn load_from_dir(dir: &Path, stem: &str) -> Result<Self, String> {
        let dic_path = dir.join(format!("{stem}.dic"));
        let aff_path = dir.join(format!("{stem}.aff"));
        let dic_bytes = std::fs::read(&dic_path)
            .map_err(|e| format!("Failed to read '{}': {e}", dic_path.display()))?;
        let aff_bytes = std::fs::read(&aff_path)
            .map_err(|e| format!("Failed to read '{}': {e}", aff_path.display()))?;
        Self::parse(stem, &dic_bytes, &aff_bytes)
    }

    /// Parses the contents of a `.dic` and an `.aff` file.
    pub fn parse(
        locale_code: impl Into<String>,
        dic_bytes: &[u8],
        aff_bytes: &[u8],
    ) -> Result<Self, String> {
        let encoding = encoding_of(aff_bytes);
        let (dic, aff) = (decode(dic_bytes, encoding), decode(aff_bytes, encoding));
        // The words between tell the script as well as all of them.
        let scripts = dic.lines().step_by(1 + dic.lines().count() / 500);
        let scripts = scripts.filter_map(script_of).collect();
        let inner = spellbook::Dictionary::new(&aff, &dic).map_err(|err| err.to_string())?;
        Ok(Self {
            locale_code: locale_code.into(),
            inner,
            scripts,
        })
    }

    /// Returns `true` if `word` is accepted by this Hunspell dictionary.
    #[must_use]
    pub fn check_word(&self, word: &str) -> bool {
        let word = word.trim();
        word.is_empty() || self.inner.check(word)
    }

    /// Whether the words of this dictionary are written like `word`.
    fn is_for(&self, word: &str) -> bool {
        script_of(word).is_some_and(|script| self.scripts.contains(&script))
    }

    /// Returns up to `max_suggestions` corrections, the best first.
    #[must_use]
    pub fn suggestions(&self, word: &str, max_suggestions: usize) -> Vec<String> {
        let mut found = Vec::new();
        self.inner.suggest(word.trim(), &mut found);
        found.truncate(max_suggestions);
        found
    }
}

/// The person's own words next to the dictionaries (`CustomDictionaryPath`), one in a line.
const CUSTOM_WORDS_FILE: &str = "custom";

/// Adds `word` to the person's own words (`CustomDictionary::writeToFile`).
pub fn save_custom_word(root: &Path, word: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(CUSTOM_WORDS_FILE))?;
    writeln!(file, "{word}")
}

/// Multi-dictionary Hunspell engine running alongside WinRT `ISpellChecker`.
#[derive(Debug, Default)]
pub struct HunspellEngine {
    dictionaries: BTreeMap<i32, HunspellDictionary>,
    custom_words: HashSet<String>,
    ignored_words: HashSet<String>,
}

impl HunspellEngine {
    /// Creates an empty [`HunspellEngine`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reloads all enabled Hunspell dictionaries that exist under `root`.
    pub fn load_enabled(&mut self, root: &Path, enabled_ids: &[i32]) -> usize {
        self.dictionaries.clear();
        if let Ok(own) = std::fs::read_to_string(root.join(CUSTOM_WORDS_FILE)) {
            let own = own.lines().filter(|word| !word.is_empty());
            self.custom_words.extend(own.map(str::to_lowercase));
        }
        for &lang_id in enabled_ids {
            let folders = [locale_code_for_lang_id(lang_id), own_locale_code(lang_id)];
            let Some((dir, stem)) = folders.iter().find_map(|name| {
                let dir = root.join(name);
                let stem = stem_in(&dir)?;
                Some((dir, stem))
            }) else {
                continue;
            };
            match HunspellDictionary::load_from_dir(&dir, &stem) {
                Ok(dict) => {
                    self.dictionaries.insert(lang_id, dict);
                }
                Err(err) => tracing::warn!(%err, "a dictionary cannot be used"),
            }
        }
        self.dictionaries.len()
    }

    /// Registers a parsed [`HunspellDictionary`] directly.
    pub fn insert_dictionary(&mut self, lang_id: i32, dict: HunspellDictionary) {
        self.dictionaries.insert(lang_id, dict);
    }

    /// Adds a custom user word (`Platform::Spellchecker::AddWord`).
    pub fn add_word(&mut self, word: impl Into<String>) {
        self.custom_words.insert(word.into().to_lowercase());
    }

    /// Ignores a word for the current session.
    pub fn ignore_word(&mut self, word: impl Into<String>) {
        self.ignored_words.insert(word.into().to_lowercase());
    }

    /// Returns `true` if any loaded dictionary or custom/ignored set accepts `word`.
    #[must_use]
    pub fn check_word(&self, word: &str) -> bool {
        let low = word.trim().to_lowercase();
        if low.is_empty() || self.custom_words.contains(&low) || self.ignored_words.contains(&low) {
            return true;
        }
        // A word in letters no dictionary has is not checked (`IsWordSkippable`).
        let mut fitting = self
            .dictionaries
            .values()
            .filter(|d| d.is_for(word))
            .peekable();
        fitting.peek().is_none() || fitting.any(|d| d.check_word(word))
    }

    /// The words of `text` that are misspelled, as byte ranges (`CheckSpellingText`).
    #[must_use]
    pub fn check_text(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        if self.dictionaries.is_empty() {
            return Vec::new();
        }
        let inside =
            |c: char| c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '-' | '\u{301}');
        let mut wrong = Vec::new();
        for token in text.split(char::is_whitespace) {
            let plain = token.trim_start_matches(|c: char| !c.is_alphanumeric());
            let link = token.contains("://")
                || token.contains('@')
                || plain.contains('.') && !plain.ends_with('.');
            if link || token.starts_with(['#', '/', '$']) {
                continue;
            }
            for word in token.split(|c| !inside(c)) {
                let word = word.trim_matches(|c: char| !c.is_alphanumeric());
                if word.is_empty() || word.chars().any(char::is_numeric) {
                    continue;
                }
                if !self.check_word(&word.replace('\u{2019}', "'")) {
                    let start = word.as_ptr() as usize - text.as_ptr() as usize;
                    wrong.push(start..start + word.len());
                }
            }
        }
        wrong
    }

    /// Collects replacement suggestions across all loaded Hunspell dictionaries.
    #[must_use]
    pub fn suggestions(&self, word: &str, max_suggestions: usize) -> Vec<String> {
        let mut out = Vec::new();
        for dict in self.dictionaries.values().filter(|d| d.is_for(word)) {
            for cand in dict.suggestions(word, max_suggestions) {
                if !out.contains(&cand) {
                    out.push(cand);
                }
                if out.len() >= max_suggestions {
                    return out;
                }
            }
        }
        out
    }

    /// Returns the loaded dictionary IDs.
    #[must_use]
    pub fn loaded_ids(&self) -> Vec<i32> {
        self.dictionaries.keys().copied().collect()
    }
}

// ============================================================================
// Cloud Dictionary Channel Trait & Mock Implementation
// ============================================================================

/// Backend source for fetching the Hunspell manifest and zipped dictionary documents from the
/// Telegram cloud dictionary channel (`tdhbcfiles`).
pub trait DictionaryCloudSource {
    /// Fetches and parses the dictionary manifest JSON from `tdhbcfiles#2949`.
    fn fetch_manifest(&mut self) -> Result<Vec<DictionaryEntry>, String>;

    /// Downloads the zipped Hunspell `.dic`/`.aff` document from `channel#post_id`.
    fn download_dictionary_archive(
        &mut self,
        channel: &str,
        post_id: i32,
    ) -> Result<Vec<u8>, String>;

    /// Downloads, optionally SHA-256-verifies, and atomically unpacks a Hunspell dictionary
    /// archive from `channel#post_id` into `<root>/<locale>/` via `tg_storage::cloud_blob`.
    ///
    /// Default implementation downloads bytes via [`Self::download_dictionary_archive`] and
    /// unpacks via [`unpack_dictionary_zip_verified`]. Live RPC sources override this to stream
    /// through [`tg_storage::CloudBlobLoader`].
    #[allow(clippy::too_many_arguments)]
    fn download_and_unpack_dictionary(
        &mut self,
        channel: &str,
        post_id: i32,
        size_bytes: u64,
        root: &Path,
        lang_id: i32,
        locale_code: Option<&str>,
        expected_sha256: Option<[u8; 32]>,
    ) -> Result<PathBuf, String> {
        let _ = size_bytes;
        let bytes = self.download_dictionary_archive(channel, post_id)?;
        unpack_dictionary_zip_verified(&bytes, root, lang_id, locale_code, expected_sha256)
            .map(|(dir, _)| dir)
    }
}

/// Shared slot holding the live [`DictionaryCloudSource`] attached by the session backend
/// (`SettingsBackend::dictionary_cloud_source`), so `AdvancedState` stays `Clone + Debug`.
#[derive(Clone, Default)]
pub struct DictionarySourceSlot(
    Option<std::sync::Arc<std::sync::Mutex<Box<dyn DictionaryCloudSource + Send>>>>,
);

impl std::fmt::Debug for DictionarySourceSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DictionarySourceSlot")
            .field("attached", &self.0.is_some())
            .finish()
    }
}

impl DictionarySourceSlot {
    /// Wraps `source` in a shareable slot.
    #[must_use]
    pub fn new(source: Box<dyn DictionaryCloudSource + Send>) -> Self {
        Self(Some(std::sync::Arc::new(std::sync::Mutex::new(source))))
    }

    /// Whether a live source has been attached.
    #[must_use]
    pub const fn is_attached(&self) -> bool {
        self.0.is_some()
    }

    /// Runs `f` with the attached source, or returns `None` when nothing is attached.
    pub fn with<R>(&self, f: impl FnOnce(&mut dyn DictionaryCloudSource) -> R) -> Option<R> {
        let slot = self.0.as_ref()?;
        let mut guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(f(guard.as_mut()))
    }
}

/// Builds a valid in-memory `.zip` archive containing `<stem>.dic` and `<stem>.aff` for tests
/// and mock mode (zero network access).
pub fn build_dictionary_zip_bytes(stem: &str, dic_content: &str, aff_content: &str) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let _ = writer.start_file(format!("{stem}.dic"), opts);
        let _ = writer.write_all(dic_content.as_bytes());
        let _ = writer.start_file(format!("{stem}.aff"), opts);
        let _ = writer.write_all(aff_content.as_bytes());
        let _ = writer.finish();
    }
    cursor.into_inner()
}

/// Offline mock [`DictionaryCloudSource`] with synthetic `.dic`/`.aff` archives.
#[derive(Debug, Clone)]
pub struct MockDictionaryCloudSource {
    entries: Vec<DictionaryEntry>,
    archives: HashMap<(String, i32), Vec<u8>>,
}

impl Default for MockDictionaryCloudSource {
    fn default() -> Self {
        let entries = vec![
            DictionaryEntry {
                id: 31,
                locale_code: "en_US".to_owned(),
                name: "English (US)".to_owned(),
                size_bytes: 245_760,
                channel: DICTIONARIES_MANIFEST_CHANNEL.to_owned(),
                post_id: 2950,
                is_system: false,
            },
            DictionaryEntry {
                id: 42,
                locale_code: "de_DE".to_owned(),
                name: "Deutsch".to_owned(),
                size_bytes: 512_000,
                channel: DICTIONARIES_MANIFEST_CHANNEL.to_owned(),
                post_id: 2951,
                is_system: false,
            },
            DictionaryEntry {
                id: 96,
                locale_code: "ru_RU".to_owned(),
                name: "Русский".to_owned(),
                size_bytes: 680_000,
                channel: DICTIONARIES_MANIFEST_CHANNEL.to_owned(),
                post_id: 2952,
                is_system: false,
            },
            DictionaryEntry {
                id: 107,
                locale_code: "es_ES".to_owned(),
                name: "Español".to_owned(),
                size_bytes: 390_000,
                channel: DICTIONARIES_MANIFEST_CHANNEL.to_owned(),
                post_id: 2953,
                is_system: false,
            },
        ];
        let mut archives = HashMap::new();
        archives.insert(
            (DICTIONARIES_MANIFEST_CHANNEL.to_owned(), 2950),
            build_dictionary_zip_bytes(
                "en_US",
                "3\nhello/S\nworld\ntelegram\n",
                "SET UTF-8\nSFX S Y 1\nSFX S 0 s .\n",
            ),
        );
        archives.insert(
            (DICTIONARIES_MANIFEST_CHANNEL.to_owned(), 2951),
            build_dictionary_zip_bytes("de_DE", "2\nHallo\nWelt\n", "SET UTF-8\n"),
        );
        archives.insert(
            (DICTIONARIES_MANIFEST_CHANNEL.to_owned(), 2952),
            build_dictionary_zip_bytes("ru_RU", "2\nпривет\nмир\n", "SET UTF-8\n"),
        );
        archives.insert(
            (DICTIONARIES_MANIFEST_CHANNEL.to_owned(), 2953),
            build_dictionary_zip_bytes("es_ES", "2\nhola\nmundo\n", "SET UTF-8\n"),
        );
        Self { entries, archives }
    }
}

impl DictionaryCloudSource for MockDictionaryCloudSource {
    fn fetch_manifest(&mut self) -> Result<Vec<DictionaryEntry>, String> {
        Ok(self.entries.clone())
    }

    fn download_dictionary_archive(
        &mut self,
        channel: &str,
        post_id: i32,
    ) -> Result<Vec<u8>, String> {
        self.archives
            .get(&(channel.to_owned(), post_id))
            .cloned()
            .ok_or_else(|| format!("Dictionary archive {channel}#{post_id} not found."))
    }
}

// ============================================================================
// ManageDictionariesState & egui Panel (`boxes/dictionaries_manager.cpp`)
// ============================================================================
