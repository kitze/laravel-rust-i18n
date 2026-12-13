use std::collections::BTreeMap;

/// Default canonical locale (`"en"`).
pub const DEFAULT_LOCALE: &str = "en";

/// Default client-readable explicit locale preference cookie (`"site_locale"`).
pub const DEFAULT_COOKIE_NAME: &str = "site_locale";

/// Default Cloudflare geo-IP country header (`"cf-ipcountry"`).
pub const DEFAULT_COUNTRY_HEADER: &str = "cf-ipcountry";

/// Default `site_locale` cookie max-age (1 year = 31,536,000 seconds).
pub const DEFAULT_COOKIE_MAX_AGE_SECS: i64 = 31_536_000;

/// Canonical `Vary` header emitted on SEO-safe locale redirect responses.
pub const LOCALE_VARY_HEADER: &str = "Accept-Language, CF-IPCountry, Cookie";

/// All 40 locales shipped by default (matching `gifs.so` production i18n catalog).
pub const DEFAULT_GIFS_LOCALES: &[&str] = &[
    "en", "es", "pt", "de", "fr", "ja", "ko", "zh", "it", "nl", "pl", "tr", "ru", "sv", "hi", "uk",
    "id", "vi", "th", "cs", "ro", "da", "fi", "el", "mk", "hr", "sr", "bg", "hu", "sk", "sl", "bs",
    "sq", "nb", "lt", "lv", "et", "ms", "tl", "ca",
];

/// Native display names for the 40 default locales plus common regional/script variants.
#[must_use]
pub fn native_locale_name(code: &str) -> Option<&'static str> {
    match normalize_locale_code(code).as_str() {
        "ar" => Some("العربية"),
        "bg" => Some("Български"),
        "bs" => Some("Bosanski"),
        "ca" => Some("Català"),
        "cs" => Some("Čeština"),
        "da" => Some("Dansk"),
        "de" => Some("Deutsch"),
        "el" => Some("Ελληνικά"),
        "en" => Some("English"),
        "es" => Some("Español"),
        "et" => Some("Eesti"),
        "fa" => Some("فارسی"),
        "fi" => Some("Suomi"),
        "fr" => Some("Français"),
        "he" => Some("עברית"),
        "hi" => Some("हिन्दी"),
        "hr" => Some("Hrvatski"),
        "hu" => Some("Magyar"),
        "id" => Some("Bahasa Indonesia"),
        "it" => Some("Italiano"),
        "ja" => Some("日本語"),
        "ko" => Some("한국어"),
        "lt" => Some("Lietuvių"),
        "lv" => Some("Latviešu"),
        "mk" => Some("Македонски"),
        "ms" => Some("Bahasa Melayu"),
        "nb" => Some("Norsk bokmål"),
        "nl" => Some("Nederlands"),
        "pl" => Some("Polski"),
        "pt" => Some("Português"),
        "pt-BR" => Some("Português (Brasil)"),
        "pt-PT" => Some("Português (Portugal)"),
        "ro" => Some("Română"),
        "ru" => Some("Русский"),
        "sk" => Some("Slovenčina"),
        "sl" => Some("Slovenščina"),
        "sq" => Some("Shqip"),
        "sr" => Some("Српски"),
        "sv" => Some("Svenska"),
        "th" => Some("ไทย"),
        "tl" => Some("Filipino"),
        "tr" => Some("Türkçe"),
        "uk" => Some("Українська"),
        "ur" => Some("اردو"),
        "vi" => Some("Tiếng Việt"),
        "zh" | "zh-Hans" => Some("简体中文"),
        "zh-Hant" => Some("繁體中文"),
        _ => None,
    }
}

/// Returns `true` for right-to-left locales, honoring explicit BCP 47 script subtags (e.g.
/// `pa-Arab` and `az-Arab` are RTL; `ar-Latn` is LTR) before falling back to primary language
/// subtags (`ar`, `he`, `fa`, `ur`, `yi`, `ps`, `dv`, `ckb`, `sd`, `ug`, and legacy `iw`/`ji`).
#[must_use]
pub fn is_rtl_locale(code: &str) -> bool {
    let norm = normalize_locale_code(code);
    if norm.is_empty() {
        return false;
    }

    let mut subtags = norm.split('-');
    let primary = subtags.next().unwrap_or("");

    // Scan subtags before any singleton extension (`-u-`, `-t-`, `-x-`) for an explicit 4-letter
    // ISO 15924 script subtag. When present, script direction takes precedence over the language.
    for subtag in subtags {
        if subtag.len() == 1 {
            break;
        }
        if subtag.len() == 4 && subtag.bytes().all(|b| b.is_ascii_alphabetic()) {
            return is_rtl_script(subtag);
        }
    }

    matches!(
        primary,
        "ar" | "he" | "iw" | "fa" | "ur" | "yi" | "ji" | "ps" | "dv" | "ckb" | "sd" | "ug"
    )
}

fn is_rtl_script(script: &str) -> bool {
    matches!(
        script,
        "Adlm"
            | "Arab"
            | "Armi"
            | "Avst"
            | "Chrs"
            | "Cprt"
            | "Egyd"
            | "Elym"
            | "Hatr"
            | "Hebr"
            | "Hung"
            | "Khar"
            | "Lydi"
            | "Mand"
            | "Mani"
            | "Mend"
            | "Merc"
            | "Mero"
            | "Narb"
            | "Nbat"
            | "Nkoo"
            | "Orkh"
            | "Palm"
            | "Phli"
            | "Phlp"
            | "Phnx"
            | "Prti"
            | "Rohg"
            | "Samr"
            | "Sarb"
            | "Sogd"
            | "Sogo"
            | "Syrc"
            | "Thaa"
            | "Yezi"
    )
}

/// Normalizes a BCP 47 locale tag (`zh_tw` → `zh-TW`, `zh-hant` → `zh-Hant`, `PT-br` → `pt-BR`).
#[must_use]
pub fn normalize_locale_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    for (idx, part) in trimmed.split(['-', '_']).enumerate() {
        if part.is_empty() {
            continue;
        }
        if idx == 0 {
            parts.push(part.to_ascii_lowercase());
        } else if part.len() == 4 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            // Script subtag (ISO 15924): TitleCase (`Hans`, `Hant`, `Latn`, `Cyrl`).
            let mut chars = part.chars();
            if let Some(first) = chars.next() {
                parts.push(format!(
                    "{}{}",
                    first.to_ascii_uppercase(),
                    chars.as_str().to_ascii_lowercase()
                ));
            }
        } else if part.len() == 2 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            // Region subtag (ISO 3166-1 alpha-2): UPPERCASE (`BR`, `PT`, `HK`, `TW`, `US`).
            parts.push(part.to_ascii_uppercase());
        } else {
            parts.push(part.to_ascii_lowercase());
        }
    }
    parts.join("-")
}

/// Default ISO 3166-1 alpha-2 country-to-locale fallback map covering the 40-locale `gifs` set.
///
/// Each country maps to exactly one locale (e.g., `CY` → `el`, `NO` → `nb`, `PH` → `tl`, `BR`/`PT`
/// → `pt`, 19 Spanish-speaking countries → `es`).
#[must_use]
pub fn default_country_locale_map() -> BTreeMap<String, String> {
    const ENTRIES: &[(&str, &[&str])] = &[
        ("bg", &["BG"]),
        ("bs", &["BA"]),
        ("ca", &["AD"]),
        ("cs", &["CZ"]),
        ("da", &["DK", "FO", "GL"]),
        ("de", &["DE", "AT", "LI"]),
        ("el", &["GR", "CY"]),
        (
            "es",
            &[
                "ES", "MX", "AR", "CO", "CL", "PE", "VE", "EC", "GT", "CU", "BO", "DO", "HN", "PY",
                "SV", "NI", "CR", "PA", "UY",
            ],
        ),
        ("et", &["EE"]),
        ("fi", &["FI"]),
        ("fr", &["FR", "MC", "LU"]),
        ("hi", &["IN"]),
        ("hr", &["HR"]),
        ("hu", &["HU"]),
        ("id", &["ID"]),
        ("it", &["IT", "SM", "VA"]),
        ("ja", &["JP"]),
        ("ko", &["KR"]),
        ("lt", &["LT"]),
        ("lv", &["LV"]),
        ("mk", &["MK"]),
        ("ms", &["MY", "BN"]),
        ("nb", &["NO"]),
        ("nl", &["NL"]),
        ("pl", &["PL"]),
        ("pt", &["BR", "PT", "AO", "MZ"]),
        ("ro", &["RO", "MD"]),
        ("ru", &["RU", "BY", "KZ"]),
        ("sk", &["SK"]),
        ("sl", &["SI"]),
        ("sq", &["AL", "XK"]),
        ("sr", &["RS"]),
        ("sv", &["SE"]),
        ("th", &["TH"]),
        ("tl", &["PH"]),
        ("tr", &["TR"]),
        ("uk", &["UA"]),
        ("vi", &["VN"]),
        ("zh", &["CN", "TW", "HK", "MO"]),
    ];

    let mut map = BTreeMap::new();
    for (locale, countries) in ENTRIES {
        for country in *countries {
            map.insert((*country).to_owned(), (*locale).to_owned());
        }
    }
    map
}

/// Default macrolanguage, legacy ISO-639, and regional/script alias map.
///
/// Keys are lowercase normalized tags (e.g. `"no"`, `"nn"`, `"fil"`, `"zh-hk"`, `"zh-tw"`), and
/// values are ordered fallback targets tried in sequence against the app's supported locales.
#[must_use]
pub fn default_language_aliases() -> BTreeMap<String, Vec<String>> {
    let entries: &[(&str, &[&str])] = &[
        // Norwegian macrolanguage & Nynorsk → Bokmål (`nb`)
        ("no", &["nb"]),
        ("nn", &["nb"]),
        // Filipino → Tagalog/Filipino (`tl`)
        ("fil", &["tl"]),
        // Traditional Chinese regions → `zh-Hant`, falling back to `zh`
        ("zh-hk", &["zh-Hant", "zh"]),
        ("zh-tw", &["zh-Hant", "zh"]),
        ("zh-mo", &["zh-Hant", "zh"]),
        ("zh-hant", &["zh-Hant", "zh"]),
        ("zh-hant-tw", &["zh-Hant", "zh"]),
        ("zh-hant-hk", &["zh-Hant", "zh"]),
        ("zh-hant-mo", &["zh-Hant", "zh"]),
        // Simplified Chinese regions → `zh-Hans`, falling back to `zh`
        ("zh-cn", &["zh-Hans", "zh"]),
        ("zh-sg", &["zh-Hans", "zh"]),
        ("zh-hans", &["zh-Hans", "zh"]),
        ("zh-hans-cn", &["zh-Hans", "zh"]),
        ("zh-hans-sg", &["zh-Hans", "zh"]),
        // Portuguese regional variants → regional if supported, else `pt`
        ("pt-br", &["pt-BR", "pt"]),
        ("pt-pt", &["pt-PT", "pt"]),
        // Legacy ISO-639 codes & regional equivalences
        ("iw", &["he"]),
        ("in", &["id"]),
        ("ji", &["yi"]),
        ("mo", &["ro"]),
        ("sh", &["hr", "sr", "bs"]),
    ];

    entries
        .iter()
        .map(|(k, targets)| {
            (
                (*k).to_owned(),
                targets.iter().map(|t| (*t).to_owned()).collect(),
            )
        })
        .collect()
}
