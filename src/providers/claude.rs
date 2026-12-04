use crate::error::Error;
use crate::model::{parse_rfc3339, ProviderId, ProviderReport, Window};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

#[derive(Deserialize)]
struct CredFile {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<Oauth>,
}

#[derive(Deserialize)]
struct Oauth {
    #[serde(rename = "accessToken")]
    access_token: Option<String>,
    #[serde(rename = "subscriptionType")]
    subscription_type: Option<String>,
}

#[derive(Deserialize)]
struct UsageResponse {
    five_hour: Option<ClaudeWindow>,
    seven_day: Option<ClaudeWindow>,
    seven_day_opus: Option<ClaudeWindow>,
    extra_usage: Option<ExtraUsage>,
    limits: Option<Vec<LimitRow>>,
    seven_day_breakdown: Option<Breakdown>,
}

#[derive(Deserialize)]
struct ClaudeWindow {
    utilization: Option<f64>,
    resets_at: Option<String>,
    locked_reason: Option<String>,
}

#[derive(Deserialize)]
struct LimitRow {
    kind: Option<String>,
    percent: Option<f64>,
    severity: Option<String>,
    is_active: Option<bool>,
}

#[derive(Deserialize)]
struct Breakdown {
    rows: Option<Vec<BreakdownRow>>,
}

#[derive(Deserialize)]
struct BreakdownRow {
    key: Option<String>,
    display_name: Option<String>,
    percent: Option<f64>,
    percent_of_limit: Option<f64>,
}

#[derive(Deserialize)]
struct ExtraUsage {
    is_enabled: Option<bool>,
    utilization: Option<f64>,
}

pub fn cred_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
        .join(".credentials.json")
}

pub fn fetch(client: &reqwest::blocking::Client) -> Result<ProviderReport, Error> {
    let path = cred_path();
    if !path.is_file() {
        return Err(Error::MissingAuth(
            ProviderId::Claude,
            path.display().to_string(),
        ));
    }
    let raw = fs::read_to_string(&path)?;
    let cred: CredFile = serde_json::from_str(&raw)?;
    let oauth = cred.oauth.ok_or_else(|| {
        Error::Provider(ProviderId::Claude, "no claudeAiOauth in credentials".into())
    })?;
    let token = oauth.access_token.ok_or_else(|| {
        Error::Provider(ProviderId::Claude, "credentials have no accessToken".into())
    })?;
    let plan = oauth.subscription_type;

    let (status, body) = get_usage(client, &token)?;
    if !status.is_success() {
        let code = status.as_u16();
        let hint = if code == 401 {
            "token expired — open Claude Code and sign in".to_string()
        } else if code == 429 {
            "usage API busy".to_string()
        } else {
            body.trim().to_string()
        };
        return Err(Error::Http(ProviderId::Claude, code, hint));
    }
    parse_usage(&body, plan)
}

fn get_usage(
    client: &reqwest::blocking::Client,
    token: &str,
) -> Result<(reqwest::StatusCode, String), Error> {
    let mut delay_ms = 700;
    loop {
        let resp = client
            .get(USAGE_URL)
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json")
            .header("User-Agent", "remain/0.3")
            .header("anthropic-beta", "oauth-2025-04-20")
            .send()?;
        let status = resp.status();
        let body = resp.text()?;
        if status.as_u16() != 429 || delay_ms > 2100 {
            return Ok((status, body));
        }
        thread::sleep(Duration::from_millis(delay_ms));
        delay_ms *= 2;
    }
}

pub fn parse_usage(body: &str, plan: Option<String>) -> Result<ProviderReport, Error> {
    let usage: UsageResponse = serde_json::from_str(body)?;
    let mut windows = Vec::new();
    let mut notes = Vec::new();
    push_window(&mut windows, &mut notes, "5h", usage.five_hour.as_ref());
    push_window(&mut windows, &mut notes, "week", usage.seven_day.as_ref());
    push_window(
        &mut windows,
        &mut notes,
        "opus week",
        usage.seven_day_opus.as_ref(),
    );
    if let Some(extra) = usage.extra_usage {
        if extra.is_enabled == Some(true) {
            if let Some(u) = extra.utilization {
                notes.push(format!("extra usage {u:.0}%"));
            } else {
                notes.push("extra usage on".into());
            }
        }
    }
    if let Some(limits) = usage.limits {
        for lim in limits {
            if lim.is_active != Some(true) {
                continue;
            }
            if lim.severity.as_deref() != Some("critical") {
                continue;
            }
            let kind = match lim.kind.as_deref() {
                Some("weekly_all") | Some("weekly") => "week",
                Some("session") => "5h",
                Some(other) => other,
                None => "limit",
            };
            let pct = lim.percent.unwrap_or(0.0);
            notes.push(format!("{kind} cap {pct:.0}%"));
        }
    }
    if let Some(bd) = usage.seven_day_breakdown {
        let bits: Vec<String> = bd
            .rows
            .unwrap_or_default()
            .into_iter()
            .filter_map(format_breakdown_row)
            .collect();
        if !bits.is_empty() {
            notes.push(bits.join(" · "));
        }
    }
    let mut report = ProviderReport {
        id: ProviderId::Claude,
        plan,
        windows,
        notes,
    };
    report.sort_windows();
    Ok(report)
}

fn format_breakdown_row(row: BreakdownRow) -> Option<String> {
    let pct = row.percent_of_limit.or(row.percent)?;
    if pct <= 0.0 {
        return None;
    }
    let name = match row.key.as_deref() {
        Some("claude_code") => "code",
        Some("chat") => "chats",
        Some("cowork") => "cowork",
        Some("other") => "other",
        _ => row.display_name.as_deref()?,
    };
    Some(format!("{name} {pct:.0}%"))
}

fn push_window(
    out: &mut Vec<Window>,
    notes: &mut Vec<String>,
    name: &str,
    w: Option<&ClaudeWindow>,
) {
    let Some(w) = w else { return };
    if let Some(reason) = w.locked_reason.as_deref() {
        if !reason.is_empty() {
            notes.push(format!("{name} {reason}"));
        }
    }
    let Some(used) = w.utilization else { return };
    let resets_at = w.resets_at.as_deref().and_then(parse_rfc3339);
    // Inactive session window: 0% used and no reset looks like 100% leftover.
    if used <= 0.0 && resets_at.is_none() {
        return;
    }
    out.push(Window {
        name: name.to_string(),
        used_percent: used,
        resets_at,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_five_hour_and_week() {
        let body = r#"{
            "five_hour": { "utilization": 10.0, "resets_at": "2026-11-30T14:40:00.191765+00:00" },
            "seven_day": { "utilization": 48.0, "resets_at": "2026-12-04T11:00:00.191786+00:00" },
            "seven_day_opus": null,
            "extra_usage": { "is_enabled": false }
        }"#;
        let report = parse_usage(body, Some("pro".into())).unwrap();
        assert_eq!(report.plan.as_deref(), Some("pro"));
        assert_eq!(report.windows[0].name, "5h");
        assert_eq!(report.windows[0].used_percent, 10.0);
        assert_eq!(report.windows[1].used_percent, 48.0);
        assert!(report.windows[0].resets_at.is_some());
    }

    #[test]
    fn skips_idle_five_hour_and_notes_weekly_cap() {
        let body = r#"{
            "five_hour": { "utilization": 0.0, "resets_at": null, "locked_reason": null },
            "seven_day": { "utilization": 96.0, "resets_at": "2026-12-04T11:00:00+00:00" },
            "limits": [
                { "kind": "session", "percent": 0, "severity": "normal", "is_active": false },
                { "kind": "weekly_all", "percent": 96, "severity": "critical", "is_active": true }
            ],
            "seven_day_breakdown": {
                "rows": [
                    { "key": "claude_code", "percent_of_limit": 77 },
                    { "key": "cowork", "percent_of_limit": 19 },
                    { "key": "chat", "percent_of_limit": 0 }
                ]
            },
            "extra_usage": { "is_enabled": false }
        }"#;
        let report = parse_usage(body, Some("pro".into())).unwrap();
        assert_eq!(report.windows.len(), 1);
        assert_eq!(report.windows[0].name, "week");
        assert_eq!(report.windows[0].used_percent, 96.0);
        assert!(report.notes.iter().any(|n| n.contains("week cap 96%")));
        assert!(report.notes.iter().any(|n| n.contains("code 77%")));
        assert!(report.notes.iter().any(|n| n.contains("cowork 19%")));
    }
}
