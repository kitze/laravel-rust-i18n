use laravel::config::Section;

use crate::defaults::{
    DEFAULT_COOKIE_NAME, DEFAULT_COUNTRY_HEADER, DEFAULT_GIFS_LOCALES, DEFAULT_LOCALE,
    normalize_locale_code,
};

/// Environment-driven configuration for `laravel-rust-i18n`, discovered automatically by
/// [`crate::I18nServiceProvider`].
#[derive(Debug, Clone, Section)]
#[non_exhaustive]
pub struct I18nConfig {
    /// Master switch for automatic SEO-safe locale redirects (`true` by default).
    #[env("I18N_REDIRECT_ENABLED", default = true)]
    pub redirect_enabled: bool,

    /// Canonical default locale that stays unprefixed (default `"en"`).
    #[env("I18N_DEFAULT_LOCALE", default = "en")]
    pub default_locale: String,

    /// Comma-separated list of supported locales. Empty defaults to the 40-locale `gifs` catalog.
    #[env("I18N_SUPPORTED_LOCALES", default = "")]
    pub supported_locales: String,

    /// Comma-separated exact paths or trailing-`*` prefixes that have localized equivalents
    /// (e.g. `"/,/tools,/tools/*"`). Empty defaults to `"/"`.
    #[env("I18N_LOCALIZABLE_PATHS", default = "/")]
    pub localizable_paths: String,

    /// Explicit preference cookie name (default `"site_locale"`).
    #[env("I18N_COOKIE_NAME", default = "site_locale")]
    pub cookie_name: String,

    /// Cookie max-age in seconds (default `31536000` = 1 year).
    #[env("I18N_COOKIE_MAX_AGE_SECS", default = 31_536_000)]
    pub cookie_max_age_secs: i64,

    /// Whether the locale cookie sets `HttpOnly` (`false` by default so client switchers can read/set it).
    #[env("I18N_COOKIE_HTTP_ONLY", default = false)]
    pub cookie_http_only: bool,

    /// Optional explicit `Secure` flag override for the locale cookie (`false` auto-detects from `APP_URL`).
    #[env("I18N_COOKIE_SECURE", default = false)]
    pub cookie_secure: bool,

    /// Header name carrying ISO 3166-1 alpha-2 country code (default `"cf-ipcountry"`).
    #[env("I18N_COUNTRY_HEADER", default = "cf-ipcountry")]
    pub country_header: String,

    /// Optional directory containing `<locale>.json` message catalog files loaded at startup.
    #[env("I18N_MESSAGES_DIR", default = "")]
    pub messages_dir: String,
}

impl I18nConfig {
    #[must_use]
    pub fn normalized_default_locale(&self) -> String {
        let norm = normalize_locale_code(&self.default_locale);
        if norm.is_empty() {
            DEFAULT_LOCALE.to_owned()
        } else {
            norm
        }
    }

    #[must_use]
    pub fn parsed_supported_locales(&self) -> Vec<String> {
        let default_locale = self.normalized_default_locale();
        let mut list: Vec<String> = self
            .supported_locales
            .split(',')
            .map(normalize_locale_code)
            .filter(|s| !s.is_empty())
            .collect();

        if list.is_empty() {
            list = DEFAULT_GIFS_LOCALES
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        }

        // Ensure default locale is always included first if absent.
        if !list.iter().any(|l| l.eq_ignore_ascii_case(&default_locale)) {
            list.insert(0, default_locale);
        }

        let mut deduped = Vec::with_capacity(list.len());
        for locale in list {
            if !deduped
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&locale))
            {
                deduped.push(locale);
            }
        }
        deduped
    }

    #[must_use]
    pub fn parsed_localizable_paths(&self) -> Vec<String> {
        let paths: Vec<String> = self
            .localizable_paths
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if paths.is_empty() {
            vec!["/".to_owned()]
        } else {
            paths
        }
    }

    #[must_use]
    pub fn normalized_cookie_name(&self) -> &str {
        let trimmed = self.cookie_name.trim();
        if trimmed.is_empty()
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            DEFAULT_COOKIE_NAME
        } else {
            trimmed
        }
    }

    #[must_use]
    pub fn normalized_country_header(&self) -> &str {
        let trimmed = self.country_header.trim();
        if trimmed.is_empty() {
            DEFAULT_COUNTRY_HEADER
        } else {
            trimmed
        }
    }

    #[must_use]
    pub fn normalized_messages_dir(&self) -> Option<&str> {
        let trimmed = self.messages_dir.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    #[must_use]
    pub fn clamped_max_age_secs(&self) -> i64 {
        self.cookie_max_age_secs.clamp(60, 10 * 365 * 86_400)
    }
}
