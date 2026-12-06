use laravel::container::Inject;
use laravel::http::{Middleware, Next, Request, Response, header, middleware};

use crate::defaults::DEFAULT_COUNTRY_HEADER;
use crate::negotiate::LocaleNegotiator;

/// Plaintext value of the configured locale cookie captured before `EncryptCookies` runs on
/// `web` routes, allowing client-side JS switchers (`document.cookie = "site_locale=de"`) to
/// override locale redirects without clobbering the application's `EncryptCookies` exemptions.
#[derive(Debug, Clone)]
pub(crate) struct CapturedLocaleCookie(pub(crate) String);

/// Middleware prepended before `EncryptCookies` in the `web` group by
/// [`crate::I18nServiceProvider`] so unencrypted JS-set locale cookies remain readable via
/// [`LocaleNegotiator::cookie_locale`].
#[derive(Debug, Clone)]
pub struct CaptureLocaleCookie {
    cookie_name: String,
}

impl CaptureLocaleCookie {
    #[must_use]
    pub fn new(cookie_name: impl Into<String>) -> Self {
        Self {
            cookie_name: cookie_name.into(),
        }
    }
}

impl Middleware for CaptureLocaleCookie {
    async fn handle(&self, mut request: Request, next: Next) -> laravel::Result<Response> {
        if let Some(raw) = request.cookie(&self.cookie_name) {
            request.extensions_mut().insert(CapturedLocaleCookie(raw));
        }
        Ok(next.run(request).await)
    }
}

/// Middleware that performs SEO-safe first-visit `302` locale redirects (`Vary: Accept-Language,
/// CF-IPCountry, Cookie`) on configured localizable paths while bypassing bots and honoring the
/// `site_locale` preference cookie.
#[middleware]
pub async fn locale_redirect(
    negotiator: Inject<LocaleNegotiator>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(mut redirect) = negotiator.redirect_decision(&request).into_response() {
        let country_hdr = negotiator.country_header();
        if !country_hdr.eq_ignore_ascii_case(DEFAULT_COUNTRY_HEADER) {
            redirect = redirect.with_header(
                "vary",
                format!("Accept-Language, {country_hdr}, Cookie"),
            );
        }
        return redirect;
    }

    let should_vary = negotiator.should_vary_response(&request);
    let country_hdr = negotiator.country_header().to_owned();
    let response = next.run(request).await;
    if should_vary {
        let vary_country = if country_hdr.eq_ignore_ascii_case(DEFAULT_COUNTRY_HEADER) {
            "CF-IPCountry"
        } else {
            country_hdr.as_str()
        };
        append_vary_tokens(response, &["Accept-Language", vary_country, "Cookie"])
    } else {
        response
    }
}

fn append_vary_tokens(response: Response, required: &[&str]) -> Response {
    let mut existing: Vec<String> = response
        .headers()
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();

    if existing.iter().any(|t| t == "*") {
        return response;
    }

    for &token in required {
        if !existing.iter().any(|e| e.eq_ignore_ascii_case(token)) {
            existing.push(token.to_owned());
        }
    }

    response.with_header("vary", existing.join(", "))
}
