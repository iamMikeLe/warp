use chrono::{Duration, TimeZone};

use super::*;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 7, 12, 0, 0).unwrap()
}

fn window(percent_used: f64, resets_in: Option<Duration>) -> UsageWindow {
    UsageWindow {
        percent_used,
        resets_at: resets_in.map(|duration| now() + duration),
    }
}

#[test]
fn parses_usage_response_and_ignores_unknown_windows() {
    let usage = parse_usage(
        r#"{
            "five_hour": {"utilization": 42.0, "resets_at": "2026-12-07T14:13:00+00:00"},
            "seven_day": {"utilization": 18.5, "resets_at": null},
            "seven_day_opus": {"utilization": 3.0, "resets_at": null},
            "extra_usage": null
        }"#,
    )
    .unwrap();

    assert_eq!(
        usage.five_hour,
        Some(window(42., Some(Duration::minutes(133))))
    );
    assert_eq!(usage.seven_day, Some(window(18.5, None)));
}

#[test]
fn parses_usage_response_with_missing_windows() {
    let usage = parse_usage(r#"{"five_hour": null}"#).unwrap();
    assert_eq!(usage, ClaudeUsage::default());
}

#[test]
fn rejects_malformed_usage_response() {
    assert!(matches!(
        parse_usage("<html>"),
        Err(ClaudeUsageError::Request(_))
    ));
}

#[test]
fn reads_access_token_from_credentials() {
    let credentials = parse_credentials(
        r#"{"claudeAiOauth": {"accessToken": "token", "refreshToken": "r", "expiresAt": 1}}"#,
    )
    .unwrap();
    assert_eq!(credentials.access_token, "token");
    assert_eq!(credentials.expires_at, Some(1));
}

#[test]
fn treats_missing_or_unparseable_credentials_as_signed_out() {
    assert!(matches!(
        parse_credentials(r#"{"other": {}}"#),
        Err(ClaudeUsageError::NotSignedIn)
    ));
    assert!(matches!(
        parse_credentials("not json"),
        Err(ClaudeUsageError::NotSignedIn)
    ));
}

#[test]
fn skips_credentials_without_an_account_sign_in() {
    let credentials = first_signed_in([
        r#"{"mcpOAuth": {}}"#.to_string(),
        r#"{"claudeAiOauth": {"accessToken": "token"}, "mcpOAuth": {}}"#.to_string(),
    ])
    .unwrap();
    assert_eq!(credentials.access_token, "token");

    assert!(matches!(
        first_signed_in([r#"{"mcpOAuth": {}}"#.to_string()]),
        Err(ClaudeUsageError::NotSignedIn)
    ));
}

#[test]
fn expired_token_is_rejected() {
    let credentials = |expires_at| OAuthCredentials {
        access_token: "token".to_string(),
        expires_at,
    };
    let now_ms = now().timestamp_millis();

    assert_eq!(
        check_not_expired(credentials(Some(now_ms)), now()),
        Err(ClaudeUsageError::TokenExpired)
    );
    assert_eq!(
        check_not_expired(credentials(Some(now_ms + 1)), now()),
        Ok("token".to_string())
    );
    assert_eq!(
        check_not_expired(credentials(None), now()),
        Ok("token".to_string())
    );
}

#[test]
fn formats_time_until_reset() {
    let at = |duration| now() + duration;
    assert_eq!(format_time_until(at(Duration::minutes(7)), now()), "7m");
    assert_eq!(
        format_time_until(at(Duration::minutes(133)), now()),
        "2h 13m"
    );
    assert_eq!(format_time_until(at(Duration::hours(76)), now()), "3d 4h");
    assert_eq!(format_time_until(at(Duration::minutes(-5)), now()), "0m");
}

#[test]
fn label_shows_both_windows() {
    let usage = ClaudeUsage {
        five_hour: Some(window(42.4, None)),
        seven_day: Some(window(18.6, None)),
    };
    assert_eq!(claude_usage_label(Some(&usage), false), "5h 42% · 7d 19%");
    assert_eq!(usage.highest_percent_used(), 42.4);
}

#[test]
fn label_without_data() {
    assert_eq!(claude_usage_label(None, true), "Claude …");
    assert_eq!(claude_usage_label(None, false), "Claude –");
    assert_eq!(
        claude_usage_label(Some(&ClaudeUsage::default()), false),
        "Claude –"
    );
}

#[test]
fn tooltip_lists_resets_and_errors() {
    let usage = ClaudeUsage {
        five_hour: Some(window(42., Some(Duration::minutes(133)))),
        seven_day: Some(window(18., None)),
    };
    let tooltip = claude_usage_tooltip(
        Some(&usage),
        Some(&ClaudeUsageError::TokenExpired),
        None,
        false,
        now(),
    );
    assert_eq!(
        tooltip,
        "Session (5h): 42% used, resets in 2h 13m\n\
         Weekly (7d): 18% used\n\
         Claude Code's sign-in has expired. Run `claude` to renew it.\n\
         Updated never · Click to refresh"
    );
}

#[test]
fn tooltip_while_refreshing() {
    assert_eq!(
        claude_usage_tooltip(None, None, None, true, now()),
        "Refreshing…"
    );
}
