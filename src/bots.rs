/// Substring patterns (matched case-insensitively) identifying search-engine crawlers, social
/// link-preview fetchers, AI indexers, and headless/CLI tools that must stay on the canonical
/// default locale rather than being geo-redirected.
pub const DEFAULT_BOT_TOKENS: &[&str] = &[
    // Generic crawler markers
    "bot",
    "crawl",
    "spider",
    "slurp",
    // Major search engines & ad/audit crawlers
    "googlebot",
    "bingbot",
    "duckduckbot",
    "applebot",
    "yandex",
    "baiduspider",
    "sogou",
    "mediapartners",
    "adsbot",
    "lighthouse",
    "pagespeed",
    // Social & messaging link-preview bots
    "twitterbot",
    "facebookexternalhit",
    "facebot",
    "linkedinbot",
    "slackbot",
    "discordbot",
    "whatsapp",
    "telegrambot",
    // AI crawlers & assistants
    "gptbot",
    "chatgpt-user",
    "oai-searchbot",
    "claudebot",
    "claude-web",
    "anthropic",
    "perplexity",
    "bytespider",
    "ccbot",
    // SEO tools & programmatic clients
    "ahrefs",
    "semrush",
    "mj12bot",
    "dotbot",
    "curl",
    "wget",
    "headless",
];

/// Returns `true` when `user_agent` matches a known search-engine, social, AI, or CLI crawler.
///
/// Matches case-insensitively with zero regex compilation overhead.
#[must_use]
pub fn is_bot(user_agent: Option<&str>) -> bool {
    is_bot_with_extra(user_agent, &[])
}

/// Same as [`is_bot`], additionally checking caller-supplied case-insensitive substring tokens.
#[must_use]
pub fn is_bot_with_extra(user_agent: Option<&str>, extra_tokens: &[String]) -> bool {
    let Some(ua) = user_agent.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = ua.to_ascii_lowercase();
    DEFAULT_BOT_TOKENS.iter().any(|&token| {
        if token == "bot" {
            contains_bot_marker(ua, &lower)
        } else {
            lower.contains(token)
        }
    }) || extra_tokens
        .iter()
        .filter(|token| !token.trim().is_empty())
        .any(|token| lower.contains(&token.trim().to_ascii_lowercase()))
}

/// Token-aware check for the generic `"bot"` marker so real device identifiers such as `CUBOT`
/// (or ordinary words containing `"bot"`) are not misclassified as crawlers, while standalone
/// `"bot"`, hyphen/underscore/slash-delimited `"my-bot"`, `"/bot.html"`, and CamelCase
/// `"CustomBot/1.0"` still match.
fn contains_bot_marker(original: &str, lower: &str) -> bool {
    let orig_bytes = original.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find("bot") {
        let idx = start + rel;
        let after = idx + 3;

        let boundary_before = if idx == 0 {
            true
        } else {
            let prev = orig_bytes[idx - 1];
            !prev.is_ascii_alphabetic()
                || (prev.is_ascii_lowercase() && orig_bytes[idx].is_ascii_uppercase())
        };

        let boundary_after = if after >= lower_bytes.len() {
            true
        } else {
            let next = lower_bytes[after];
            !next.is_ascii_alphabetic()
                || (next == b's'
                    && lower_bytes
                        .get(after + 1)
                        .is_none_or(|b| !b.is_ascii_alphabetic()))
        };

        if boundary_before && boundary_after {
            return true;
        }
        start = idx + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_search_social_ai_and_cli_bots_but_not_browsers() {
        for ua in [
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
            "DuckDuckBot/1.1; (+http://duckduckgo.com/duckduckbot.html)",
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_5) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/13.1.1 Safari/605.1.15 (Applebot/0.1)",
            "Twitterbot/1.0",
            "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)",
            "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)",
            "Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)",
            "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko); compatible; GPTBot/1.0",
            "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; ClaudeBot/1.0)",
            "WhatsApp/2.23.20.0",
            "curl/8.7.1",
            "Mozilla/5.0 (X11; Linux x86_64) HeadlessChrome/124.0.0.0",
        ] {
            assert!(is_bot(Some(ua)), "expected bot match for: {ua}");
        }

        for ua in [
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:132.0) Gecko/20100101 Firefox/132.0",
            "Mozilla/5.0 (Linux; Android 13; CUBOT P80) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
        ] {
            assert!(!is_bot(Some(ua)), "unexpected bot match for browser: {ua}");
        }

        assert!(is_bot(Some("MyCustomBot/1.0")));
        assert!(is_bot(Some("my-bot/1.0")));

        assert!(!is_bot(None));
        assert!(is_bot_with_extra(
            Some("MyCustomAuditor/1.0"),
            &["mycustomauditor".to_owned()]
        ));
    }
}
