use std::path::PathBuf;

use thiserror::Error;

/// Errors returned by `laravel-rust-i18n` configuration, negotiation, or catalog loaders.
#[derive(Debug, Error)]
pub enum I18nError {
    /// Invalid locale configuration or unsupported locale code.
    #[error("invalid i18n configuration: {0}")]
    InvalidConfig(String),

    /// Attempted to set or use a locale not present in the supported list.
    #[error("unsupported locale '{0}'")]
    UnsupportedLocale(String),

    /// Invalid JSON message catalog payload.
    #[error("invalid JSON message catalog for locale '{locale}': {message}")]
    InvalidCatalog { locale: String, message: String },

    /// Filesystem I/O error while reading locale catalog files.
    #[error("failed to read i18n path '{}': {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// Symlink or file path escaped the configured message catalog directory.
    #[error("refused to load path escaping catalog root: '{}'", path.display())]
    PathEscape { path: PathBuf },
}
