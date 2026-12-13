use std::fs;

use laravel::container::Inject;
use laravel::head::{self, Head};
use laravel::http::{Request, Response};
use laravel::testing::prelude::*;
use laravel_rust_i18n::{
    DEFAULT_GIFS_LOCALES, I18nError, I18nServiceProvider, LOCALE_VARY_HEADER, LocaleNegotiator,
    MessageCatalog, is_rtl_locale, locale_redirect, parse_accept_language,
};

#[test]
fn parses_weighted_accept_language_and_resolves_macrolanguage_and_regional_aliases() {
    let parsed = parse_accept_language("fr-CH, fr;q=0.9, en;q=0.8, de;q=0.7, *;q=0.5, es;q=0");
    assert_eq!(parsed.len(), 4);
    assert_eq!(parsed[0].tag, "fr-CH");
    assert_eq!(parsed[1].tag, "fr");
    assert_eq!(parsed[2].tag, "en");
    assert_eq!(parsed[3].tag, "de");

    // 40-locale gifs catalog
    let gifs = LocaleNegotiator::gifs_default();
    assert_eq!(gifs.supported_locales().len(), 40);
    assert_eq!(
        gifs.match_accept_language(Some("no-NO, en;q=0.5")),
        Some("nb")
    );
    assert_eq!(
        gifs.match_accept_language(Some("nn;q=0.9, en;q=0.4")),
        Some("nb")
    );
    assert_eq!(
        gifs.match_accept_language(Some("fil-PH, en;q=0.8")),
        Some("tl")
    );
    assert_eq!(
        gifs.match_accept_language(Some("zh-HK, en;q=0.5")),
        Some("zh")
    );
    assert_eq!(gifs.match_accept_language(Some("zh-TW")), Some("zh"));
    assert_eq!(
        gifs.match_accept_language(Some("pt-BR, en;q=0.5")),
        Some("pt")
    );
    assert_eq!(gifs.match_accept_language(Some("pt-PT")), Some("pt"));
    assert_eq!(
        gifs.match_accept_language(Some("xx-YY;q=1.0, de-AT;q=0.8, ja;q=0.9")),
        Some("ja")
    );
    // Zero weight excluded
    assert_eq!(
        gifs.match_accept_language(Some("de;q=0, fr;q=0.5")),
        Some("fr")
    );

    // Regional/script-aware app supporting zh-Hant & pt-BR explicitly
    let regional = LocaleNegotiator::new("en", &["en", "zh-Hans", "zh-Hant", "pt-BR", "pt-PT"])
        .expect("regional negotiator");
    assert_eq!(
        regional.match_accept_language(Some("zh-HK")),
        Some("zh-Hant")
    );
    assert_eq!(
        regional.match_accept_language(Some("zh-TW")),
        Some("zh-Hant")
    );
    assert_eq!(
        regional.match_accept_language(Some("zh-CN")),
        Some("zh-Hans")
    );
    assert_eq!(regional.match_accept_language(Some("pt-BR")), Some("pt-BR"));
    assert_eq!(regional.match_accept_language(Some("pt-PT")), Some("pt-PT"));
}

#[test]
fn resolves_country_fallback_and_accept_language_precedence() {
    let gifs = LocaleNegotiator::gifs_default();

    // Country map edge cases from gifs
    assert_eq!(gifs.match_country(Some("CY")), Some("el"));
    assert_eq!(gifs.match_country(Some("NO")), Some("nb"));
    assert_eq!(gifs.match_country(Some("PH")), Some("tl"));
    assert_eq!(gifs.match_country(Some("BR")), Some("pt"));
    assert_eq!(gifs.match_country(Some("DE")), Some("de"));
    assert_eq!(gifs.match_country(Some("MX")), Some("es"));
    assert_eq!(gifs.match_country(Some("US")), None);
    assert_eq!(gifs.match_country(Some("XX")), None);
    assert_eq!(gifs.match_country(Some("T1")), None);

    // Accept-Language wins: English speaker visiting from Germany stays on English!
    assert_eq!(
        gifs.detect_locale_from_headers(Some("en-US,en;q=0.9"), Some("DE")),
        Some("en")
    );
    // Unmatched Accept-Language falls back to CF-IPCountry
    assert_eq!(
        gifs.detect_locale_from_headers(Some("is-IS"), Some("JP")),
        Some("ja")
    );
}

#[test]
fn builds_paths_hreflang_head_props_and_catalog_from_dir() {
    let gifs =
        LocaleNegotiator::gifs_default().with_localizable_paths(&["/", "/tools", "/tools/*"]);

    assert_eq!(
        gifs.localized_path("en", "/tools/gif-compressor"),
        "/tools/gif-compressor"
    );
    assert_eq!(
        gifs.localized_path("fr", "/tools/gif-compressor"),
        "/fr/tools/gif-compressor"
    );
    assert_eq!(gifs.localized_path("ja", "/"), "/ja");
    assert_eq!(gifs.localized_path("en", "/"), "/");

    let split = gifs.split_locale_path("/hi/tools");
    assert_eq!(split.locale, "hi");
    assert_eq!(split.path, "/tools");

    let split_root = gifs.split_locale_path("/ja");
    assert_eq!(split_root.locale, "ja");
    assert_eq!(split_root.path, "/");

    let split_app = gifs.split_locale_path("/app");
    assert_eq!(split_app.locale, "en");
    assert_eq!(split_app.path, "/app");

    // 40 locales + x-default = 41 hreflang links
    let links = gifs.hreflang_links("/tools/gif-to-png", Some("https://gifs.so"));
    assert_eq!(links.len(), DEFAULT_GIFS_LOCALES.len() + 1);
    assert!(
        links
            .iter()
            .any(|l| l.hreflang == "x-default" && l.href == "https://gifs.so/tools/gif-to-png")
    );
    assert!(
        links
            .iter()
            .any(|l| l.hreflang == "en" && l.href == "https://gifs.so/tools/gif-to-png")
    );
    assert!(
        links
            .iter()
            .any(|l| l.hreflang == "de" && l.href == "https://gifs.so/de/tools/gif-to-png")
    );
    assert!(
        links
            .iter()
            .any(|l| l.hreflang == "nb" && l.href == "https://gifs.so/nb/tools/gif-to-png")
    );

    // Inertia props & RTL flag
    let props = gifs.inertia_props("de", None);
    assert_eq!(props.locale, "de");
    assert_eq!(props.default_locale, "en");
    assert_eq!(props.dir, "ltr");
    assert_eq!(props.cookie_name, "site_locale");
    assert_eq!(props.supported_locales.len(), 40);

    // Switch target preserves query and keeps non-localizable routes unprefixed
    assert_eq!(
        gifs.switch_target("/tools/gif-cropper", Some("preset=square"), "es")
            .unwrap(),
        "/es/tools/gif-cropper?preset=square"
    );
    assert_eq!(
        gifs.switch_target("/app/settings", Some("tab=billing"), "es")
            .unwrap(),
        "/app/settings?tab=billing"
    );

    // MessageCatalog directory loading + namespace merge
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("en.json"),
        r#"{"Home":{"title":"Hello {name}","sub":"Welcome"}}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("es.json"),
        r#"{"Home":{"title":"Hola {name}"}}"#,
    )
    .unwrap();
    let catalog = MessageCatalog::from_dir(dir.path(), "en").unwrap();
    assert_eq!(
        catalog.t("es", "Home.title", &[("name", "Mundo")]),
        "Hola Mundo"
    );
    assert_eq!(catalog.t("es", "Home.sub", &[]), "Welcome");
    let ns = catalog.namespace("es", "Home").unwrap();
    assert_eq!(ns["title"], "Hola {name}");
    assert_eq!(ns["sub"], "Welcome");
}

fn create_i18n_app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(I18nServiceProvider);
        })
        .with_envs([
            ("APP_URL", "https://gifs.so"),
            ("I18N_REDIRECT_ENABLED", "true"),
            ("I18N_DEFAULT_LOCALE", "en"),
            ("I18N_LOCALIZABLE_PATHS", "/,/tools,/tools/*"),
            ("I18N_COOKIE_NAME", "site_locale"),
            ("I18N_COOKIE_MAX_AGE_SECS", "31536000"),
        ])
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route
                    .get(
                        "/",
                        |neg: Inject<LocaleNegotiator>, req: Request| async move {
                            let head = neg.apply_hreflang_head(
                                Head::new().title("Home"),
                                "/",
                                Some("https://gifs.so"),
                            );
                            head::merge(head);
                            let rendered =
                                head::render().map(|h| h.to_string()).unwrap_or_default();
                            let locale = neg.resolve_request_locale(&req);
                            Response::new(format!("locale={locale}\n{rendered}"))
                        },
                    )
                    .middleware(locale_redirect);

                route
                    .get(
                        "/tools/compress",
                        |neg: Inject<LocaleNegotiator>, req: Request| async move {
                            Response::new(neg.resolve_request_locale(&req).to_owned())
                        },
                    )
                    .middleware(locale_redirect);

                route
                    .post("/tools/compress", || async { "posted" })
                    .middleware(locale_redirect);

                route
                    .get("/blog", || async { "blog-unlocalized" })
                    .middleware(locale_redirect);

                route.post("/set-locale", |neg: Inject<LocaleNegotiator>| async move {
                    let cookie = neg.build_locale_cookie("en").expect("valid locale cookie");
                    Response::new("ok").with_cookie(cookie)
                });
            });
        })
        .create()
}

#[laravel::test(app = create_i18n_app)]
async fn seo_safe_redirects_bot_bypass_cookie_override_and_hreflang_render(
    app: Application,
) -> laravel::Result<()> {
    // 1. Human visitor with Accept-Language: de gets 302 + Vary + preserved query string.
    let de_redirect = app
        .get("/tools/compress?quality=80")
        .header("accept-language", "de-DE,de;q=0.9,en;q=0.5")
        .header("user-agent", "Mozilla/5.0 Chrome/131.0")
        .await;
    de_redirect.assert_status(302);
    assert_eq!(
        de_redirect.header("location"),
        Some("/de/tools/compress?quality=80")
    );
    assert_eq!(de_redirect.header("vary"), Some(LOCALE_VARY_HEADER));

    // 2. Geo fallback via CF-IPCountry redirects Japanese visitor on `/` to `/ja`.
    let jp_redirect = app
        .get("/")
        .header("cf-ipcountry", "JP")
        .header("user-agent", "Mozilla/5.0 Safari/605.1")
        .await;
    jp_redirect.assert_status(302);
    assert_eq!(jp_redirect.header("location"), Some("/ja"));
    assert_eq!(jp_redirect.header("vary"), Some(LOCALE_VARY_HEADER));

    // 3. Crawlers (Googlebot, GPTBot, ClaudeBot, Twitterbot, etc.) NEVER get geo-redirected!
    for bot_ua in [
        "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
        "Mozilla/5.0 (compatible; bingbot/2.0)",
        "DuckDuckBot/1.1",
        "Applebot/0.1",
        "Twitterbot/1.0",
        "facebookexternalhit/1.1",
        "Slackbot-LinkExpanding 1.0",
        "Discordbot/2.0",
        "GPTBot/1.0",
        "ClaudeBot/1.0",
    ] {
        let resp = app
            .get("/")
            .header("accept-language", "de-DE")
            .header("cf-ipcountry", "DE")
            .header("user-agent", bot_ua)
            .await;
        resp.assert_ok();
        let body = resp.text();
        assert!(
            body.starts_with("locale=en\n"),
            "bot was redirected: {bot_ua}"
        );
        assert!(body.contains(r#"hreflang="x-default""#));
        assert!(body.contains(r#"hreflang="de""#));
    }

    // 4. Explicit `site_locale=en` cookie prevents redirect even for German Accept-Language/IP!
    let cookie_resp = app.post("/set-locale").await;
    cookie_resp.assert_ok();
    let set_cookie = cookie_resp.header("set-cookie").expect("set-cookie");
    assert!(set_cookie.contains("site_locale=en"));
    assert!(!set_cookie.to_ascii_lowercase().contains("httponly"));
    assert!(set_cookie.to_ascii_lowercase().contains("samesite=lax"));

    let overridden = app
        .get("/tools/compress")
        .header("accept-language", "de-DE")
        .header("cf-ipcountry", "DE")
        .header("cookie", "site_locale=en")
        .await;
    overridden.assert_ok();
    assert_eq!(overridden.text(), "en");

    // 5. Non-localizable paths and non-GET/HEAD methods never redirect.
    app.get("/blog")
        .header("accept-language", "es-ES")
        .await
        .assert_ok();
    app.post("/tools/compress")
        .header("accept-language", "es-ES")
        .await
        .assert_ok();

    Ok(())
}

#[test]
fn hardening_switch_target_split_locale_merge_precedence_and_single_pass_interpolation() {
    let neg = LocaleNegotiator::gifs_default().with_localizable_paths(&["/*"]);

    // Protocol-relative, backslash, and control-char inputs are rejected in switch_target.
    assert!(neg.switch_target("//evil.com/path", None, "en").is_err());
    assert!(neg.switch_target("/\\evil.com", None, "de").is_err());
    assert!(neg.switch_target("/tools\r\nX-Injected: 1", None, "de").is_err());
    assert!(neg.switch_target("/tools", Some("a=1\r\nX: 2"), "de").is_err());
    assert!(neg.switch_target("/tools", Some("a=1#frag"), "de").is_err());

    // Double slash after locale prefix collapses to a safe single leading slash.
    let split = neg.split_locale_path("/de//evil.com");
    assert_eq!(split.locale, "de");
    assert_eq!(split.path, "/evil.com");
    assert_eq!(
        neg.switch_target("/de//evil.com", None, "en").unwrap(),
        "/evil.com"
    );

    // Regional default locale ("en-GB") must take precedence over primary ("en") in merged_messages.
    let mut regional = MessageCatalog::new("en-GB");
    regional
        .insert_json_str("en", r#"{"Hero":{"colour":"color","only_en":"shared"}}"#)
        .unwrap();
    regional
        .insert_json_str("en-GB", r#"{"Hero":{"colour":"colour"}}"#)
        .unwrap();
    let merged = regional.merged_messages("en-GB");
    assert_eq!(merged["Hero"]["colour"], "colour");
    assert_eq!(merged["Hero"]["only_en"], "shared");

    // Single-pass interpolation never reparses substituted values (no injection / exponential blowup).
    let mut interp = MessageCatalog::new("en");
    interp
        .insert_json_str("en", r#"{"msg":"{name}: {role}","bomb":"{a0}"}"#)
        .unwrap();
    assert_eq!(
        interp.t("en", "msg", &[("name", "{role}"), ("role", "admin")]),
        "{role}: admin"
    );
    let bomb_params: Vec<(String, String)> = (0..30)
        .map(|i| (format!("a{i}"), format!("{{a{}}}{{a{}}}", i + 1, i + 1)))
        .collect();
    let bomb_refs: Vec<(&str, &str)> = bomb_params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let out = interp.t("en", "bomb", &bomb_refs);
    assert_eq!(out, "{a1}{a1}");
}

#[cfg(unix)]
#[test]
fn catalog_from_dir_registers_in_root_symlink_under_link_locale_name() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("en.json"), r#"{"Title":"Hello"}"#).unwrap();
    symlink(dir.path().join("en.json"), dir.path().join("de.json")).unwrap();

    let catalog = MessageCatalog::from_dir(dir.path(), "en").unwrap();
    assert!(catalog.has_locale("en"));
    assert!(catalog.has_locale("de"));
    assert_eq!(catalog.t("de", "Title", &[]), "Hello");
}

fn create_wildcard_web_app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(I18nServiceProvider);
        })
        .with_envs([
            ("APP_URL", "http://internal.local"),
            ("SESSION_SECURE_COOKIE", "true"),
            ("I18N_REDIRECT_ENABLED", "true"),
            ("I18N_DEFAULT_LOCALE", "en"),
            ("I18N_LOCALIZABLE_PATHS", "/*"),
            ("I18N_COUNTRY_HEADER", "X-Geo-Country"),
            ("I18N_COOKIE_NAME", "site_locale"),
        ])
        .with_routing(|routing, _| {
            routing.web(|route| {
                route
                    .get("/", |neg: Inject<LocaleNegotiator>, req: Request| async move {
                        Response::new(neg.resolve_request_locale(&req).to_owned())
                            .with_header("vary", "Accept-Encoding")
                    })
                    .middleware(locale_redirect);

                route
                    .get(
                        "/de",
                        |neg: Inject<LocaleNegotiator>, req: Request| async move {
                            Response::new(neg.resolve_request_locale(&req).to_owned())
                        },
                    )
                    .middleware(locale_redirect);

                route
                    .get(
                        "/de/tools",
                        |neg: Inject<LocaleNegotiator>, req: Request| async move {
                            Response::new(neg.resolve_request_locale(&req).to_owned())
                        },
                    )
                    .middleware(locale_redirect);

                route.post("/set", |neg: Inject<LocaleNegotiator>| async move {
                    let cookie = neg.build_locale_cookie("de").expect("cookie");
                    Response::new("set").with_cookie(cookie)
                });

                route.post("/clear", |neg: Inject<LocaleNegotiator>| async move {
                    let cookie = neg.removal_cookie();
                    Response::new("cleared").with_cookie(cookie)
                });
            });
        })
        .create()
}

#[laravel::test(app = create_wildcard_web_app)]
async fn wildcard_no_loop_web_plaintext_cookie_vary_and_cookie_security(
    app: Application,
) -> laravel::Result<()> {
    // 1. Already-localized `/de` and `/de/tools` must NOT redirect under `/*` (no /de -> /de/de loop).
    let de_root = app
        .get("/de")
        .header("accept-language", "de-DE")
        .header("user-agent", "Mozilla/5.0 Chrome/131.0")
        .await;
    de_root.assert_ok();
    assert_eq!(de_root.text(), "de");

    let de_sub = app
        .get("/de/tools")
        .header("accept-language", "fr-FR")
        .header("user-agent", "Mozilla/5.0 Chrome/131.0")
        .await;
    de_sub.assert_ok();
    assert_eq!(de_sub.text(), "de");

    // 2. Plaintext JS-set cookie on `web` group (with EncryptCookies active) prevents redirect!
    let js_override = app
        .get("/")
        .header("accept-language", "de-DE")
        .header("x-geo-country", "DE")
        .header("cookie", "site_locale=en")
        .await;
    js_override.assert_ok();
    assert_eq!(js_override.text(), "en");
    // Pass-through localizable response appends Vary tokens (including custom country header)
    // while preserving the handler's existing `Accept-Encoding` token.
    let pass_vary = js_override.header("vary").expect("pass-through vary");
    assert!(pass_vary.contains("Accept-Encoding"), "vary={pass_vary}");
    assert!(pass_vary.contains("Accept-Language"), "vary={pass_vary}");
    assert!(pass_vary.contains("X-Geo-Country"), "vary={pass_vary}");
    assert!(pass_vary.contains("Cookie"), "vary={pass_vary}");

    // 3. Redirect on custom country header emits that header in `Vary`.
    let geo_redir = app
        .get("/")
        .header("x-geo-country", "JP")
        .header("user-agent", "Mozilla/5.0 Chrome/131.0")
        .await;
    geo_redir.assert_status(302);
    assert_eq!(geo_redir.header("location"), Some("/ja"));
    assert_eq!(
        geo_redir.header("vary"),
        Some("Accept-Language, X-Geo-Country, Cookie")
    );

    // 4. `build_locale_cookie` honors `SESSION_SECURE_COOKIE=true` even behind HTTP `APP_URL`.
    let set_resp = app.post("/set").await;
    set_resp.assert_ok();
    let set_cookie = set_resp.header("set-cookie").expect("set-cookie");
    let lower_set = set_cookie.to_ascii_lowercase();
    assert!(lower_set.contains("secure"), "expected Secure flag: {set_cookie}");
    assert!(!lower_set.contains("httponly"), "expected HttpOnly=false: {set_cookie}");

    // 5. `removal_cookie` with `with_cookie` expires the cookie immediately (`Max-Age=0`) and
    // preserves `SameSite=Lax`, `HttpOnly=false`, and `Secure`.
    let clear_resp = app.post("/clear").await;
    clear_resp.assert_ok();
    let clear_cookie = clear_resp.header("set-cookie").expect("clear set-cookie");
    let lower_clear = clear_cookie.to_ascii_lowercase();
    assert!(
        lower_clear.contains("max-age=0"),
        "expected Max-Age=0 on removal cookie: {clear_cookie}"
    );
    assert!(
        lower_clear.contains("samesite=lax"),
        "expected SameSite=Lax on removal cookie: {clear_cookie}"
    );
    assert!(
        lower_clear.contains("secure"),
        "expected Secure on removal cookie: {clear_cookie}"
    );
    assert!(
        !lower_clear.contains("httponly"),
        "expected HttpOnly=false on removal cookie: {clear_cookie}"
    );

    Ok(())
}

#[test]
fn accept_language_exclusions_qvalue_grammar_and_progressive_bcp47_lookup() {
    // Reject invalid HTTP qvalues and duplicate q parameters; accept valid boundaries.
    let parsed = parse_accept_language(
        "fr;q=1e0, es;q=+0.9, it;q=0.1234, nl;q=0.8;q=0.9, de;q=0.999, ja;q=1.000, ko;q=0.001",
    );
    let tags: Vec<&str> = parsed.iter().map(|t| t.tag.as_str()).collect();
    assert_eq!(tags, vec!["ja", "de", "ko"]);

    // Country fallback must honor explicit q=0 exclusions.
    let gifs = LocaleNegotiator::gifs_default();
    assert_eq!(
        gifs.detect_locale_from_headers(Some("de;q=0"), Some("DE")),
        None
    );
    assert_eq!(
        gifs.detect_locale_from_headers(Some("de;q=0, fr;q=0.5"), Some("DE")),
        Some("fr")
    );
    assert_eq!(
        gifs.detect_locale_from_headers(Some("*;q=0"), Some("JP")),
        None
    );
    // Specific regional exclusion `de-AT;q=0` does not exclude `de` when only `de` is supported.
    assert_eq!(
        gifs.detect_locale_from_headers(Some("de-AT;q=0"), Some("DE")),
        Some("de")
    );
    // When `de;q=0` is set and `de-AT` is not supported, `de-AT;q=0.8` falling back to `de` is excluded.
    assert_eq!(
        gifs.detect_locale_from_headers(Some("de;q=0, de-AT;q=0.8"), Some("DE")),
        None
    );
    // When `de-AT` IS supported, more specific `de-AT;q=0.8` overrides `de;q=0`.
    let with_regional = LocaleNegotiator::new("en", &["en", "de", "de-AT"]).unwrap();
    assert_eq!(
        with_regional.detect_locale_from_headers(Some("de;q=0, de-AT;q=0.8"), Some("DE")),
        Some("de-AT")
    );

    // Progressive BCP 47 prefix truncation preserves 3-part supported locales.
    let chinese = LocaleNegotiator::new("en", &["en", "zh-Hant", "zh-Hant-TW"]).unwrap();
    assert_eq!(
        chinese.match_accept_language(Some("zh-Hant-TW-u-ca-gregory")),
        Some("zh-Hant-TW")
    );
    let chinese_two = LocaleNegotiator::new("en", &["en", "zh-Hant"]).unwrap();
    assert_eq!(
        chinese_two.match_accept_language(Some("zh-Hant-TW-u-ca-gregory")),
        Some("zh-Hant")
    );
}

#[test]
fn route_prefix_validation_trailing_wildcards_switch_target_and_rtl_scripts() {
    let neg = LocaleNegotiator::gifs_default()
        .with_localizable_paths(&["/", "/tools/*", "/products-*", "/exact"]);

    // Malformed locale segments must NOT be stripped as locale prefixes.
    let bad1 = neg.split_locale_path("/de-/about");
    assert_eq!(bad1.locale, "en");
    assert_eq!(bad1.path, "/de-/about");

    let bad2 = neg.split_locale_path("/_de/about");
    assert_eq!(bad2.locale, "en");
    assert_eq!(bad2.path, "/_de/about");

    let bad3 = neg.split_locale_path("/de__/about");
    assert_eq!(bad3.locale, "en");
    assert_eq!(bad3.path, "/de__/about");

    // Valid uppercase/lowercase prefixes continue to resolve.
    let ok_upper = neg.split_locale_path("/DE/about");
    assert_eq!(ok_upper.locale, "de");
    assert_eq!(ok_upper.path, "/about");

    // Trailing wildcard patterns distinguish segment `/*` from textual `-*`.
    assert!(neg.has_localized_equivalent("/tools"));
    assert!(neg.has_localized_equivalent("/tools/compress"));
    assert!(!neg.has_localized_equivalent("/toolshed"));
    assert!(neg.has_localized_equivalent("/products-sale"));
    assert!(neg.has_localized_equivalent("/products-2026/a"));
    assert!(!neg.has_localized_equivalent("/products"));
    assert!(neg.has_localized_equivalent("/exact"));
    assert!(!neg.has_localized_equivalent("/exact/sub"));

    // Non-localizable switch_target preserves trailing slash verbatim.
    assert_eq!(
        neg.switch_target("/app/settings/", Some("tab=billing"), "de")
            .unwrap(),
        "/app/settings/?tab=billing"
    );

    // Script-aware RTL detection propagates to Inertia props.
    assert!(is_rtl_locale("pa-Arab"));
    assert!(is_rtl_locale("az-Arab"));
    assert!(!is_rtl_locale("ar-Latn"));
    assert!(is_rtl_locale("he"));
    assert!(!is_rtl_locale("en"));

    let script_neg =
        LocaleNegotiator::new("en", &["en", "he", "pa-Arab", "az-Arab", "ar-Latn"]).unwrap();
    let pa_props = script_neg.inertia_props("pa-Arab", None);
    assert_eq!(pa_props.dir, "rtl");
    let ar_latn_props = script_neg.inertia_props("ar-Latn", None);
    assert_eq!(ar_latn_props.dir, "ltr");
    let find_rtl = |code: &str| {
        pa_props
            .supported_locales
            .iter()
            .find(|l| l.code == code)
            .unwrap()
            .rtl
    };
    assert!(find_rtl("pa-Arab"));
    assert!(find_rtl("az-Arab"));
    assert!(!find_rtl("ar-Latn"));
    assert!(find_rtl("he"));
    assert!(!find_rtl("en"));
}

#[test]
fn catalog_canonicalizes_dotted_keys_validates_schema_and_handles_dir_edge_cases() {
    // Flat default + nested override agree across t(), namespace(), merged_messages().
    let cat1 = MessageCatalog::from_embedded(
        "en",
        &[
            ("en", r#"{"Home.title":"Hello","Home.sub":"Welcome"}"#),
            ("de", r#"{"Home":{"title":"Hallo"}}"#),
        ],
    )
    .unwrap();
    assert_eq!(cat1.t("de", "Home.title", &[]), "Hallo");
    assert_eq!(cat1.t("de", "Home.sub", &[]), "Welcome");
    assert_eq!(cat1.namespace("de", "Home.title").unwrap(), "Hallo");
    assert_eq!(cat1.merged_messages("de")["Home"]["title"], "Hallo");
    assert_eq!(cat1.merged_messages("de")["Home"]["sub"], "Welcome");

    // Nested default + flat override agree across all accessors.
    let cat2 = MessageCatalog::from_embedded(
        "en",
        &[
            ("en", r#"{"Home":{"title":"Hello","sub":"Welcome"}}"#),
            ("de", r#"{"Home.title":"Hallo"}"#),
        ],
    )
    .unwrap();
    assert_eq!(cat2.t("de", "Home.title", &[]), "Hallo");
    assert_eq!(cat2.namespace("de", "Home.title").unwrap(), "Hallo");
    assert_eq!(cat2.merged_messages("de")["Home"]["title"], "Hallo");

    // Null overrides act as absent translations and preserve fallback everywhere.
    let cat_null = MessageCatalog::from_embedded(
        "en",
        &[
            ("en", r#"{"Home":{"title":"Hello"}}"#),
            ("de", r#"{"Home":{"title":null}}"#),
        ],
    )
    .unwrap();
    assert_eq!(cat_null.t("de", "Home.title", &[]), "Hello");
    assert_eq!(cat_null.merged_messages("de")["Home"]["title"], "Hello");

    // Numeric leaf and object-to-string conflicts are rejected.
    let err_num = MessageCatalog::from_embedded("en", &[("en", r#"{"Home":{"count":42}}"#)]);
    assert!(matches!(err_num, Err(I18nError::InvalidCatalog { .. })));

    let err_conflict = MessageCatalog::from_embedded(
        "en",
        &[
            ("en", r#"{"Home":{"title":"Hello"}}"#),
            ("de", r#"{"Home":"Oops"}"#),
        ],
    );
    assert!(matches!(err_conflict, Err(I18nError::InvalidCatalog { .. })));

    // Duplicate normalized filenames in directory are rejected deterministically.
    let dup_dir = tempfile::tempdir().unwrap();
    fs::write(dup_dir.path().join("pt_BR.json"), r#"{"Title":"Oi"}"#).unwrap();
    fs::write(dup_dir.path().join("pt-BR.json"), r#"{"Title":"Olá"}"#).unwrap();
    let dup_err = MessageCatalog::from_dir(dup_dir.path(), "en");
    assert!(matches!(dup_err, Err(I18nError::InvalidCatalog { .. })));
}

#[cfg(unix)]
#[test]
fn catalog_from_dir_ignores_unrelated_dangling_non_json_entries() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("en.json"), r#"{"Title":"Hello"}"#).unwrap();
    symlink(
        dir.path().join("does-not-exist.txt"),
        dir.path().join("README.txt"),
    )
    .unwrap();

    let catalog = MessageCatalog::from_dir(dir.path(), "en").unwrap();
    assert_eq!(catalog.t("en", "Title", &[]), "Hello");
}

fn create_direct_redirect_app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(I18nServiceProvider);
        })
        .with_envs([
            ("I18N_REDIRECT_ENABLED", "true"),
            ("I18N_DEFAULT_LOCALE", "en"),
            ("I18N_LOCALIZABLE_PATHS", "/,/tools/*"),
            ("I18N_COUNTRY_HEADER", "X-Geo-Country"),
        ])
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get(
                    "/tools/compress",
                    |neg: Inject<LocaleNegotiator>, req: Request| async move {
                        neg.redirect_decision(&req)
                            .into_response()
                            .unwrap_or_else(|| Response::new("no-redirect"))
                    },
                );
            });
        })
        .create()
}

#[laravel::test(app = create_direct_redirect_app)]
async fn direct_redirect_decision_uses_custom_country_vary_and_preserves_raw_queries(
    app: Application,
) -> laravel::Result<()> {
    let double_q = app
        .get("/tools/compress??quality=80")
        .header("x-geo-country", "DE")
        .header("user-agent", "Mozilla/5.0 Chrome/131.0")
        .await;
    double_q.assert_status(302);
    assert_eq!(
        double_q.header("location"),
        Some("/de/tools/compress??quality=80")
    );
    assert_eq!(
        double_q.header("vary"),
        Some("Accept-Language, X-Geo-Country, Cookie")
    );

    let empty_q = app
        .get("/tools/compress?")
        .header("accept-language", "fr-FR")
        .header("user-agent", "Mozilla/5.0 Chrome/131.0")
        .await;
    empty_q.assert_status(302);
    assert_eq!(empty_q.header("location"), Some("/fr/tools/compress?"));

    Ok(())
}
