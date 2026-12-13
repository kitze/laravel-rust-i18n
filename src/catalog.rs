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

    /// Loads `<locale>.json` files from `dir` (non-recursive, skipping dotfiles and rejecting
    /// symlinks that escape `dir`).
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

        let mut candidates = Vec::new();
        for entry_res in entries {
            let entry = entry_res.map_err(|source| I18nError::Io {
                path: canonical_root.clone(),
                source,
            })?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy().into_owned();
            if name_str.starts_with('.') {
                continue;
            }
            let path = entry.path();
            // Filter by the directory entry's own `.json` extension before canonicalizing so
            // unrelated broken non-JSON entries (e.g. a dangling README.txt symlink) do not abort
            // catalog loading.
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            candidates.push((name_str, path));
        }

        candidates.sort_by(|a, b| a.0.cmp(&b.0));

        let mut seen_locales: BTreeMap<String, String> = BTreeMap::new();
        for (name_str, path) in candidates {
            let canonical = fs::canonicalize(&path).map_err(|source| I18nError::Io {
                path: path.clone(),
                source,
            })?;
            if !canonical.starts_with(&canonical_root) {
                return Err(I18nError::PathEscape { path });
            }
            // Derive locale stem from the directory entry's own filename so
            // in-root symlinks like `de.json -> en.json` register under `de`, not `en`.
            if canonical.is_file()
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                let norm = normalize_locale_code(stem);
                if norm.is_empty() {
                    return Err(I18nError::InvalidCatalog {
                        locale: stem.to_owned(),
                        message: format!("catalog filename '{name_str}' has an empty locale code"),
                    });
                }
                let locale_key = norm.to_ascii_lowercase();
                if let Some(prev_file) = seen_locales.insert(locale_key, name_str.clone()) {
                    return Err(I18nError::InvalidCatalog {
                        locale: norm,
                        message: format!(
                            "duplicate catalog files '{prev_file}' and '{name_str}' normalize to the same locale"
                        ),
                    });
                }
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
        let canonical = canonicalize_object(&norm, map)?;
        let locale_key = norm.to_ascii_lowercase();
        for (existing_locale, existing_map) in &self.locales {
            if existing_locale != &locale_key {
                check_schema_compatible(&norm, &canonical, existing_locale, existing_map, "")?;
            }
        }
        self.locales.insert(locale_key, canonical);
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
        let default_key = self.default_locale.to_ascii_lowercase();
        let norm = normalize_locale_code(locale).to_ascii_lowercase();
        let primary = norm.split_once('-').map(|(p, _)| p);

        // Merge strictly from lowest precedence to highest precedence, matching `lookup_raw`:
        // 1. default locale (if distinct from both primary and exact requested locale)
        // 2. primary subtag of requested locale (if present and distinct from exact locale)
        // 3. exact requested locale (always last so regional defaults are never overwritten)
        let mut base = Map::new();
        if default_key != norm
            && primary != Some(default_key.as_str())
            && let Some(default_map) = self.locales.get(&default_key)
        {
            deep_merge(&mut base, default_map);
        }
        if let Some(p) = primary
            && p != norm
            && let Some(primary_map) = self.locales.get(p)
        {
            deep_merge(&mut base, primary_map);
        }
        if let Some(locale_map) = self.locales.get(&norm) {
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

fn canonicalize_object(
    locale: &str,
    map: Map<String, Value>,
) -> Result<Map<String, Value>, I18nError> {
    let mut out = Map::new();
    for (k, v) in map {
        let segments: Vec<&str> = if k.contains('.') && k.split('.').all(|seg| !seg.is_empty()) {
            k.split('.').collect()
        } else {
            vec![k.as_str()]
        };
        match v {
            Value::Null => {
                // Treat null as an absent translation so default-locale fallback applies
                // consistently in both `t()` and `merged_messages()`.
            }
            Value::String(s) => {
                insert_canonical_value(locale, &mut out, &segments, Value::String(s), &k)?;
            }
            Value::Object(child) => {
                let canonical_child = canonicalize_object(locale, child)?;
                insert_canonical_value(
                    locale,
                    &mut out,
                    &segments,
                    Value::Object(canonical_child),
                    &k,
                )?;
            }
            _ => {
                return Err(I18nError::InvalidCatalog {
                    locale: locale.to_owned(),
                    message: format!(
                        "translation value for '{k}' must be a string, object, or null"
                    ),
                });
            }
        }
    }
    Ok(out)
}

fn insert_canonical_value(
    locale: &str,
    target: &mut Map<String, Value>,
    segments: &[&str],
    value: Value,
    full_key: &str,
) -> Result<(), I18nError> {
    let Some((&first, rest)) = segments.split_first() else {
        return Ok(());
    };

    if rest.is_empty() {
        match (target.get_mut(first), value) {
            (None, val) => {
                target.insert(first.to_owned(), val);
                Ok(())
            }
            (Some(Value::Object(existing_obj)), Value::Object(new_obj)) => {
                for (child_k, child_v) in new_obj {
                    let child_path = format!("{full_key}.{child_k}");
                    insert_canonical_value(
                        locale,
                        existing_obj,
                        &[child_k.as_str()],
                        child_v,
                        &child_path,
                    )?;
                }
                Ok(())
            }
            (Some(_), _) => Err(I18nError::InvalidCatalog {
                locale: locale.to_owned(),
                message: format!("conflicting or duplicate translation key '{full_key}'"),
            }),
        }
    } else {
        match target.get_mut(first) {
            Some(Value::Object(child)) => {
                insert_canonical_value(locale, child, rest, value, full_key)
            }
            Some(_) => Err(I18nError::InvalidCatalog {
                locale: locale.to_owned(),
                message: format!(
                    "conflicting key '{full_key}': '{first}' is already a string leaf"
                ),
            }),
            None => {
                let mut child = Map::new();
                insert_canonical_value(locale, &mut child, rest, value, full_key)?;
                target.insert(first.to_owned(), Value::Object(child));
                Ok(())
            }
        }
    }
}

fn check_schema_compatible(
    locale: &str,
    incoming: &Map<String, Value>,
    other_locale: &str,
    existing: &Map<String, Value>,
    prefix: &str,
) -> Result<(), I18nError> {
    for (k, v) in incoming {
        let Some(other_v) = existing.get(k) else {
            continue;
        };
        let path = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match (v, other_v) {
            (Value::Object(in_obj), Value::Object(ex_obj)) => {
                check_schema_compatible(locale, in_obj, other_locale, ex_obj, &path)?;
            }
            (Value::String(_), Value::String(_)) => {}
            _ => {
                return Err(I18nError::InvalidCatalog {
                    locale: locale.to_owned(),
                    message: format!(
                        "key '{path}' conflicts between namespace object and string leaf across locales '{other_locale}' and '{locale}'"
                    ),
                });
            }
        }
    }
    Ok(())
}

fn deep_merge(base: &mut Map<String, Value>, overlay: &Map<String, Value>) {
    for (k, v) in overlay {
        match (base.get_mut(k), v) {
            (Some(Value::Object(base_obj)), Value::Object(overlay_obj)) => {
                deep_merge(base_obj, overlay_obj);
            }
            (_, Value::Null) => {}
            (Some(Value::Object(_)), Value::String(_))
            | (Some(Value::String(_)), Value::Object(_)) => {}
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Single-pass placeholder substitution for `{name}` and `:name` tokens.
///
/// Replacement values are written verbatim and never re-scanned, preventing placeholder
/// injection and exponential expansion bombs.
fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    if params.is_empty() || template.is_empty() {
        return template.to_owned();
    }

    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            let rest = &template[i + 1..];
            if let Some(close_rel) = rest.find('}') {
                let candidate = &rest[..close_rel];
                if !candidate.is_empty()
                    && !candidate.contains('{')
                    && let Some((_, val)) = params.iter().find(|(k, _)| *k == candidate)
                {
                    out.push_str(val);
                    i += 1 + close_rel + 1;
                    continue;
                }
            }
            out.push('{');
            i += 1;
        } else if bytes[i] == b':' {
            let after_colon = &template[i + 1..];
            // Pick the longest matching parameter name whose following character is a valid boundary.
            let mut best: Option<(&str, &str)> = None;
            for &(name, val) in params {
                if name.is_empty() || !after_colon.starts_with(name) {
                    continue;
                }
                let after_name = &after_colon[name.len()..];
                let boundary_ok = after_name
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_');
                if boundary_ok && best.is_none_or(|(prev, _)| name.len() > prev.len()) {
                    best = Some((name, val));
                }
            }
            if let Some((name, val)) = best {
                out.push_str(val);
                i += 1 + name.len();
            } else {
                out.push(':');
                i += 1;
            }
        } else {
            let next_special = template[i..]
                .find(['{', ':'])
                .map_or(bytes.len(), |rel| i + rel);
            out.push_str(&template[i..next_special]);
            i = next_special;
        }
    }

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
