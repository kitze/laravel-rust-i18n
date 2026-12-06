#![forbid(unsafe_code)]
//! SEO-safe locale negotiation, bot-aware `302` redirects, `hreflang` head helpers, Inertia
//! shared locale props, and JSON message catalogs for Laravel for Rust.
//!
//! Register [`I18nServiceProvider`] in `src/app.rs` to inject [`LocaleNegotiator`] and
//! [`MessageCatalog`] anywhere, and attach [`middleware::locale_redirect`] to routes that should
//! auto-redirect first-time human visitors without affecting search/social crawlers.

pub mod bots;
pub mod catalog;
pub mod config;
pub mod defaults;
pub mod error;
pub mod middleware;
pub mod negotiate;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

pub use crate::bots::{DEFAULT_BOT_TOKENS, is_bot, is_bot_with_extra};
pub use crate::catalog::MessageCatalog;
pub use crate::config::I18nConfig;
pub use crate::defaults::{
    DEFAULT_COOKIE_MAX_AGE_SECS, DEFAULT_COOKIE_NAME, DEFAULT_COUNTRY_HEADER, DEFAULT_GIFS_LOCALES,
    DEFAULT_LOCALE, LOCALE_VARY_HEADER, default_country_locale_map, default_language_aliases,
    is_rtl_locale, native_locale_name, normalize_locale_code,
};
pub use crate::error::I18nError;
pub use crate::middleware::{CaptureLocaleCookie, locale_redirect};
pub use crate::negotiate::{
    AcceptLanguageTag, HreflangLink, LocaleInfo, LocaleNegotiator, LocalePath, LocaleProps,
    RedirectDecision, parse_accept_language,
};

/// Registers [`I18nConfig`] discovery, a singleton [`LocaleNegotiator`], and a singleton
/// [`MessageCatalog`] (auto-loaded from `I18N_MESSAGES_DIR` when configured).
pub struct I18nServiceProvider;

impl ServiceProvider for I18nServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        let cookie_name = app
            .config()
            .section::<I18nConfig>()
            .normalized_cookie_name()
            .to_owned();
        app.middleware()
            .web(|web| {
                web.prepend(CaptureLocaleCookie::new(cookie_name));
            });

        app.singleton(async |app| {
            let cfg = app.config().section::<I18nConfig>().clone();
            Ok(LocaleNegotiator::from_config(&cfg))
        });

        app.singleton(async |app| {
            let cfg = app.config().section::<I18nConfig>().clone();
            let default_locale = cfg.normalized_default_locale();
            if let Some(dir) = cfg.normalized_messages_dir() {
                let catalog = MessageCatalog::from_dir(dir, &default_locale).map_err(|err| {
                    tracing::error!(dir, error = %err, "Failed to load I18N_MESSAGES_DIR");
                    laravel::Error::from(err)
                })?;
                Ok(catalog)
            } else {
                Ok(MessageCatalog::new(default_locale))
            }
        });
    }
}
