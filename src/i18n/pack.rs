//! Language packs: the registry of languages, and reading, checking, caching
//! and downloading their JSON files.
//!
//! A pack is text only, but it is still downloaded data. The exe holds each
//! pack's SHA-256, so it does not matter which server delivered it, and every
//! string is checked before use: one that is missing or unusable shows the
//! English instead.

use super::{EN, Strings, en::KEYS, placeholder};
use crate::config::{self, Config};
use crate::json;
use std::path::PathBuf;

/// Largest pack accepted (the English text is about 15 KB).
const MAX_PACK_BYTES: usize = 256 * 1024;

/// A UI language. The first entry of [`LANGUAGES`] is built-in English.
#[derive(Debug)]
pub struct Language {
    /// BCP 47 tag: the config value and the name of the file in `lang/`.
    pub tag: &'static str,
    /// The language's own name for itself.
    pub name: &'static str,
    pub english_name: &'static str,
    /// Shown, in this language, to someone whose Windows uses it but who has
    /// not chosen a language yet.
    pub hint: &'static str,
    /// SHA-256 of `lang/<tag>.json`; empty for a language that needs no download.
    sha256: &'static str,
}

/// Every language offered in F2. To add one: add `lang/<tag>.json` and an entry
/// here (`cargo test` prints the hash to enter).
pub static LANGUAGES: &[Language] = &[
    Language {
        tag: "en",
        name: "English",
        english_name: "English",
        hint: "",
        sha256: "",
    },
    Language {
        tag: "de",
        name: "Deutsch",
        english_name: "German",
        hint: "[Für Deutsch F2 drücken]",
        sha256: "e07132c9e6567ecddd19695d624b3356b36b83b7508742ee877403e2532c3b2a",
    },
    Language {
        tag: "es",
        name: "Español",
        english_name: "Spanish",
        hint: "[Presione F2 para cambiar a español]",
        sha256: "b16e1b2233f4a5319b02d59b5cfa501c4e51cc4c8e01025e58267fb4b8ba0e9d",
    },
    Language {
        tag: "fr",
        name: "Français",
        english_name: "French",
        hint: "[Appuyez sur F2 pour passer en français]",
        sha256: "7ce0cabef4f4839915bbddaf936eb570ee61768819ef602ec3f6ce678f4521c4",
    },
    Language {
        tag: "it",
        name: "Italiano",
        english_name: "Italian",
        hint: "[Premi F2 per passare all'italiano]",
        sha256: "2d1bdfa0584503b767dfcc992acf17ccc2bf7748fc169f0b2e9f9d904f363082",
    },
    Language {
        tag: "ja",
        name: "日本語",
        english_name: "Japanese",
        hint: "[F2 キーで日本語に切り替え]",
        sha256: "b3d13959eb399a7e699da52c910c898754c156eff96e1524f1fce4a27106e14e",
    },
    Language {
        tag: "ko",
        name: "한국어",
        english_name: "Korean",
        hint: "[F2 키를 눌러 한국어로 전환]",
        sha256: "d293e966e5d7b4756844d2a6a202d093de0c14ac713009e481cf13731e995398",
    },
    Language {
        tag: "pl",
        name: "Polski",
        english_name: "Polish",
        hint: "[Naciśnij F2, aby przełączyć na polski]",
        sha256: "2126d3ad02373c0e35bba478e37f392be310fb3b0d2a2e8afab0e197d1d79cc6",
    },
    Language {
        tag: "pt-BR",
        name: "Português (Brasil)",
        english_name: "Brazilian Portuguese",
        hint: "[Pressione F2 para mudar para português]",
        sha256: "237efde6634a5e70b2560caa6e918836e4b986988f3dd2aedfe9ec8c20ca65a5",
    },
    Language {
        tag: "ru",
        name: "Русский",
        english_name: "Russian",
        hint: "[Нажмите F2, чтобы переключиться на русский]",
        sha256: "98d898731381c36155efe011f29bb18b786d9597299f7fc1451639a851cb951b",
    },
    Language {
        tag: "tr",
        name: "Türkçe",
        english_name: "Turkish",
        hint: "[Türkçe için F2'ye basın]",
        sha256: "f3fb73b3596b421c7645c0a4d6d395f6048b9f007c3e0650e7c6fc2946617734",
    },
    Language {
        tag: "zh-Hans",
        name: "简体中文",
        english_name: "Simplified Chinese",
        hint: "[按 F2 可切换为中文]",
        sha256: "4398eb95e9b7e83376d23e9e5f2cb7af610787026bd88f58d676e4845c69216e",
    },
    Language {
        tag: "zh-Hant",
        name: "繁體中文",
        english_name: "Traditional Chinese",
        hint: "[按 F2 可切換為中文]",
        sha256: "f54c42421590d9f64b7fd4deb5179b524e51c3f14bdae80732dadc20dc8e9dc3",
    },
];

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        self.tag == other.tag
    }
}

impl Language {
    pub fn english() -> &'static Language {
        &LANGUAGES[0]
    }

    /// Needs no download.
    pub fn is_built_in(&self) -> bool {
        self.sha256.is_empty()
    }

    /// The language with exactly this tag.
    pub fn from_tag(tag: &str) -> Option<&'static Language> {
        LANGUAGES
            .iter()
            .find(|language| language.tag.eq_ignore_ascii_case(tag))
    }

    /// The language that serves a Windows language name such as `zh-CN`.
    pub fn for_locale(locale: &str) -> Option<&'static Language> {
        let mut subtags = locale.split(['-', '_']);
        let primary = subtags.next()?;
        if primary.eq_ignore_ascii_case("zh") {
            let has = |names: &[&str]| {
                subtags
                    .clone()
                    .any(|subtag| names.iter().any(|name| subtag.eq_ignore_ascii_case(name)))
            };
            // Without a script subtag these regions write Traditional Chinese.
            let traditional = !has(&["Hans"]) && has(&["Hant", "TW", "HK", "MO"]);
            return Self::from_tag(if traditional { "zh-Hant" } else { "zh-Hans" });
        }
        if primary.eq_ignore_ascii_case("pt") {
            // Portugal's Portuguese has no pack of its own.
            return Self::from_tag("pt-BR");
        }
        Self::from_tag(primary)
    }

    /// True if a usable copy is on disk (or none is needed).
    pub fn is_downloaded(&self) -> bool {
        self.is_built_in() || cache_path(self).is_some_and(|path| path.is_file())
    }
}

/// The Windows display languages, most preferred first.
#[cfg(windows)]
pub fn windows_languages() -> Vec<String> {
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    use windows::core::PWSTR;

    let mut count = 0;
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    let result = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut len,
        )
    };
    if result.is_err() {
        return Vec::new();
    }
    // NUL-separated names, ended by an empty one.
    buffer[..(len as usize).min(buffer.len())]
        .split(|&unit| unit == 0)
        .take_while(|name| !name.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

#[cfg(not(windows))]
pub fn windows_languages() -> Vec<String> {
    Vec::new()
}

/// The first of `locales` that htop-win has a language for.
pub fn detect(locales: &[String]) -> Option<&'static Language> {
    locales
        .iter()
        .find_map(|locale| Language::for_locale(locale))
}

/// A parsed pack. Its text is leaked: the UI may show it for the rest of the
/// session, and a pack is read once per language the user switches to.
pub struct Pack {
    pub tag: String,
    pub strings: &'static Strings,
    /// What is wrong with it, for translators. Each affected string is English.
    pub problems: Vec<String>,
}

/// Read a pack's JSON. Fails only if the file as a whole is unusable; problems
/// with single strings are listed in the result.
pub fn parse(bytes: &[u8]) -> Result<Pack, String> {
    if bytes.len() > MAX_PACK_BYTES {
        return Err(format!("larger than {MAX_PACK_BYTES} bytes"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8 text")?;
    let root = json::parse(text.trim_start_matches('\u{feff}')).ok_or("not valid JSON")?;
    let field = |name: &str| root.get(name).and_then(json::Value::as_str);
    let tag = field("language").ok_or("\"language\" is missing")?;
    match field("direction") {
        Some("ltr") => {}
        Some("rtl") => return Err("right-to-left text needs a newer htop-win".into()),
        _ => return Err("\"direction\" must be \"ltr\"".into()),
    }
    let Some(json::Value::Object(entries)) = root.get("strings") else {
        return Err("\"strings\" is missing".into());
    };

    let strings = Box::leak(Box::new(EN));
    let mut problems = Vec::new();
    let east_asian = ["zh", "ja", "ko"]
        .iter()
        .any(|language| tag.starts_with(language));
    // All text goes into one allocation that the table then points into.
    let mut all = String::with_capacity(text.len());
    let mut ends = Vec::with_capacity(KEYS.len());
    let mut known = 0;
    for (key, english) in KEYS.iter().zip(EN.values()) {
        match entries.get(*key).and_then(json::Value::as_str) {
            None => problems.push(format!("{key}: not translated")),
            Some(text) => {
                known += 1;
                match check(key, english, text, east_asian) {
                    Ok(()) => all.push_str(text),
                    Err(problem) => problems.push(format!("{key}: {problem}")),
                }
            }
        }
        ends.push(all.len());
    }
    let mut rest: &'static str = Box::leak(all.into_boxed_str());
    let mut start = 0;
    for (slot, end) in strings.values_mut().iter_mut().zip(ends) {
        let text;
        (text, rest) = rest.split_at(end - start);
        start = end;
        if !text.is_empty() {
            *slot = text;
        }
    }
    if known < entries.len() {
        let mut unknown: Vec<_> = entries
            .keys()
            .filter(|key| !KEYS.contains(&key.as_str()))
            .map(|key| format!("{key}: no such string"))
            .collect();
        unknown.sort_unstable();
        problems.append(&mut unknown);
    }
    Ok(Pack {
        tag: tag.to_string(),
        strings,
        problems,
    })
}

/// The most cells a string may take where a longer one would push the process
/// table apart.
fn max_cells(key: &str) -> usize {
    match key.split('_').next() {
        Some("col") => 9,
        Some("class") => 6,
        Some("cell") => 4,
        _ => usize::MAX,
    }
}

/// Can `text` stand in for `english`?
fn check(key: &str, english: &str, text: &str, east_asian: bool) -> Result<(), String> {
    use unicode_width::UnicodeWidthStr;

    if text.is_empty() {
        return Err("empty".into());
    }
    let max = max_cells(key);
    if text.width() > max {
        return Err(format!(
            "{} cells wide, but only {max} fit there",
            text.width()
        ));
    }
    if text.trim() != text {
        return Err("starts or ends with a space".into());
    }
    if placeholders(text) != placeholders(english) {
        return Err(format!("must use the same {{0}}, {{1}} as \"{english}\""));
    }
    for ch in text.chars() {
        let allowed_newline = ch == '\n' && english.contains('\n');
        // Besides control characters, refuse the invisible ones that reorder
        // the text around them.
        if (ch.is_control() && !allowed_newline)
            || matches!(ch, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
        {
            return Err(format!(
                "contains the control character U+{:04X}",
                ch as u32
            ));
        }
        if east_asian && is_ambiguous_width(ch) && !EN.values().iter().any(|en| en.contains(ch)) {
            return Err(format!(
                "{ch} is one or two cells wide depending on the font"
            ));
        }
    }
    Ok(())
}

/// Which of `{0}`..`{9}` appear, as a bit set.
fn placeholders(text: &str) -> u16 {
    text.char_indices()
        .filter(|&(_, ch)| ch == '{')
        .filter_map(|(at, _)| placeholder(&text[at..]))
        .fold(0, |set, index| set | 1 << index)
}

/// East Asian consoles may draw these two cells wide where the layout counts
/// one (`…`, `·`, `“`), which would shift everything after them.
fn is_ambiguous_width(ch: char) -> bool {
    use unicode_width::UnicodeWidthChar;
    ch.width() != ch.width_cjk()
}

fn cache_path(language: &Language) -> Option<PathBuf> {
    Some(
        Config::data_dir()?
            .join("lang")
            .join(format!("{}.json", language.tag)),
    )
}

/// The downloaded copy of a language's pack, if there is a usable one. It may
/// be an older version's: strings added since then show in English.
pub fn load_cached(language: &Language) -> Option<&'static Strings> {
    if language.is_built_in() {
        return Some(&EN);
    }
    let bytes = std::fs::read(cache_path(language)?).ok()?;
    let pack = parse(&bytes).ok()?;
    (pack.tag == language.tag).then_some(pack.strings)
}

/// The downloaded copy is the exact pack this version was released with.
pub fn is_current(language: &Language) -> bool {
    cache_path(language)
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| sha256_hex(&bytes))
        .as_deref()
        == Some(language.sha256)
}

/// Download a language's pack, check it and keep a copy. Blocks on the network.
pub fn download(language: &Language) -> Result<&'static Strings, String> {
    // The API host comes first because raw.githubusercontent.com is blocked on
    // many networks in mainland China. The hash makes both equally trusted.
    let path = format!("lang/{}.json", language.tag);
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    let sources = [
        format!("https://api.github.com/repos/faratech/htop-win/contents/{path}?ref={version}"),
        format!("https://raw.githubusercontent.com/faratech/htop-win/{version}/{path}"),
    ];
    let mut error = String::new();
    for url in &sources {
        let result = crate::installer::http_get(
            url,
            Some("Accept: application/vnd.github.raw"),
            MAX_PACK_BYTES,
        )
        .map_err(|e| e.to_string())
        .and_then(|bytes| accept(language, &bytes));
        match result {
            Ok(strings) => return Ok(strings),
            Err(e) => error = e,
        }
    }
    Err(error)
}

/// Check downloaded bytes against the expected hash, then cache and parse them.
fn accept(language: &Language, bytes: &[u8]) -> Result<&'static Strings, String> {
    if sha256_hex(bytes).as_deref() != Some(language.sha256) {
        return Err("the downloaded file is not the expected one".into());
    }
    let pack = parse(bytes)?;
    // Without a cached copy the language still works until htop-win exits.
    if let Some(path) = cache_path(language) {
        let _ = config::write_file(&path, bytes);
    }
    Ok(pack.strings)
}

#[cfg(windows)]
fn sha256_hex(bytes: &[u8]) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

    let mut digest = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) }
        .is_ok()
        .then(|| digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(windows))]
fn sha256_hex(_bytes: &[u8]) -> Option<String> {
    None
}

#[cfg(test)]
#[path = "../../tests/common/packs.rs"]
mod packs;

#[cfg(test)]
mod tests {
    use super::packs::PACKS;
    use super::*;

    fn bytes(tag: &str) -> &'static [u8] {
        PACKS.iter().find(|(name, _)| *name == tag).unwrap().1
    }

    fn pack(strings: &str) -> Pack {
        parse(
            format!(r#"{{"language":"zh-Hans","direction":"ltr","strings":{{{strings}}}}}"#)
                .as_bytes(),
        )
        .unwrap()
    }

    fn problem<'a>(pack: &'a Pack, key: &str) -> &'a str {
        let prefix = format!("{key}: ");
        pack.problems
            .iter()
            .find_map(|problem| problem.strip_prefix(&prefix))
            .unwrap_or("")
    }

    #[test]
    fn windows_languages_map_to_packs() {
        let tag = |locale| Language::for_locale(locale).map(|language| language.tag);
        for simplified in [
            "zh-CN",
            "zh-SG",
            "zh",
            "zh-Hans",
            "zh-Hans-CN",
            "zh-Hans-HK",
        ] {
            assert_eq!(tag(simplified), Some("zh-Hans"), "{simplified}");
        }
        for traditional in ["zh-TW", "zh-HK", "zh-MO", "zh-Hant", "zh-Hant-TW", "ZH-tw"] {
            assert_eq!(tag(traditional), Some("zh-Hant"), "{traditional}");
        }
        for (locale, language) in [
            ("en-US", "en"),
            ("de-AT", "de"),
            ("es-MX", "es"),
            ("fr-CA", "fr"),
            ("it-IT", "it"),
            ("ja-JP", "ja"),
            ("ko-KR", "ko"),
            ("pl-PL", "pl"),
            ("pt-BR", "pt-BR"),
            ("pt-PT", "pt-BR"),
            ("ru-RU", "ru"),
            ("tr-TR", "tr"),
        ] {
            assert_eq!(tag(locale), Some(language), "{locale}");
        }
        assert_eq!(tag("nl-NL"), None);
        assert_eq!(tag(""), None);

        let detect = |list: &[&str]| {
            let list: Vec<String> = list.iter().map(|locale| locale.to_string()).collect();
            super::detect(&list).map(|language| language.tag)
        };
        assert_eq!(detect(&["nl-NL", "zh-CN", "en-US"]), Some("zh-Hans"));
        assert_eq!(detect(&["en-GB", "zh-CN"]), Some("en"));
        assert_eq!(detect(&["nl-NL"]), None);
        assert_eq!(detect(&[]), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_reports_its_display_languages() {
        let languages = windows_languages();
        assert!(!languages.is_empty());
        assert!(languages.iter().all(|tag| tag.is_ascii()), "{languages:?}");
    }

    #[cfg(windows)]
    #[test]
    fn registry_hashes_match_the_packs() {
        assert_eq!(
            sha256_hex(b"abc").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        for (tag, bytes) in PACKS {
            assert_eq!(
                sha256_hex(bytes).as_deref(),
                Some(Language::from_tag(tag).unwrap().sha256),
                "lang/{tag}.json changed: put the hash on the left in LANGUAGES"
            );
        }
    }

    #[test]
    fn shipped_packs_are_complete_and_clean() {
        let tags: Vec<_> = PACKS.iter().map(|(tag, _)| *tag).collect();
        let registered: Vec<_> = LANGUAGES[1..].iter().map(|l| l.tag).collect();
        assert_eq!(tags, registered, "tests/common/packs.rs and LANGUAGES");
        for (tag, bytes) in PACKS {
            let pack = parse(bytes).unwrap();
            assert_eq!(pack.tag, *tag);
            assert_eq!(pack.problems, Vec::<String>::new(), "{tag}");
        }
    }

    /// The help screen names tabs, columns, menu items and meter modes.
    #[test]
    fn help_uses_the_names_on_screen() {
        for (tag, bytes) in PACKS {
            let tr = parse(bytes).unwrap().strings;
            for (text, names) in [
                (tr.help_next_tab, vec![tr.tab_main, tr.tab_io]),
                (
                    tr.help_gpu_note,
                    vec![
                        tr.meter_gpu,
                        tr.meter_npu,
                        tr.col_gpu,
                        tr.col_gpu_memory,
                        tr.col_npu,
                        tr.col_npu_memory,
                        tr.setup_columns,
                    ],
                ),
                (
                    tr.help_click_meter,
                    vec![tr.mode_bar, tr.mode_text, tr.mode_graph],
                ),
            ] {
                for name in names {
                    assert!(text.contains(name), "{tag}: {name:?} is not in {text:?}");
                }
            }
        }
    }

    #[test]
    fn unusable_strings_fall_back_to_english_one_by_one() {
        let pack = pack(
            r#""key_help":"帮助","key_quit":"","key_kill":" 终止","suspend_done":"已挂起",
               "resume_done":"已恢复 {1}","kill_pid":"P\u001b[2J","kill_name":"a\nb",
               "kill_command":"\u202egnp","yes":"是…","no":"否，","setup_irix_mode":"N×100%",
               "help_tag_note":"一\n二","made_up":"x","col_priority":"优先级",
               "col_user":"用户名称列","class_high":"非常高级","cell_running":"运行中""#,
        );
        assert_eq!(pack.strings.col_priority, "优先级");
        assert_eq!(pack.strings.key_help, "帮助");
        assert_eq!(pack.strings.no, "否，");
        assert_eq!(pack.strings.setup_irix_mode, "N×100%");
        assert_eq!(pack.strings.help_tag_note, "一\n二");
        for (key, shown, english) in [
            ("key_quit", pack.strings.key_quit, EN.key_quit),
            ("key_kill", pack.strings.key_kill, EN.key_kill),
            ("suspend_done", pack.strings.suspend_done, EN.suspend_done),
            ("resume_done", pack.strings.resume_done, EN.resume_done),
            ("kill_pid", pack.strings.kill_pid, EN.kill_pid),
            ("kill_name", pack.strings.kill_name, EN.kill_name),
            ("kill_command", pack.strings.kill_command, EN.kill_command),
            ("yes", pack.strings.yes, EN.yes),
            ("col_user", pack.strings.col_user, EN.col_user),
            ("class_high", pack.strings.class_high, EN.class_high),
            ("cell_running", pack.strings.cell_running, EN.cell_running),
            ("title_help", pack.strings.title_help, EN.title_help),
        ] {
            assert_eq!(shown, english, "{key}");
            assert_ne!(problem(&pack, key), "", "{key}");
        }
        assert_eq!(problem(&pack, "made_up"), "no such string");
        assert_eq!(problem(&pack, "key_help"), "");
    }

    #[test]
    fn unusable_files_are_refused() {
        let error = |text: &str| parse(text.as_bytes()).err().unwrap_or_default();
        assert!(error("nonsense").contains("JSON"));
        assert!(error("{}").contains("language"));
        assert!(error(r#"{"language":"ar","strings":{}}"#).contains("direction"));
        assert!(
            error(r#"{"language":"ar","direction":"rtl","strings":{}}"#).contains("right-to-left")
        );
        assert!(error(r#"{"language":"x","direction":"ltr"}"#).contains("strings"));
        assert!(parse(&[0xff, 0xfe]).is_err());
        assert!(parse(&vec![b' '; MAX_PACK_BYTES + 1]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_download_that_is_not_the_pinned_pack_is_refused() {
        let language = Language::from_tag("zh-Hans").unwrap();
        let mut altered = bytes("zh-Hans").to_vec();
        *altered.last_mut().unwrap() = b' ';
        assert!(accept(language, &altered).is_err());
        assert!(accept(language, b"").is_err());
    }
}
