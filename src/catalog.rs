use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use crate::defaults::normalize_locale_code;
use crate::error::I18nError;

/// JSON translation catalog with dot-notation nested key lookup, primary-subtag & default-locale
/// fallback, and `{param}` / `:param` placeholder interpolation.
#[derive(Debug, Clone)]
pub struct MessageCatalog {
    default_locale: String,
    /// Map from lowercase normalized locale key → JSON object tree.
    locales: BTreeMap<String, Map<String, Value>>,
}

impl Default for MessageCatalog {
    fn default() -> Self {
        Self::new("en")
    }
}

impl MessageCatalog {
    /// Creates an empty catalog with the given fallback `default_locale`.
    #[must_use]
    pub fn new(default_locale: impl Into<String>) -> Self {
        let norm = normalize_locale_code(&default_locale.into());
        Self {
            default_locale: if norm.is_empty() {
                "en".to_owned()
            } else {
                norm
            },
            locales: BTreeMap::new(),
        }
    }

    /// Loads a catalog from compile-time embedded `(locale, json_str)` pairs (e.g. `include_str!`).
    pub fn from_embedded(
        default_locale: impl Into<String>,
        entries: &[(&str, &str)],
    ) -> Result<Self, I18nError> {
        let mut catalog = Self::new(default_locale);
        for (locale, raw_json) in entries {
            catalog.insert_json_str(locale, raw_json)?;
        }
        Ok(catalog)
    }

    /// Loads `<locale>.json` files from `dir` (non-recursive, skipping dotfiles and escaping symlinks).
    pub fn from_dir(
        dir: impl AsRef<Path>,
        default_locale: impl Into<String>,
    ) -> Result<Self, I18nError> {
        let root = dir.as_ref();
        let canonical_root = fs::canonicalize(root).map_err(|source| I18nError::Io {
            path: root.to_path_buf(),
            source,
        })?;

        let mut catalog = Self::new(default_locale);
        let entries = fs::read_dir(&canonical_root).map_err(|source| I18nError::Io {
            path: canonical_root.clone(),
            source,
        })?;

        for entry_res in entries {
            let entry = entry_res.map_err(|source| I18nError::Io {
                path: canonical_root.clone(),
                source,
            })?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let canonical = fs::canonicalize(&path).map_err(|source| I18nError::Io {
                path: path.clone(),
                source,
            })?;
            if !canonical.starts_with(&canonical_root) {
                return Err(I18nError::PathEscape { path });
            }
            if canonical.is_file()
                && canonical
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                && let Some(stem) = canonical.file_stem().and_then(|s| s.to_str())
            {
                let raw = fs::read_to_string(&canonical).map_err(|source| I18nError::Io {
                    path: canonical.clone(),
                    source,
                })?;
                catalog.insert_json_str(stem, &raw)?;
            }
        }

        Ok(catalog)
    }

    /// Parses and inserts a JSON object string for `locale`.
    pub fn insert_json_str(
        &mut self,
        locale: &str,
        raw_json: &str,
    ) -> Result<&mut Self, I18nError> {
        let value: Value =
            serde_json::from_str(raw_json).map_err(|err| I18nError::InvalidCatalog {
                locale: locale.to_owned(),
                message: err.to_string(),
            })?;
        self.insert_value(locale, value)
    }

    /// Inserts a pre-parsed `serde_json::Value::Object` for `locale`.
    pub fn insert_value(&mut self, locale: &str, value: Value) -> Result<&mut Self, I18nError> {
        let norm = normalize_locale_code(locale);
        if norm.is_empty() {
            return Err(I18nError::InvalidCatalog {
                locale: locale.to_owned(),
                message: "locale code must not be empty".to_owned(),
            });
        }
        let Value::Object(map) = value else {
            return Err(I18nError::InvalidCatalog {
                locale: norm,
                message: "message catalog root must be a JSON object".to_owned(),
            });
        };
        self.locales.insert(norm.to_ascii_lowercase(), map);
        Ok(self)
    }

    /// Returns the fallback default locale configured on this catalog.
    #[must_use]
    pub fn default_locale(&self) -> &str {
        &self.default_locale
    }

    /// Returns `true` if `locale` has loaded messages.
    #[must_use]
    pub fn has_locale(&self, locale: &str) -> bool {
        let key = normalize_locale_code(locale).to_ascii_lowercase();
        self.locales.contains_key(&key)
    }

    /// Looks up `key` for `locale` with fallback to primary subtag and `default_locale`,
    /// interpolating `params` (supporting both `{name}` and `:name` placeholders).
    ///
    /// Returns the `key` itself if no translation exists in any fallback locale.
    #[must_use]
    pub fn t(&self, locale: &str, key: &str, params: &[(&str, &str)]) -> String {
        self.try_t(locale, key, params)
            .unwrap_or_else(|| key.to_owned())
    }

    /// Same as [`Self::t`], returning `None` if the key is missing across all fallback locales.
    #[must_use]
    pub fn try_t(&self, locale: &str, key: &str, params: &[(&str, &str)]) -> Option<String> {
        let raw = self.lookup_raw(locale, key)?;
        Some(interpolate(raw, params))
    }

    /// Looks up `key` using a map of named parameters (`BTreeMap<String, String>`).
    #[must_use]
    pub fn t_map(&self, locale: &str, key: &str, params: &BTreeMap<String, String>) -> String {
        let pairs: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        self.t(locale, key, &pairs)
    }

    /// Returns the full merged message object for `locale` overlaid on top of `default_locale`,
    /// ready to serialize as Inertia props so missing keys gracefully fall back to default copy.
    #[must_use]
    pub fn merged_messages(&self, locale: &str) -> Value {
        let mut base = self
            .locales
            .get(&self.default_locale.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default();

        let norm = normalize_locale_code(locale).to_ascii_lowercase();
        if let Some((primary, _)) = norm.split_once('-')
            && primary != self.default_locale.to_ascii_lowercase()
            && let Some(primary_map) = self.locales.get(primary)
        {
            deep_merge(&mut base, primary_map);
        }
        if norm != self.default_locale.to_ascii_lowercase()
            && let Some(locale_map) = self.locales.get(&norm)
        {
            deep_merge(&mut base, locale_map);
        }

        Value::Object(base)
    }

    /// Returns a single dot-separated namespace (e.g. `"Home"` or `"GifCompressor"`) merged with
    /// the default locale fallback.
    #[must_use]
    pub fn namespace(&self, locale: &str, namespace: &str) -> Option<Value> {
        let merged = self.merged_messages(locale);
        let Value::Object(map) = merged else {
            return None;
        };
        lookup_value_in_map(&map, namespace).cloned()
    }

    fn lookup_raw(&self, locale: &str, key: &str) -> Option<&str> {
        let norm = normalize_locale_code(locale).to_ascii_lowercase();
        if let Some(map) = self.locales.get(&norm)
            && let Some(found) = lookup_string_in_map(map, key)
        {
            return Some(found);
        }

        if let Some((primary, _)) = norm.split_once('-')
            && let Some(map) = self.locales.get(primary)
            && let Some(found) = lookup_string_in_map(map, key)
        {
            return Some(found);
        }

        let default_key = self.default_locale.to_ascii_lowercase();
        if norm != default_key
            && let Some(map) = self.locales.get(&default_key)
            && let Some(found) = lookup_string_in_map(map, key)
        {
            return Some(found);
        }

        None
    }
}

fn lookup_string_in_map<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    lookup_value_in_map(map, key).and_then(Value::as_str)
}

fn lookup_value_in_map<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    // Support exact flat keys containing dots first, then traverse nested objects.
    if let Some(exact) = map.get(key) {
        return Some(exact);
    }
    let mut segments = key.split('.');
    let first = segments.next()?;
    let mut current = map.get(first)?;
    for seg in segments {
        current = current.as_object()?.get(seg)?;
    }
    Some(current)
}

fn deep_merge(base: &mut Map<String, Value>, overlay: &Map<String, Value>) {
    for (k, v) in overlay {
        match (base.get_mut(k), v) {
            (Some(Value::Object(base_obj)), Value::Object(overlay_obj)) => {
                deep_merge(base_obj, overlay_obj);
            }
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    if params.is_empty() {
        return template.to_owned();
    }
    let mut out = template.to_owned();
    for (name, value) in params {
        let brace_token = format!("{{{name}}}");
        if out.contains(&brace_token) {
            out = out.replace(&brace_token, value);
        }
        let colon_token = format!(":{name}");
        if out.contains(&colon_token) {
            out = replace_colon_placeholder(&out, &colon_token, value);
        }
    }
    out
}

fn replace_colon_placeholder(input: &str, token: &str, value: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(token) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + token.len()..];
        let boundary_ok = after
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if boundary_ok {
            out.push_str(value);
        } else {
            out.push_str(token);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_nested_keys_with_fallback_and_interpolation() {
        let catalog = MessageCatalog::from_embedded(
            "en",
            &[
                (
                    "en",
                    r#"{"Home":{"greeting":"Hello, {name}!","items":"You have :count items."},"FallbackOnly":"Default copy"}"#,
                ),
                ("de", r#"{"Home":{"greeting":"Hallo, {name}!"}}"#),
            ],
        )
        .unwrap();

        assert_eq!(
            catalog.t("de", "Home.greeting", &[("name", "Kitze")]),
            "Hallo, Kitze!"
        );
        // Falls back to default locale for missing key in `de`
        assert_eq!(
            catalog.t("de", "Home.items", &[("count", "4")]),
            "You have 4 items."
        );
        assert_eq!(
            catalog.t("de-AT", "Home.greeting", &[("name", "Ada")]),
            "Hallo, Ada!"
        );
        assert_eq!(catalog.t("fr", "FallbackOnly", &[]), "Default copy");
        assert_eq!(catalog.t("fr", "Missing.key", &[]), "Missing.key");
        assert_eq!(catalog.try_t("fr", "Missing.key", &[]), None);
    }
}
