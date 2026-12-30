use kiteconnect::Error;
use kiteconnect::error::{ApiError, ErrorKind};
use serde_json::Value;

#[derive(Debug)]
pub struct MissingSession;

impl std::fmt::Display for MissingSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not logged in; run `kite auth login`")
    }
}

impl std::error::Error for MissingSession {}

/// Marks a `TokenException` that refused a sign-in. Kite uses that type both
/// for an expired session and for an API key it does not accept at sign-in,
/// and signing in again only helps with the first.
#[derive(Debug)]
pub struct SignInRefused;

impl std::fmt::Display for SignInRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("sign-in refused")
    }
}

/// Where an API key that Kite refused at sign-in was set. Context on that error.
#[derive(Debug)]
pub struct RefusedApiKey(pub String);

impl std::fmt::Display for RefusedApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the API key comes from {}", self.0)
    }
}

/// Whether Kite refused a sign-in because of its API key.
#[must_use]
pub fn api_key_refused(err: &anyhow::Error) -> bool {
    err.downcast_ref::<SignInRefused>().is_some()
        && matches!(err.downcast_ref::<Error>(), Some(Error::Api(api)) if api.message.contains("api_key"))
}

/// The error in the body of an answer. Kite can send one with HTTP 200, also where
/// it sends a file otherwise, and `Call::response` does not look at the body.
#[must_use]
pub fn error_in_body(body: &Value, http_status: u16) -> Option<ApiError> {
    let text = |key: &str| body.get(key).and_then(Value::as_str);
    (text("status") == Some("error")).then(|| {
        ApiError::new(
            ErrorKind::from(text("error_type").unwrap_or("Unknown")),
            text("message").unwrap_or_default(),
            http_status,
            body.get("data").cloned(),
        )
    })
}

/// Whether signing in would fix this error.
#[must_use]
pub fn needs_login(err: &anyhow::Error) -> bool {
    err.downcast_ref::<MissingSession>().is_some()
        || (err.downcast_ref::<SignInRefused>().is_none()
            && err
                .downcast_ref::<Error>()
                .is_some_and(Error::is_session_expired))
}

/// Context on a failed write that Kite may still have applied.
#[derive(Debug)]
pub struct OutcomeUnknown {
    /// What to check before retrying.
    pub check: &'static str,
}

impl std::fmt::Display for OutcomeUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the write outcome is unknown; {}", self.check)
    }
}

/// Whether a failed write may still have been applied.
///
/// An error Kite answers below 500 is a refusal. After a 5xx, a redirect, a
/// response that does not decode, or no response, the request may have reached
/// the OMS, so Kite advises checking the order book before retrying. The status decides,
/// not the error type: Kite sends `NetworkException` both for a rate limit
/// (429) and when it cannot reach the OMS (503).
#[must_use]
pub fn write_outcome_unknown(error: &Error) -> bool {
    match error {
        Error::Api(ApiError { status, .. }) => *status >= 500,
        Error::Http { status, .. } => !(400..500).contains(status),
        Error::Transport(_) | Error::Decode { .. } => true,
        _ => false,
    }
}

/// Whether Kite refused a sell because the holdings are not authorised at CDSL.
///
/// The status alone is not enough: Kite may ask for another step with a 428.
#[must_use]
pub fn needs_cdsl_authorisation(error: &Error) -> bool {
    matches!(error, Error::Api(ApiError { status: 428, message, .. }) if message.contains("CDSL"))
}

/// Rewrites the Markdown links Kite puts in some messages, `[text](url)`, as
/// `text: url`, for output that does not render Markdown.
#[must_use]
pub fn plain_links(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(middle) = rest.find("](http") {
        let (before, after) = (&rest[..middle], &rest[middle + 2..]);
        let (Some(open), Some(close)) = (before.rfind('['), after.find(')')) else {
            break;
        };
        out.push_str(&before[..open]);
        out.push_str(&before[open + 1..]);
        out.push_str(": ");
        out.push_str(&after[..close]);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Puts the unknown-outcome note in front of a message that shows only the
/// Kite error, and so would otherwise drop it.
#[must_use]
pub fn with_outcome_note(err: &anyhow::Error, message: String) -> String {
    match err.downcast_ref::<OutcomeUnknown>() {
        Some(unknown) => format!("{unknown}: {message}"),
        None => message,
    }
}

#[must_use]
pub fn error_type(err: &anyhow::Error) -> &str {
    if err.downcast_ref::<MissingSession>().is_some() {
        return "MissingSession";
    }
    if let Some(kite_error) = err.downcast_ref::<Error>() {
        return match kite_error {
            Error::Api(error) => error.kind.as_str(),
            Error::Blocked { .. } => "CloudflareBlocked",
            _ => "Error",
        };
    }
    "Error"
}

#[must_use]
pub fn format_error(err: &anyhow::Error) -> String {
    let message = match err.downcast_ref::<Error>() {
        Some(error @ Error::Decode { .. }) => with_outcome_note(err, error.to_string()),
        _ => format!("{err:#}"),
    };
    kiteconnect::error::sanitize_error(&message)
}

/// Collapse a transport-level failure into one short, actionable line, or
/// `None` when the error isn't a transport failure.
///
/// reqwest's `Display` chain is precise but unreadable as a one-line banner:
///
/// ```text
/// request failed: error sending request for url
/// (https://api.kite.trade/portfolio/positions): client error (Connect):
/// tcp connect error: Network unreachable (os error 101)
/// ```
///
/// Every poller emits that on each cycle while a laptop's `WiFi` is down, and it
/// reads as the terminal being broken rather than the connection being gone. An
/// API error, by contrast, carries a real message from Kite that the user needs
/// to see word-for-word, so this only ever fires for the transport layer.
#[must_use]
pub fn transport_error_summary(err: &str) -> Option<&'static str> {
    let lower = err.to_ascii_lowercase();
    if lower.contains("kite api error") || lower.contains("http ") {
        return None;
    }
    let unreachable = [
        "network unreachable",
        "network is unreachable",
        "no route to host",
        "dns error",
        "failed to lookup address information",
        "name or service not known",
        "temporary failure in name resolution",
    ];
    if unreachable.iter().any(|needle| lower.contains(needle)) {
        return Some("offline, no network route to Kite; retrying automatically");
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return Some("Kite is slow to respond (request timed out); retrying automatically");
    }
    let dropped = [
        "error sending request",
        "tcp connect error",
        "connection reset",
        "connection refused",
        "connection closed",
        "connection aborted",
        "broken pipe",
    ];
    if dropped.iter().any(|needle| lower.contains(needle)) {
        return Some("lost connection to Kite; retrying automatically");
    }
    None
}

/// Detect session expiry after the CLI poller has converted an error to text.
/// Only a `TokenException` means the server rejected the session.
#[must_use]
pub fn is_auth_error_text(err: &str) -> bool {
    err.contains("TokenException")
}

#[cfg(test)]
mod tests {
    use super::is_auth_error_text;
    #[test]
    fn is_auth_error_text_matches_token_exception() {
        assert!(is_auth_error_text(
            "kite API error TokenException (HTTP 403): Invalid session"
        ));
    }

    #[test]
    fn is_auth_error_text_matches_a_prefixed_token_exception() {
        assert!(is_auth_error_text(
            "marketwatch: kite API error TokenException (HTTP 403): Invalid session"
        ));
    }

    #[test]
    fn is_auth_error_text_ignores_plain_403() {
        assert!(!is_auth_error_text(
            "kite API error Forbidden (HTTP 403): no permission"
        ));
    }

    #[test]
    fn is_auth_error_text_ignores_unrelated_errors() {
        assert!(!is_auth_error_text("request failed: connection reset"));
        assert!(!is_auth_error_text(
            "kite API error InputException (HTTP 400): bad request"
        ));
        assert!(!is_auth_error_text("retrying after 403ms backoff"));
    }

    #[test]
    fn markdown_links_become_plain_text() {
        for (message, plain) in [
            (
                "Authorise shares. [Learn more](https://zrd.sh/cdsl-tpin)",
                "Authorise shares. Learn more: https://zrd.sh/cdsl-tpin",
            ),
            (
                "[A](https://a.test), then [B](http://b.test).",
                "A: https://a.test, then B: http://b.test.",
            ),
            ("Quantity [1] (max 5)", "Quantity [1] (max 5)"),
            ("[x](not a link)", "[x](not a link)"),
            ("[open](https://a.test", "[open](https://a.test"),
            ("no bracket](https://a.test)", "no bracket](https://a.test)"),
        ] {
            assert_eq!(super::plain_links(message), plain);
        }
    }

    #[test]
    fn only_a_428_about_cdsl_needs_authorisation() {
        use kiteconnect::error::{ApiError, ErrorKind};
        for (status, message, needed) in [
            (428, "10 shares need to be authorised at CDSL", true),
            (428, "Accept the risk disclosure first", false),
            (400, "CDSL is down for maintenance", false),
        ] {
            let error =
                kiteconnect::Error::Api(ApiError::new(ErrorKind::Input, message, status, None));
            assert_eq!(
                super::needs_cdsl_authorisation(&error),
                needed,
                "{status} {message}"
            );
        }
    }

    use super::transport_error_summary;

    /// The exact banner text from the reported "Failed to Load" recording. It
    /// has to collapse to one short line, not span the width of the terminal.
    const REPORTED: &str = "request failed: error sending request for url \
         (https://example.invalid/portfolio/positions): client error \
         (Connect): tcp connect error: Network unreachable (os error 101)";

    #[test]
    fn transport_summary_collapses_the_reported_connectivity_dump() {
        assert_eq!(
            transport_error_summary(REPORTED),
            Some("offline, no network route to Kite; retrying automatically")
        );
        for err in [
            "error sending request for url (...): dns error: failed to lookup address information",
            "No route to host (os error 113)",
        ] {
            assert_eq!(
                transport_error_summary(err),
                Some("offline, no network route to Kite; retrying automatically"),
                "{err}"
            );
        }
        assert_eq!(
            transport_error_summary("request failed: operation timed out"),
            Some("Kite is slow to respond (request timed out); retrying automatically")
        );
        for err in [
            "request failed: connection reset by peer",
            "request failed: error sending request for url (...)",
            "connection refused",
        ] {
            assert_eq!(
                transport_error_summary(err),
                Some("lost connection to Kite; retrying automatically"),
                "{err}"
            );
        }
    }

    #[test]
    fn transport_summary_leaves_real_api_errors_verbatim() {
        for err in [
            "kite API error TokenException (HTTP 403): Invalid session",
            "kite API error InputException (HTTP 400): Trigger cannot be created",
            "HTTP 502: <html>bad gateway</html>",
            "bad positions payload: missing field `net`",
        ] {
            assert_eq!(transport_error_summary(err), None, "{err}");
        }
    }

    #[test]
    fn error_messages_keep_context_and_suppress_decode_sources() {
        let error = anyhow::anyhow!("request_token=ERROR_SENTINEL").context("refresh session");
        assert_eq!(
            super::format_error(&error),
            "refresh session: request_token=<redacted>"
        );
        let source = <serde_json::Error as serde::de::Error>::custom("DECODE_SENTINEL");
        let error = anyhow::Error::new(kiteconnect::Error::Decode {
            path: "/audit".into(),
            source,
        })
        .context("load data");
        assert_eq!(
            super::format_error(&error),
            "could not decode the response from /audit"
        );
        assert!(!super::format_error(&error).contains("DECODE_SENTINEL"));
    }

    #[test]
    fn only_a_5xx_a_redirect_or_no_readable_answer_leaves_a_write_unknown() {
        use kiteconnect::Error;
        use kiteconnect::error::{ApiError, ErrorKind};
        let api = |kind, status| Error::Api(ApiError::new(kind, "message", status, None));
        let http = |status| Error::Http {
            status,
            path: "/orders/regular".into(),
        };
        let decode = Error::Decode {
            path: "/orders/regular".into(),
            source: <serde_json::Error as serde::de::Error>::custom("not JSON"),
        };
        let cases = [
            (api(ErrorKind::Input, 200), false),
            (api(ErrorKind::Input, 400), false),
            (api(ErrorKind::Token, 403), false),
            (api(ErrorKind::Network, 429), false),
            (http(404), false),
            (
                Error::Blocked {
                    status: 403,
                    ray: None,
                },
                false,
            ),
            (Error::InvalidInput("quantity"), false),
            (api(ErrorKind::Order, 500), true),
            (api(ErrorKind::Data, 502), true),
            (api(ErrorKind::Network, 503), true),
            (http(502), true),
            (http(302), true),
            (http(307), true),
            (decode, true),
            (Error::Transport("connection reset".into()), true),
        ];
        for (error, unknown) in cases {
            assert_eq!(super::write_outcome_unknown(&error), unknown, "{error:?}");
        }
    }

    #[test]
    fn a_shortened_decode_message_keeps_the_unknown_outcome() {
        let error = anyhow::Error::new(kiteconnect::Error::Decode {
            path: "/orders/regular".into(),
            source: <serde_json::Error as serde::de::Error>::custom("DECODE_SENTINEL"),
        })
        .context(super::OutcomeUnknown {
            check: "check `kite orders list` before retrying",
        });
        assert_eq!(
            super::format_error(&error),
            "the write outcome is unknown; check `kite orders list` before retrying: \
             could not decode the response from /orders/regular"
        );
    }
}
