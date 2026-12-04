use laravel::container::Inject;
use laravel::http::{Next, Request, Response, middleware};

use crate::negotiate::LocaleNegotiator;

/// Middleware that performs SEO-safe first-visit `302` locale redirects (`Vary: Accept-Language,
/// CF-IPCountry, Cookie`) on configured localizable paths while bypassing bots and honoring the
/// `site_locale` preference cookie.
#[middleware]
pub async fn locale_redirect(
    negotiator: Inject<LocaleNegotiator>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(redirect) = negotiator.redirect_decision(&request).into_response() {
        return redirect;
    }
    next.run(request).await
}
