use std::borrow::Cow;
use std::collections::BTreeMap;

use laravel::cookie::{Cookie, Removal, SameSite};
use laravel::head::Head;
use laravel::http::{Method, Request, Response, StatusCode};
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::is_bot_with_extra;
use crate::config::I18nConfig;
use crate::defaults::{
    DEFAULT_COOKIE_MAX_AGE_SECS, DEFAULT_COOKIE_NAME, DEFAULT_COUNTRY_HEADER, DEFAULT_GIFS_LOCALES,
    DEFAULT_LOCALE, LOCALE_VARY_HEADER, default_country_locale_map, default_language_aliases,
    is_rtl_locale, native_locale_name, normalize_locale_code,
};
use crate::error::I18nError;
use crate::middleware::CapturedLocaleCookie;

/// One parsed entry from an HTTP `Accept-Language` header.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptLanguageTag {
    /// Normalized full BCP 47 tag (e.g. `"zh-Hant"`, `"pt-BR"`, `"no-NO"`).
    pub tag: String,
    /// Lowercase primary language subtag (e.g. `"zh"`, `"pt"`, `"no"`).
    pub primary: String,
    /// Quality weight in `(0.0, 1.0]`.
    pub quality: f32,
}

struct ParsedAcceptLanguage {
    accepted: Vec<AcceptLanguageTag>,
    excluded: Vec<String>,
}

/// Parses an HTTP `Accept-Language` header into entries sorted by descending `q=` weight,
/// preserving header order on ties and discarding zero/invalid weights.
#[must_use]
pub fn parse_accept_language(header: &str) -> Vec<AcceptLanguageTag> {
    parse_accept_language_detailed(header).accepted
}

fn parse_accept_language_detailed(header: &str) -> ParsedAcceptLanguage {
    let mut indexed: Vec<(usize, u16, AcceptLanguageTag)> = Vec::new();
    let mut excluded: Vec<String> = Vec::new();

    for (idx, part) in header.split(',').enumerate() {
        let mut segments = part.trim().split(';');
        let Some(raw_tag) = segments.next().map(str::trim) else {
            continue;
        };
        if raw_tag.is_empty() {
            continue;
        }

        let is_wildcard = raw_tag == "*";
        let normalized = if is_wildcard {
            "*".to_owned()
        } else {
            if !is_valid_locale_segment(raw_tag) {
                continue;
            }
            let norm = normalize_locale_code(raw_tag);
            if norm.is_empty()
                || !norm
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                continue;
            }
            norm
        };

        let mut q_thousandths: u16 = 1000;
        let mut seen_q = false;
        let mut invalid = false;
        for param in segments {
            let param = param.trim();
            if param.is_empty() {
                continue;
            }
            if let Some((k, v)) = param.split_once('=')
                && k.trim().eq_ignore_ascii_case("q")
            {
                if seen_q {
                    invalid = true;
                    break;
                }
                seen_q = true;
                let Some(parsed) = parse_qvalue_thousandths(v.trim()) else {
                    invalid = true;
                    break;
                };
                q_thousandths = parsed;
            }
        }
        if invalid {
            continue;
        }

        if q_thousandths == 0 {
            if !excluded
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&normalized))
            {
                excluded.push(normalized);
            }
            continue;
        }

        if is_wildcard {
            continue;
        }

        let primary = normalized
            .split('-')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if primary.is_empty() {
            continue;
        }

        indexed.push((
            idx,
            q_thousandths,
            AcceptLanguageTag {
                tag: normalized,
                primary,
                quality: f32::from(q_thousandths) / 1000.0,
            },
        ));
    }

    indexed.sort_by(|(idx_a, q_a, _), (idx_b, q_b, _)| q_b.cmp(q_a).then_with(|| idx_a.cmp(idx_b)));

    ParsedAcceptLanguage {
        accepted: indexed.into_iter().map(|(_, _, tag)| tag).collect(),
        excluded,
    }
}

/// Parses an RFC 9110 `qvalue` (`( "0" [ "." 0*3DIGIT ] ) / ( "1" [ "." 0*3("0") ] )`)
/// into integer thousandths in `0..=1000`.
fn parse_qvalue_thousandths(raw: &str) -> Option<u16> {
    if raw == "0" {
        return Some(0);
    }
    if raw == "1" {
        return Some(1000);
    }
    if let Some(frac) = raw.strip_prefix("0.") {
        if frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut value: u16 = 0;
        let mut scale: u16 = 100;
        for b in frac.bytes() {
            value += u16::from(b - b'0') * scale;
            scale /= 10;
        }
        return Some(value);
    }
    if let Some(frac) = raw.strip_prefix("1.") {
        if frac.len() > 3 || !frac.bytes().all(|b| b == b'0') {
            return None;
        }
        return Some(1000);
    }
    None
}

/// Returns `true` when `raw` is a well-formed locale token with nonempty ASCII alphanumeric
/// subtags separated by single `-` or `_` delimiters (rejecting leading, trailing, or
/// consecutive separators such as `de-`, `_de`, or `de__`).
fn is_valid_locale_segment(raw: &str) -> bool {
    if raw.is_empty() {
        return false;
    }
    raw.split(['-', '_'])
        .all(|subtag| !subtag.is_empty() && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Result of splitting a URL pathname into its locale prefix and canonical unprefixed path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalePath {
    pub locale: String,
    pub path: String,
}

/// One `<link rel="alternate" hreflang="..." href="...">` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HreflangLink {
    pub hreflang: String,
    pub href: String,
}

/// Locale descriptor serialized inside Inertia shared props.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleInfo {
    pub code: String,
    pub native_name: String,
    pub is_default: bool,
    pub rtl: bool,
}

/// Ready-to-share Inertia props payload describing active locale, switcher options, and optional
/// translated message dictionary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleProps {
    pub locale: String,
    pub default_locale: String,
    pub dir: String,
    pub cookie_name: String,
    pub cookie_max_age_secs: i64,
    pub supported_locales: Vec<LocaleInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messages: Option<Value>,
}

/// Outcome of evaluating whether an incoming HTTP request should be SEO-safely redirected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RedirectDecision {
    /// Stay on the requested URL (bot, non-GET/HEAD, cookie override, non-localizable path, or
    /// default locale matched).
    None,
    /// Emit a `302 Found` redirect with `Vary: Accept-Language, <country-header>, Cookie`.
    Redirect {
        locale: String,
        location: String,
        status: StatusCode,
        vary: Cow<'static, str>,
    },
}

impl RedirectDecision {
    /// Returns `true` when the decision is a redirect.
    #[must_use]
    pub fn is_redirect(&self) -> bool {
        matches!(self, Self::Redirect { .. })
    }

    /// Returns the target `Location` header value if redirecting.
    #[must_use]
    pub fn location(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Redirect { location, .. } => Some(location),
        }
    }

    /// Converts a redirect decision into a `302 Found` [`laravel::http::Response`] with
    /// `Location` and `Vary: Accept-Language, CF-IPCountry, Cookie`.
    #[must_use]
    pub fn into_response(self) -> Option<Response> {
        match self {
            Self::None => None,
            Self::Redirect {
                location,
                status,
                vary,
                ..
            } => Some(
                Response::new(())
                    .with_status(status)
                    .with_header("location", location)
                    .with_header("vary", vary.as_ref()),
            ),
        }
    }
}

/// SEO-safe locale negotiation, bot-aware redirect decision, `hreflang` head builder, and Inertia
/// locale props engine.
#[derive(Debug, Clone)]
pub struct LocaleNegotiator {
    redirect_enabled: bool,
    default_locale: String,
    supported_locales: Vec<String>,
    localizable_paths: Vec<String>,
    cookie_name: String,
    cookie_max_age_secs: i64,
    cookie_http_only: bool,
    cookie_secure: bool,
    country_header: String,
    country_map: BTreeMap<String, String>,
    language_aliases: BTreeMap<String, Vec<String>>,
    extra_bot_tokens: Vec<String>,
    custom_names: BTreeMap<String, String>,
}

impl LocaleNegotiator {
    /// Creates a negotiator with an explicit `default_locale` and `supported_locales` list,
    /// shipping the default country-to-locale map and macrolanguage/region aliases.
    pub fn new(
        default_locale: impl Into<String>,
        supported_locales: &[&str],
    ) -> Result<Self, I18nError> {
        let default_norm = normalize_locale_code(&default_locale.into());
        if default_norm.is_empty() {
            return Err(I18nError::InvalidConfig(
                "default_locale must not be empty".to_owned(),
            ));
        }

        let mut list = Vec::new();
        for raw in supported_locales {
            let norm = normalize_locale_code(raw);
            if !norm.is_empty()
                && !list
                    .iter()
                    .any(|existing: &String| existing.eq_ignore_ascii_case(&norm))
            {
                list.push(norm);
            }
        }
        if !list.iter().any(|l| l.eq_ignore_ascii_case(&default_norm)) {
            list.insert(0, default_norm.clone());
        }

        Ok(Self {
            redirect_enabled: true,
            default_locale: default_norm,
            supported_locales: list,
            localizable_paths: vec!["/".to_owned()],
            cookie_name: DEFAULT_COOKIE_NAME.to_owned(),
            cookie_max_age_secs: DEFAULT_COOKIE_MAX_AGE_SECS,
            cookie_http_only: false,
            cookie_secure: false,
            country_header: DEFAULT_COUNTRY_HEADER.to_owned(),
            country_map: default_country_locale_map(),
            language_aliases: default_language_aliases(),
            extra_bot_tokens: Vec::new(),
            custom_names: BTreeMap::new(),
        })
    }

    /// Creates a negotiator preloaded with the 40-locale `gifs` catalog and country map.
    #[must_use]
    pub fn gifs_default() -> Self {
        Self::new(DEFAULT_LOCALE, DEFAULT_GIFS_LOCALES).expect("default gifs locales are valid")
    }

    /// Builds a negotiator from an [`I18nConfig`] section.
    #[must_use]
    pub fn from_config(config: &I18nConfig) -> Self {
        let default_locale = config.normalized_default_locale();
        let supported = config.parsed_supported_locales();
        Self {
            redirect_enabled: config.redirect_enabled,
            default_locale,
            supported_locales: supported,
            localizable_paths: config.parsed_localizable_paths(),
            cookie_name: config.normalized_cookie_name().to_owned(),
            cookie_max_age_secs: config.clamped_max_age_secs(),
            cookie_http_only: config.cookie_http_only,
            cookie_secure: config.cookie_secure,
            country_header: config.normalized_country_header().to_owned(),
            country_map: default_country_locale_map(),
            language_aliases: default_language_aliases(),
            extra_bot_tokens: Vec::new(),
            custom_names: BTreeMap::new(),
        }
    }

    /// Enables or disables automatic redirect decisions.
    #[must_use]
    pub fn redirect_enabled(mut self, enabled: bool) -> Self {
        self.redirect_enabled = enabled;
        self
    }

    /// Configures which canonical unprefixed paths have localized equivalents.
    ///
    /// Supports exact paths (`"/"`, `"/tools"`) and trailing wildcard prefixes (`"/tools/*"`, `"/*"`).
    #[must_use]
    pub fn with_localizable_paths(mut self, paths: &[&str]) -> Self {
        self.localizable_paths = paths
            .iter()
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect();
        self
    }

    /// Overrides the locale cookie name, max-age, `HttpOnly`, and `Secure` attributes.
    #[must_use]
    pub fn with_cookie_options(
        mut self,
        name: impl Into<String>,
        max_age_secs: i64,
        http_only: bool,
        secure: bool,
    ) -> Self {
        let trimmed = name.into();
        if !trimmed.trim().is_empty() {
            self.cookie_name = trimmed.trim().to_owned();
        }
        self.cookie_max_age_secs = max_age_secs.clamp(60, 10 * 365 * 86_400);
        self.cookie_http_only = http_only;
        self.cookie_secure = secure;
        self
    }

    /// Overrides the header name used for geo-IP country lookup (default `"cf-ipcountry"`).
    #[must_use]
    pub fn with_country_header(mut self, header: impl Into<String>) -> Self {
        let h = header.into();
        if !h.trim().is_empty() {
            self.country_header = h.trim().to_owned();
        }
        self
    }

    /// Replaces the entire ISO-3166 alpha-2 country-to-locale fallback map.
    #[must_use]
    pub fn with_country_map(mut self, map: BTreeMap<String, String>) -> Self {
        self.country_map = map
            .into_iter()
            .map(|(k, v)| (k.trim().to_ascii_uppercase(), normalize_locale_code(&v)))
            .collect();
        self
    }

    /// Inserts or overrides a single country-to-locale fallback mapping (e.g. `("CH", "de")`).
    #[must_use]
    pub fn with_country_mapping(
        mut self,
        country_iso2: impl Into<String>,
        locale: impl Into<String>,
    ) -> Self {
        self.country_map.insert(
            country_iso2.into().trim().to_ascii_uppercase(),
            normalize_locale_code(&locale.into()),
        );
        self
    }

    /// Adds or overrides a language/region alias mapping (e.g. `"zh-tw"` → `&["zh-Hant", "zh"]`).
    #[must_use]
    pub fn with_language_alias(mut self, from_tag: impl Into<String>, targets: &[&str]) -> Self {
        let key = normalize_locale_code(&from_tag.into()).to_ascii_lowercase();
        let vals = targets.iter().map(|t| normalize_locale_code(t)).collect();
        self.language_aliases.insert(key, vals);
        self
    }

    /// Registers additional case-insensitive User-Agent tokens treated as crawlers/bots.
    #[must_use]
    pub fn with_extra_bot_tokens(mut self, tokens: &[&str]) -> Self {
        self.extra_bot_tokens = tokens.iter().map(|t| (*t).to_owned()).collect();
        self
    }

    /// Registers a custom native display name for a locale code.
    #[must_use]
    pub fn with_native_name(
        mut self,
        locale: impl Into<String>,
        native_name: impl Into<String>,
    ) -> Self {
        self.custom_names
            .insert(normalize_locale_code(&locale.into()), native_name.into());
        self
    }

    /// Returns the canonical default locale (e.g. `"en"`).
    #[must_use]
    pub fn default_locale(&self) -> &str {
        &self.default_locale
    }

    /// Returns all supported locale codes (including the default locale).
    #[must_use]
    pub fn supported_locales(&self) -> &[String] {
        &self.supported_locales
    }

    /// Returns non-default (prefixed) locale codes.
    #[must_use]
    pub fn localized_locales(&self) -> Vec<&str> {
        self.supported_locales
            .iter()
            .map(String::as_str)
            .filter(|loc| !loc.eq_ignore_ascii_case(&self.default_locale))
            .collect()
    }

    /// Returns the configured preference cookie name (default `"site_locale"`).
    #[must_use]
    pub fn cookie_name(&self) -> &str {
        &self.cookie_name
    }

    /// Returns the configured geo-IP country header name (default `"cf-ipcountry"`).
    #[must_use]
    pub fn country_header(&self) -> &str {
        &self.country_header
    }

    /// Returns `true` if `locale` matches any supported locale (case-insensitive BCP 47).
    #[must_use]
    pub fn is_supported(&self, locale: &str) -> bool {
        self.canonical_locale(locale).is_some()
    }

    /// Returns the canonical supported locale string matching `raw`, if supported.
    #[must_use]
    pub fn canonical_locale(&self, raw: &str) -> Option<&str> {
        let norm = normalize_locale_code(raw);
        if norm.is_empty() {
            return None;
        }
        self.supported_locales
            .iter()
            .find(|loc| loc.eq_ignore_ascii_case(&norm))
            .map(String::as_str)
    }

    /// Returns `true` if `raw` is a supported non-default locale.
    #[must_use]
    pub fn is_localized_locale(&self, raw: &str) -> bool {
        self.canonical_locale(raw)
            .is_some_and(|loc| !loc.eq_ignore_ascii_case(&self.default_locale))
    }

    /// Returns `true` when `user_agent` identifies a search-engine, social, AI, or CLI crawler.
    #[must_use]
    pub fn is_bot(&self, user_agent: Option<&str>) -> bool {
        is_bot_with_extra(user_agent, &self.extra_bot_tokens)
    }

    /// Returns `true` when `request`'s `User-Agent` header identifies a crawler/bot.
    #[must_use]
    pub fn is_bot_request(&self, request: &Request) -> bool {
        self.is_bot(request.header("user-agent"))
    }

    /// Matches the highest-weighted supported locale from an `Accept-Language` header, applying
    /// exact normalized matches, region/script & macrolanguage aliases (`no`/`nn`→`nb`, `fil`→`tl`,
    /// `zh-HK`/`zh-TW`→`zh-Hant`/`zh`, `pt-BR`/`pt-PT`→`pt`), and primary subtag fallbacks.
    #[must_use]
    pub fn match_accept_language(&self, header: Option<&str>) -> Option<&str> {
        let header = header?;
        let parsed = parse_accept_language_detailed(header);
        self.match_parsed_accept_language(&parsed)
    }

    fn match_parsed_accept_language(&self, parsed: &ParsedAcceptLanguage) -> Option<&str> {
        for entry in &parsed.accepted {
            if let Some(matched) = self.resolve_tag(&entry.tag)
                && !self.is_matched_locale_excluded(matched, &entry.tag, &parsed.excluded)
            {
                return Some(matched);
            }
        }
        None
    }

    fn resolve_tag(&self, normalized_tag: &str) -> Option<&str> {
        // Progressive RFC 4647-style prefix truncation from most-specific to primary subtag,
        // skipping dangling 1-character extension/private-use singletons (`-u`, `-t`, `-x`).
        let parts: Vec<&str> = normalized_tag.split('-').collect();
        for len in (1..=parts.len()).rev() {
            if len > 1 && parts[len - 1].len() == 1 {
                continue;
            }
            let candidate = parts[..len].join("-");
            if let Some(matched) = self.canonical_locale(&candidate) {
                return Some(matched);
            }
            let lower = candidate.to_ascii_lowercase();
            if let Some(targets) = self.language_aliases.get(&lower) {
                for target in targets {
                    if let Some(matched) = self.canonical_locale(target) {
                        return Some(matched);
                    }
                }
            }
        }
        None
    }

    /// Returns `true` when `candidate` is explicitly excluded by a `q=0` range in `excluded`
    /// (used for country fallback where no positive `Accept-Language` range matched).
    fn is_locale_excluded_for_fallback(&self, candidate: &str, excluded: &[String]) -> bool {
        excluded.iter().any(|ex| {
            if ex == "*" {
                return true;
            }
            self.exclusion_covers_locale(ex, candidate)
        })
    }

    /// Returns `true` when a positive `Accept-Language` match (`entry_tag` -> `matched`) is
    /// overridden by an equal-or-more-specific `q=0` exclusion.
    fn is_matched_locale_excluded(
        &self,
        matched: &str,
        entry_tag: &str,
        excluded: &[String],
    ) -> bool {
        let entry_specificity = entry_tag.split('-').count();
        let matched_specificity = matched.split('-').count();
        excluded.iter().any(|ex| {
            if ex == "*" {
                return false;
            }
            if !self.exclusion_covers_locale(ex, matched) {
                return false;
            }
            let ex_specificity = ex.split('-').count();
            // If the matched locale is strictly more specific than the exclusion AND the positive
            // tag was at least as specific as the matched locale (e.g. `de;q=0, de-AT;q=0.9` with
            // supported `de-AT`), the more specific positive preference wins.
            !(matched_specificity > ex_specificity && entry_specificity >= matched_specificity)
        })
    }

    fn exclusion_covers_locale(&self, exclusion: &str, locale: &str) -> bool {
        if locale.eq_ignore_ascii_case(exclusion) {
            return true;
        }
        if locale.len() > exclusion.len()
            && locale.as_bytes().get(exclusion.len()) == Some(&b'-')
            && locale[..exclusion.len()].eq_ignore_ascii_case(exclusion)
        {
            return true;
        }
        if let Some(targets) = self.language_aliases.get(&exclusion.to_ascii_lowercase())
            && targets.iter().any(|target| {
                locale.eq_ignore_ascii_case(target)
                    || (locale.len() > target.len()
                        && locale.as_bytes().get(target.len()) == Some(&b'-')
                        && locale[..target.len()].eq_ignore_ascii_case(target))
            })
        {
            return true;
        }
        false
    }

    /// Maps an ISO 3166-1 alpha-2 country code (e.g. from `CF-IPCountry`) to a supported locale,
    /// ignoring unknown/Tor sentinel codes (`XX`, `T1`).
    #[must_use]
    pub fn match_country(&self, country: Option<&str>) -> Option<&str> {
        let code = country?.trim().to_ascii_uppercase();
        if code.len() != 2
            || !code.bytes().all(|b| b.is_ascii_alphabetic())
            || matches!(code.as_str(), "XX" | "T1")
        {
            return None;
        }
        let target = self.country_map.get(&code)?;
        self.canonical_locale(target)
    }

    /// Detects the best supported locale from request headers (`Accept-Language` wins; an explicit
    /// default-locale match stays on default instead of falling back to `CF-IPCountry`; languages
    /// explicitly rejected via `q=0` are not selected by country fallback).
    #[must_use]
    pub fn detect_locale_from_headers(
        &self,
        accept_language: Option<&str>,
        country: Option<&str>,
    ) -> Option<&str> {
        let parsed = accept_language.map(parse_accept_language_detailed);
        if let Some(ref parsed) = parsed
            && let Some(matched) = self.match_parsed_accept_language(parsed)
        {
            return Some(matched);
        }
        let candidate = self.match_country(country)?;
        if let Some(ref parsed) = parsed
            && self.is_locale_excluded_for_fallback(candidate, &parsed.excluded)
        {
            return None;
        }
        Some(candidate)
    }

    /// Detects the best supported locale from an incoming [`Request`]'s `Accept-Language` and
    /// configured country header (`CF-IPCountry`).
    #[must_use]
    pub fn detect_locale(&self, request: &Request) -> Option<&str> {
        self.detect_locale_from_headers(
            request.header("accept-language"),
            request.header(&self.country_header),
        )
    }

    /// Reads and validates the visitor's explicit locale override from the `site_locale` cookie.
    ///
    /// Checks `request.cookie(...)` first (supporting decrypted server-set cookies and non-`web`
    /// routes), and falls back to the raw cookie captured before `EncryptCookies` on `web` routes
    /// so client-side JS switchers (`document.cookie = "site_locale=de"`) work out of the box.
    #[must_use]
    pub fn cookie_locale(&self, request: &Request) -> Option<&str> {
        if let Some(raw) = request.cookie(&self.cookie_name)
            && let Some(canonical) = self.canonical_locale(&raw)
        {
            return Some(canonical);
        }
        request
            .extension::<CapturedLocaleCookie>()
            .and_then(|captured| self.canonical_locale(&captured.0))
    }

    /// Resolves the effective active locale for `request`:
    /// 1. Explicit non-default locale prefix in the URL path (`/de/tools` → `"de"`).
    /// 2. Explicit `site_locale` cookie override.
    /// 3. Crawlers/bots stay on `default_locale`.
    /// 4. Header negotiation (`Accept-Language` → `CF-IPCountry`).
    /// 5. Fallback to `default_locale`.
    #[must_use]
    pub fn resolve_request_locale(&self, request: &Request) -> &str {
        let split = self.split_locale_path(request.path());
        if !split.locale.eq_ignore_ascii_case(&self.default_locale)
            && let Some(canonical) = self.canonical_locale(&split.locale)
        {
            return canonical;
        }
        if let Some(chosen) = self.cookie_locale(request) {
            return chosen;
        }
        if self.is_bot_request(request) {
            return &self.default_locale;
        }
        self.detect_locale(request).unwrap_or(&self.default_locale)
    }

    /// Returns `true` if `pathname` is a canonical unprefixed path with a localized twin.
    #[must_use]
    pub fn has_localized_equivalent(&self, pathname: &str) -> bool {
        let normalized = normalize_pathname(pathname);
        self.localizable_paths.iter().any(|pattern| {
            let pat = pattern.trim();
            if pat == "*" || pat == "/*" {
                return true;
            }
            if let Some(prefix) = pat.strip_suffix("/*") {
                let norm_prefix = normalize_pathname(prefix);
                normalized == norm_prefix || normalized.starts_with(&format!("{norm_prefix}/"))
            } else if let Some(prefix) = pat.strip_suffix('*') {
                let norm_prefix = if prefix.starts_with('/') {
                    prefix.to_owned()
                } else {
                    format!("/{prefix}")
                };
                normalized.starts_with(&norm_prefix)
            } else {
                normalized == normalize_pathname(pat)
            }
        })
    }

    /// Formats the canonical URL path for `locale` and unprefixed `path`.
    ///
    /// Default locale stays unprefixed (`"/"`, `"/tools/compress"`). Non-default locales prefix
    /// cleanly without trailing slashes (`"/de"`, `"/de/tools/compress"`).
    #[must_use]
    pub fn localized_path(&self, locale: &str, path: &str) -> String {
        let canonical = self
            .canonical_locale(locale)
            .unwrap_or(&self.default_locale);
        let norm_path = normalize_pathname(path);
        if canonical.eq_ignore_ascii_case(&self.default_locale) {
            norm_path
        } else if norm_path == "/" {
            format!("/{canonical}")
        } else {
            format!("/{canonical}{norm_path}")
        }
    }

    /// Splits a pathname such as `"/de/tools"` into `{ locale: "de", path: "/tools" }`, or
    /// `"/ja"` into `{ locale: "ja", path: "/" }`, or `"/app"` into `{ locale: "en", path: "/app" }`.
    #[must_use]
    pub fn split_locale_path(&self, pathname: &str) -> LocalePath {
        let norm = normalize_pathname(pathname);
        let trimmed = norm.trim_start_matches('/');
        if trimmed.is_empty() {
            return LocalePath {
                locale: self.default_locale.clone(),
                path: "/".to_owned(),
            };
        }
        let mut segments = trimmed.splitn(2, '/');
        let first = segments.next().unwrap_or("");
        let rest = segments.next().unwrap_or("");

        if is_valid_locale_segment(first)
            && let Some(canonical) = self.canonical_locale(first)
            && !canonical.eq_ignore_ascii_case(&self.default_locale)
        {
            let rest_clean = rest.trim_start_matches('/');
            let inner = if rest_clean.is_empty() {
                "/".to_owned()
            } else {
                format!("/{rest_clean}")
            };
            return LocalePath {
                locale: canonical.to_owned(),
                path: inner,
            };
        }

        LocalePath {
            locale: self.default_locale.clone(),
            path: norm,
        }
    }

    /// Computes where a language switcher navigating to `target_locale` should land, preserving
    /// any query string and staying on the same path if the route has no localized twin.
    ///
    /// Rejects protocol-relative paths (`//...`), backslashes, and control characters to prevent
    /// open redirects and header injection.
    pub fn switch_target(
        &self,
        pathname: &str,
        query: Option<&str>,
        target_locale: &str,
    ) -> Result<String, I18nError> {
        let canonical = self
            .canonical_locale(target_locale)
            .ok_or_else(|| I18nError::UnsupportedLocale(target_locale.to_owned()))?;
        let trimmed_path = pathname.trim();
        if trimmed_path.starts_with("//")
            || trimmed_path.contains('\\')
            || trimmed_path.chars().any(char::is_control)
        {
            return Err(I18nError::InvalidConfig(
                "switch_target pathname must be a safe same-origin path".to_owned(),
            ));
        }
        if let Some(q) = query
            && (q.chars().any(char::is_control) || q.contains('#'))
        {
            return Err(I18nError::InvalidConfig(
                "switch_target query must not contain control characters or fragments".to_owned(),
            ));
        }
        let split = self.split_locale_path(trimmed_path);
        let destination = if self.has_localized_equivalent(&split.path) {
            self.localized_path(canonical, &split.path)
        } else if trimmed_path.is_empty() {
            "/".to_owned()
        } else if trimmed_path.starts_with('/') {
            trimmed_path.to_owned()
        } else {
            format!("/{trimmed_path}")
        };
        Ok(append_query(destination, query))
    }

    /// Returns whether a pass-through response for `request` depended on locale negotiation
    /// headers/cookies and should carry a `Vary` header for shared caches.
    pub(crate) fn should_vary_response(&self, request: &Request) -> bool {
        if !self.redirect_enabled || !matches!(*request.method(), Method::GET | Method::HEAD) {
            return false;
        }
        let pathname = request.path();
        let split = self.split_locale_path(pathname);
        split.locale.eq_ignore_ascii_case(&self.default_locale)
            && self.has_localized_equivalent(&split.path)
    }

    /// Evaluates whether an incoming request should receive an SEO-safe `302` locale redirect.
    ///
    /// Rules (mirroring `gifs` production `locale-redirect.ts`):
    /// - Only `GET` and `HEAD` requests.
    /// - Only unprefixed paths matching `localizable_paths` (already-localized paths like `/de`
    ///   never redirect, even under a `/*` wildcard).
    /// - Never search-engine, social, AI, or CLI crawlers (`is_bot`).
    /// - Never visitors with a valid `site_locale` cookie.
    /// - Never when detected locale is absent or equals `default_locale`.
    /// - Always attaches `Vary: Accept-Language, CF-IPCountry, Cookie`.
    #[must_use]
    pub fn redirect_decision(&self, request: &Request) -> RedirectDecision {
        if !self.redirect_enabled {
            return RedirectDecision::None;
        }
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return RedirectDecision::None;
        }
        let pathname = request.path();
        if pathname.contains('\\') || pathname.chars().any(char::is_control) {
            return RedirectDecision::None;
        }
        let split = self.split_locale_path(pathname);
        if !split.locale.eq_ignore_ascii_case(&self.default_locale) {
            return RedirectDecision::None;
        }
        if !self.has_localized_equivalent(&split.path) {
            return RedirectDecision::None;
        }
        if self.is_bot_request(request) {
            return RedirectDecision::None;
        }
        if self.cookie_locale(request).is_some() {
            return RedirectDecision::None;
        }
        let Some(detected) = self.detect_locale(request) else {
            return RedirectDecision::None;
        };
        if detected.eq_ignore_ascii_case(&self.default_locale) {
            return RedirectDecision::None;
        }

        let target_path = self.localized_path(detected, &split.path);
        let location = append_raw_uri_query(target_path, request.uri().query());
        let vary = if self
            .country_header
            .eq_ignore_ascii_case(DEFAULT_COUNTRY_HEADER)
        {
            Cow::Borrowed(LOCALE_VARY_HEADER)
        } else {
            Cow::Owned(format!("Accept-Language, {}, Cookie", self.country_header))
        };
        RedirectDecision::Redirect {
            locale: detected.to_owned(),
            location,
            status: StatusCode::FOUND,
            vary,
        }
    }

    /// Builds the client-readable `site_locale` preference cookie (`HttpOnly=false` by default,
    /// `SameSite=Lax`, configurable max-age).
    ///
    /// Note: When serving this cookie from routes in the `web` middleware group and you also want
    /// browser JavaScript to read the server-set value in plaintext, include the cookie name in
    /// `EncryptCookies::except([negotiator.cookie_name()])`. Incoming plaintext cookies written by
    /// client JavaScript are already preserved automatically by [`crate::I18nServiceProvider`].
    pub fn build_locale_cookie(&self, locale: &str) -> Result<Cookie, I18nError> {
        let canonical = self
            .canonical_locale(locale)
            .ok_or_else(|| I18nError::UnsupportedLocale(locale.to_owned()))?;

        let mut cookie = Cookie::new(self.cookie_name.clone(), canonical.to_owned())
            .path("/")
            .max_age(self.cookie_max_age_secs.seconds())
            .same_site(SameSite::Lax)
            .http_only(self.cookie_http_only);
        if self.cookie_secure {
            cookie = cookie.secure(true);
        }
        Ok(cookie)
    }

    /// Builds an expired removal cookie (`Max-Age=0`, epoch `Expires`) to clear the visitor's
    /// explicit `site_locale` choice whether passed to `with_cookie` or `without_cookie`.
    pub fn removal_cookie(&self) -> Cookie {
        let mut cookie = Cookie::from(Removal::from(
            Cookie::new(self.cookie_name.clone(), "").path("/"),
        ))
        .same_site(SameSite::Lax)
        .http_only(self.cookie_http_only);
        if self.cookie_secure {
            cookie = cookie.secure(true);
        }
        cookie
    }

    /// Builds `hreflang` alternate links (`x-default` + every supported locale) for `canonical_path`.
    ///
    /// Pass `base_url = Some("https://example.com")` to emit absolute URLs (recommended for SEO
    /// `<link rel="alternate" hreflang="...">`), or `None` for root-relative paths.
    #[must_use]
    pub fn hreflang_links(
        &self,
        canonical_path: &str,
        base_url: Option<&str>,
    ) -> Vec<HreflangLink> {
        let origin = base_url.map(|u| u.trim().trim_end_matches('/'));
        let default_path = self.localized_path(&self.default_locale, canonical_path);
        let mut links = Vec::with_capacity(self.supported_locales.len() + 1);

        for locale in &self.supported_locales {
            let loc_path = self.localized_path(locale, canonical_path);
            let href = match origin {
                Some(base) if !base.is_empty() => format!("{base}{loc_path}"),
                _ => loc_path,
            };
            links.push(HreflangLink {
                hreflang: locale.clone(),
                href,
            });
        }

        let x_default_href = match origin {
            Some(base) if !base.is_empty() => format!("{base}{default_path}"),
            _ => default_path,
        };
        links.push(HreflangLink {
            hreflang: "x-default".to_owned(),
            href: x_default_href,
        });
        links
    }

    /// Attaches all `hreflang` alternate links (plus `x-default`) onto a [`laravel::head::Head`].
    pub fn apply_hreflang_head(
        &self,
        mut head: Head,
        canonical_path: &str,
        base_url: Option<&str>,
    ) -> Head {
        for link in self.hreflang_links(canonical_path, base_url) {
            head = head.alternate(link.hreflang, link.href);
        }
        head
    }

    /// Builds a [`LocaleProps`] payload ready to share through `HandleInertiaRequests`.
    #[must_use]
    pub fn inertia_props(&self, active_locale: &str, messages: Option<Value>) -> LocaleProps {
        let resolved = self
            .canonical_locale(active_locale)
            .unwrap_or(&self.default_locale)
            .to_owned();
        let supported_locales = self
            .supported_locales
            .iter()
            .map(|code| {
                let native = self
                    .custom_names
                    .get(code)
                    .cloned()
                    .or_else(|| native_locale_name(code).map(ToOwned::to_owned))
                    .unwrap_or_else(|| code.clone());
                LocaleInfo {
                    code: code.clone(),
                    native_name: native,
                    is_default: code.eq_ignore_ascii_case(&self.default_locale),
                    rtl: is_rtl_locale(code),
                }
            })
            .collect();

        LocaleProps {
            dir: if is_rtl_locale(&resolved) {
                "rtl".to_owned()
            } else {
                "ltr".to_owned()
            },
            locale: resolved,
            default_locale: self.default_locale.clone(),
            cookie_name: self.cookie_name.clone(),
            cookie_max_age_secs: self.cookie_max_age_secs,
            supported_locales,
            messages,
        }
    }

    /// Expands `canonical_paths` across every non-default locale (useful for sitemap generation).
    #[must_use]
    pub fn all_localized_paths(&self, canonical_paths: &[&str]) -> Vec<String> {
        let localized = self.localized_locales();
        let mut out = Vec::with_capacity(localized.len() * canonical_paths.len());
        for locale in localized {
            for path in canonical_paths {
                out.push(self.localized_path(locale, path));
            }
        }
        out
    }
}

fn normalize_pathname(raw: &str) -> String {
    let stripped = raw.trim().trim_start_matches('/').trim_end_matches('/');
    if stripped.is_empty() {
        "/".to_owned()
    } else {
        format!("/{stripped}")
    }
}

fn append_raw_uri_query(path: String, query: Option<&str>) -> String {
    match query {
        Some(q) => format!("{path}?{q}"),
        None => path,
    }
}

fn append_query(path: String, query: Option<&str>) -> String {
    match query.map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => {
            let clean = q.strip_prefix('?').unwrap_or(q);
            if clean.is_empty() {
                path
            } else {
                format!("{path}?{clean}")
            }
        }
        None => path,
    }
}
