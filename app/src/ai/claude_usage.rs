use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use serde::Deserialize;
use settings::Setting as _;
use warpui::r#async::Timer;
use warpui::{Entity, ModelContext, SingletonEntity};

use crate::workspace::tab_settings::{TabSettings, TabSettingsChangedEvent};

const POLL_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Usage at or above which the tab bar indicator turns yellow.
pub const CLAUDE_USAGE_WARNING_PERCENT: f64 = 75.;
/// Usage at or above which the tab bar indicator turns red.
pub const CLAUDE_USAGE_CRITICAL_PERCENT: f64 = 90.;

/// Same endpoint Claude Code's `/usage` and claude.ai's usage page read. It is undocumented, so
/// every response field is optional and parsing tolerates missing windows.
#[cfg(not(target_family = "wasm"))]
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
#[cfg(not(target_family = "wasm"))]
const OAUTH_BETA_HEADER: &str = "oauth-2025-04-20";
#[cfg(not(target_family = "wasm"))]
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Usage of one rate-limit window, as a percentage of the plan's allowance.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct UsageWindow {
    #[serde(rename = "utilization")]
    pub percent_used: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ClaudeUsage {
    /// The rolling 5-hour session window.
    pub five_hour: Option<UsageWindow>,
    pub seven_day: Option<UsageWindow>,
}

impl ClaudeUsage {
    pub fn highest_percent_used(&self) -> f64 {
        [self.five_hour.as_ref(), self.seven_day.as_ref()]
            .into_iter()
            .flatten()
            .map(|window| window.percent_used)
            .fold(0., f64::max)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClaudeUsageError {
    /// No Claude Code sign-in was found on this machine.
    NotSignedIn,
    /// Claude Code's token has expired; Claude Code refreshes it the next time it runs.
    TokenExpired,
    Request(String),
}

#[cfg(not(target_family = "wasm"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthCredentials {
    access_token: String,
    /// Milliseconds since the Unix epoch.
    expires_at: Option<i64>,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CredentialsFile {
    claude_ai_oauth: Option<OAuthCredentials>,
}

/// Shows how much of the Claude subscription's session and weekly limits is used, using the
/// sign-in Claude Code stores locally. Warp only reads that sign-in and never refreshes it.
pub struct ClaudeUsageModel {
    usage: Option<ClaudeUsage>,
    last_updated: Option<DateTime<Local>>,
    last_error: Option<ClaudeUsageError>,
    refresh_in_flight: bool,
}

impl Entity for ClaudeUsageModel {
    type Event = ();
}

impl SingletonEntity for ClaudeUsageModel {}

impl ClaudeUsageModel {
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        ctx.subscribe_to_model(&TabSettings::handle(ctx), |me, _, event, ctx| {
            if matches!(event, TabSettingsChangedEvent::ShowClaudeUsage { .. })
                && *TabSettings::as_ref(ctx).show_claude_usage.value()
            {
                me.refresh(ctx);
            }
        });
        let mut model = Self {
            usage: None,
            last_updated: None,
            last_error: None,
            refresh_in_flight: false,
        };
        model.refresh(ctx);
        model.schedule_next_poll(ctx);
        model
    }

    pub fn usage(&self) -> Option<&ClaudeUsage> {
        self.usage.as_ref()
    }

    pub fn last_updated(&self) -> Option<DateTime<Local>> {
        self.last_updated
    }

    pub fn last_error(&self) -> Option<&ClaudeUsageError> {
        self.last_error.as_ref()
    }

    pub fn is_refreshing(&self) -> bool {
        self.refresh_in_flight
    }

    /// Whether there is anything worth showing: hidden when Claude Code isn't signed in here.
    pub fn should_show(&self) -> bool {
        self.usage.is_some()
            || !matches!(self.last_error, None | Some(ClaudeUsageError::NotSignedIn))
    }

    pub fn refresh(&mut self, ctx: &mut ModelContext<Self>) {
        if self.refresh_in_flight || !*TabSettings::as_ref(ctx).show_claude_usage.value() {
            return;
        }
        self.refresh_in_flight = true;
        ctx.notify();
        ctx.spawn(fetch_usage(), |me, result, ctx| {
            me.refresh_in_flight = false;
            match result {
                Ok(usage) => {
                    me.usage = Some(usage);
                    me.last_updated = Some(Local::now());
                    me.last_error = None;
                }
                Err(error) => {
                    if let ClaudeUsageError::Request(message) = &error {
                        log::warn!("Failed to fetch Claude usage: {message}");
                    }
                    if error == ClaudeUsageError::NotSignedIn {
                        me.usage = None;
                    }
                    me.last_error = Some(error);
                }
            }
            ctx.notify();
        });
    }

    fn schedule_next_poll(&mut self, ctx: &mut ModelContext<Self>) {
        ctx.spawn(Timer::after(POLL_INTERVAL), |me, _, ctx| {
            me.refresh(ctx);
            me.schedule_next_poll(ctx);
        });
    }
}

#[cfg(not(target_family = "wasm"))]
fn parse_credentials(json: &str) -> Result<OAuthCredentials, ClaudeUsageError> {
    serde_json::from_str::<CredentialsFile>(json)
        .ok()
        .and_then(|file| file.claude_ai_oauth)
        .ok_or(ClaudeUsageError::NotSignedIn)
}

#[cfg(not(target_family = "wasm"))]
fn check_not_expired(
    credentials: OAuthCredentials,
    now: DateTime<Utc>,
) -> Result<String, ClaudeUsageError> {
    match credentials.expires_at {
        Some(expires_at) if expires_at <= now.timestamp_millis() => {
            Err(ClaudeUsageError::TokenExpired)
        }
        Some(_) | None => Ok(credentials.access_token),
    }
}

#[cfg(not(target_family = "wasm"))]
fn parse_usage(json: &str) -> Result<ClaudeUsage, ClaudeUsageError> {
    serde_json::from_str(json)
        .map_err(|e| ClaudeUsageError::Request(format!("unexpected usage response: {e}")))
}

/// Returns the first candidate that holds a Claude account sign-in.
#[cfg(not(target_family = "wasm"))]
fn first_signed_in(
    candidates: impl IntoIterator<Item = String>,
) -> Result<OAuthCredentials, ClaudeUsageError> {
    candidates
        .into_iter()
        .find_map(|json| parse_credentials(&json).ok())
        .ok_or(ClaudeUsageError::NotSignedIn)
}

/// Reads one generic password from the login Keychain, optionally for a specific account.
#[cfg(all(not(target_family = "wasm"), target_os = "macos"))]
async fn read_keychain_item(service: &str, account: Option<&str>) -> Option<String> {
    use command::Stdio;
    use command::r#async::Command;

    let mut args = vec!["find-generic-password", "-s", service, "-w"];
    if let Some(account) = account {
        args.extend(["-a", account]);
    }
    // Going through `security` (which Claude Code itself uses to store the item) avoids a
    // Keychain access prompt for Warp.
    let output = Command::new("/usr/bin/security")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// Reads Claude Code's stored sign-in: the login Keychain on macOS, a JSON file elsewhere.
#[cfg(not(target_family = "wasm"))]
async fn read_credentials() -> Result<OAuthCredentials, ClaudeUsageError> {
    #[cfg(target_os = "macos")]
    {
        const SERVICE: &str = "Claude Code-credentials";
        // Claude Code stores the sign-in under the macOS user's account name. Older versions left
        // items under other accounts (such as one holding only MCP sign-ins), and a lookup without
        // an account returns whichever matching item the Keychain finds first.
        let mut candidates = Vec::new();
        if let Ok(user) = std::env::var("USER") {
            candidates.extend(read_keychain_item(SERVICE, Some(&user)).await);
        }
        candidates.extend(read_keychain_item(SERVICE, None).await);
        first_signed_in(candidates)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(std::path::PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".claude")))
            .ok_or(ClaudeUsageError::NotSignedIn)?;
        let json = async_fs::read_to_string(config_dir.join(".credentials.json"))
            .await
            .map_err(|_| ClaudeUsageError::NotSignedIn)?;
        first_signed_in([json])
    }
}

#[cfg(not(target_family = "wasm"))]
async fn fetch_usage() -> Result<ClaudeUsage, ClaudeUsageError> {
    let credentials = read_credentials().await?;
    let token = check_not_expired(credentials, Utc::now())?;

    let client = http_client::Client::new_external();
    let response = client
        .get(USAGE_URL)
        .bearer_auth(token)
        .header("anthropic-beta", OAUTH_BETA_HEADER)
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| ClaudeUsageError::Request(e.without_url().to_string()))?;
    let status = response.status();
    if status == http_client::StatusCode::UNAUTHORIZED {
        return Err(ClaudeUsageError::TokenExpired);
    }
    if !status.is_success() {
        return Err(ClaudeUsageError::Request(format!("HTTP {status}")));
    }
    let body = response
        .text()
        .await
        .map_err(|e| ClaudeUsageError::Request(e.without_url().to_string()))?;
    parse_usage(&body)
}

#[cfg(target_family = "wasm")]
async fn fetch_usage() -> Result<ClaudeUsage, ClaudeUsageError> {
    Err(ClaudeUsageError::NotSignedIn)
}

/// Short countdown to a window reset, e.g. `2h 13m` or `3d 4h`.
pub fn format_time_until(resets_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let minutes = (resets_at - now).num_minutes().max(0);
    let (days, hours, mins) = (minutes / (24 * 60), minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// Tab bar text, e.g. `5h 42% · 7d 18%`.
pub fn claude_usage_label(usage: Option<&ClaudeUsage>, is_refreshing: bool) -> String {
    let Some(usage) = usage else {
        return if is_refreshing {
            "Claude …"
        } else {
            "Claude –"
        }
        .to_string();
    };
    let windows = [
        ("5h", usage.five_hour.as_ref()),
        ("7d", usage.seven_day.as_ref()),
    ];
    let parts = windows
        .into_iter()
        .filter_map(|(name, window)| {
            window.map(|window| format!("{name} {:.0}%", window.percent_used))
        })
        .collect::<Vec<_>>();
    if parts.is_empty() {
        "Claude –".to_string()
    } else {
        parts.join(" · ")
    }
}

/// Hover text with reset countdowns, freshness and any error.
pub fn claude_usage_tooltip(
    usage: Option<&ClaudeUsage>,
    error: Option<&ClaudeUsageError>,
    last_updated: Option<DateTime<Local>>,
    is_refreshing: bool,
    now: DateTime<Utc>,
) -> String {
    let mut lines = Vec::new();
    if let Some(usage) = usage {
        let windows = [
            ("Session (5h)", usage.five_hour.as_ref()),
            ("Weekly (7d)", usage.seven_day.as_ref()),
        ];
        for (name, window) in windows {
            let Some(window) = window else { continue };
            let mut line = format!("{name}: {:.0}% used", window.percent_used);
            if let Some(resets_at) = window.resets_at {
                line.push_str(&format!(
                    ", resets in {}",
                    format_time_until(resets_at, now)
                ));
            }
            lines.push(line);
        }
    }
    match error {
        Some(ClaudeUsageError::NotSignedIn) => {
            lines.push("Claude Code isn't signed in on this machine.".to_string())
        }
        Some(ClaudeUsageError::TokenExpired) => {
            lines.push("Claude Code's sign-in has expired. Run `claude` to renew it.".to_string())
        }
        Some(ClaudeUsageError::Request(message)) => {
            lines.push(format!("Last refresh failed: {message}"))
        }
        None => {}
    }
    if is_refreshing {
        lines.push("Refreshing…".to_string());
    } else {
        let updated =
            last_updated.map_or("never".to_string(), |time| time.format("%H:%M").to_string());
        lines.push(format!("Updated {updated} · Click to refresh"));
    }
    lines.join("\n")
}

#[cfg(test)]
#[path = "claude_usage_tests.rs"]
mod tests;
