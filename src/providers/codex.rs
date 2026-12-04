use crate::error::Error;
use crate::model::{unix_seconds, ProviderId, ProviderReport, Window};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

#[derive(Deserialize)]
struct AuthFile {
    tokens: Option<Tokens>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    account_id: Option<String>,
}

#[derive(Deserialize)]
struct UsageResponse {
    plan_type: Option<String>,
    rate_limit: Option<RateLimit>,
    credits: Option<Credits>,
}

#[derive(Deserialize)]
struct RateLimit {
    limit_reached: Option<bool>,
    primary_window: Option<RateWindow>,
    secondary_window: Option<RateWindow>,
}

#[derive(Deserialize)]
struct RateWindow {
    used_percent: Option<f64>,
    limit_window_seconds: Option<i64>,
    reset_at: Option<i64>,
}

#[derive(Deserialize)]
struct Credits {
    has_credits: Option<bool>,
    balance: Option<serde_json::Value>,
}

pub fn auth_path() -> PathBuf {
    if let Ok(home) = std::env::var("CODEX_HOME") {
        return PathBuf::from(home).join("auth.json");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".codex")
        .join("auth.json")
}

pub fn fetch(client: &reqwest::blocking::Client) -> Result<ProviderReport, Error> {
    let path = auth_path();
    if !path.is_file() {
        return Err(Error::MissingAuth(
            ProviderId::Codex,
            path.display().to_string(),
        ));
    }
    let raw = fs::read_to_string(&path)?;
    let auth: AuthFile = serde_json::from_str(&raw)?;
    let tokens = auth.tokens.ok_or_else(|| {
        Error::Provider(ProviderId::Codex, "auth.json has no tokens (API-key login has no plan windows)".into())
    })?;

    let mut req = client
        .get(USAGE_URL)
        .header("Authorization", format!("Bearer {}", tokens.access_token))
        .header("Accept", "application/json")
        .header("OpenAI-Beta", "codex-1")
        .header("User-Agent", "remain/0.1");
    if let Some(id) = tokens.account_id.as_deref() {
        if !id.is_empty() {
            req = req.header("ChatGPT-Account-Id", id);
        }
    }

    let resp = req.send()?;
    let status = resp.status();
    let body = resp.text()?;
    if !status.is_success() {
        let hint = if status.as_u16() == 401 {
            "token expired — run `codex login`"
        } else {
            body.trim()
        };
        return Err(Error::Http(ProviderId::Codex, status.as_u16(), hint.to_string()));
    }
    parse_usage(&body)
}

pub fn parse_usage(body: &str) -> Result<ProviderReport, Error> {
    let usage: UsageResponse = serde_json::from_str(body)?;
    let mut windows = Vec::new();
    let mut notes = Vec::new();
    if let Some(rl) = usage.rate_limit {
        if let Some(w) = rl.primary_window {
            windows.push(window_from("5h", &w));
        }
        if let Some(w) = rl.secondary_window {
            windows.push(window_from("week", &w));
        }
        if rl.limit_reached == Some(true) {
            notes.push("limit reached".into());
        }
    }
    if let Some(c) = usage.credits {
        if c.has_credits == Some(true) {
            let bal = c
                .balance
                .map(|v| match v {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                })
                .unwrap_or_else(|| "?".into());
            notes.push(format!("credits {bal}"));
        }
    }
    if windows.is_empty() {
        notes.push("no rate-limit windows in response".into());
    }
    let mut report = ProviderReport {
        id: ProviderId::Codex,
        plan: usage.plan_type,
        windows,
        notes,
    };
    report.sort_windows();
    Ok(report)
}

fn window_from(fallback: &str, w: &RateWindow) -> Window {
    let used = w.used_percent.unwrap_or(0.0);
    let name = match w.limit_window_seconds {
        Some(18000) => "5h".to_string(),
        Some(604800) => "week".to_string(),
        Some(secs) => format!("{secs}s"),
        None => fallback.to_string(),
    };
    Window {
        name,
        used_percent: used,
        resets_at: w.reset_at.and_then(unix_seconds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plus_windows() {
        let body = r#"{
            "plan_type": "plus",
            "rate_limit": {
                "limit_reached": false,
                "primary_window": {
                    "used_percent": 8,
                    "limit_window_seconds": 18000,
                    "reset_at": 1796052378
                },
                "secondary_window": {
                    "used_percent": 8,
                    "limit_window_seconds": 604800,
                    "reset_at": 1796571345
                }
            },
            "credits": { "has_credits": false, "balance": "0" }
        }"#;
        let report = parse_usage(body).unwrap();
        assert_eq!(report.plan.as_deref(), Some("plus"));
        assert_eq!(report.windows.len(), 2);
        assert_eq!(report.windows[0].name, "5h");
        assert_eq!(report.windows[0].used_percent, 8.0);
        assert_eq!(report.windows[1].name, "week");
        assert!(report.notes.is_empty());
    }
}
