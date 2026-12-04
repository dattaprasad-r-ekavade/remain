use crate::error::Error;
use crate::model::{parse_rfc3339, ProviderId, ProviderReport, Window};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

const USAGE_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";

#[derive(Deserialize)]
struct BillingResponse {
    config: Option<BillingConfig>,
}

#[derive(Deserialize)]
struct BillingConfig {
    #[serde(rename = "creditUsagePercent")]
    credit_usage_percent: Option<f64>,
    #[serde(rename = "currentPeriod")]
    current_period: Option<Period>,
    #[serde(rename = "billingPeriodEnd")]
    billing_period_end: Option<String>,
    #[serde(rename = "isUnifiedBillingUser")]
    is_unified: Option<bool>,
    #[serde(rename = "productUsage")]
    product_usage: Option<Vec<ProductUsage>>,
    #[serde(rename = "onDemandCap")]
    on_demand_cap: Option<Val>,
    #[serde(rename = "onDemandUsed")]
    on_demand_used: Option<Val>,
    #[serde(rename = "prepaidBalance")]
    prepaid_balance: Option<Val>,
}

#[derive(Deserialize)]
struct Period {
    #[serde(rename = "type")]
    kind: Option<String>,
    end: Option<String>,
}

#[derive(Deserialize)]
struct ProductUsage {
    product: Option<String>,
    #[serde(rename = "usagePercent")]
    usage_percent: Option<f64>,
}

#[derive(Deserialize)]
struct Val {
    val: Option<f64>,
}

pub fn auth_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".grok")
        .join("auth.json")
}

fn session_token(raw: &str) -> Result<String, Error> {
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(raw)?;
    for (_k, v) in map {
        let Some(obj) = v.as_object() else { continue };
        if let Some(key) = obj.get("key").and_then(|x| x.as_str()) {
            if !key.is_empty() {
                return Ok(key.to_string());
            }
        }
    }
    Err(Error::Provider(
        ProviderId::Grok,
        "auth.json has no session key — run `grok` and sign in".into(),
    ))
}

pub fn fetch(client: &reqwest::blocking::Client) -> Result<ProviderReport, Error> {
    let path = auth_path();
    if !path.is_file() {
        return Err(Error::MissingAuth(
            ProviderId::Grok,
            path.display().to_string(),
        ));
    }
    let raw = fs::read_to_string(&path)?;
    let token = session_token(&raw)?;

    let resp = client
        .get(USAGE_URL)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json")
        .header("X-XAI-Token-Auth", "xai-grok-cli")
        .header("User-Agent", "remain/0.2")
        .send()?;
    let status = resp.status();
    let body = resp.text()?;
    if !status.is_success() {
        let hint = if status.as_u16() == 401 || status.as_u16() == 403 {
            "token expired — run `grok` and sign in"
        } else {
            body.trim()
        };
        return Err(Error::Http(
            ProviderId::Grok,
            status.as_u16(),
            hint.to_string(),
        ));
    }
    parse_usage(&body)
}

pub fn parse_usage(body: &str) -> Result<ProviderReport, Error> {
    let parsed: BillingResponse = serde_json::from_str(body)?;
    let Some(cfg) = parsed.config else {
        return Err(Error::Provider(
            ProviderId::Grok,
            "billing response has no config".into(),
        ));
    };

    let resets = cfg
        .current_period
        .as_ref()
        .and_then(|p| p.end.as_deref())
        .or(cfg.billing_period_end.as_deref())
        .and_then(parse_rfc3339);

    let weekly_name = match cfg
        .current_period
        .as_ref()
        .and_then(|p| p.kind.as_deref())
        .unwrap_or("")
    {
        s if s.contains("WEEKLY") => "week",
        s if s.contains("MONTHLY") => "month",
        _ => "week",
    };

    let mut windows = Vec::new();
    let weekly_used = match cfg.credit_usage_percent {
        Some(p) => Some(p),
        None if cfg.current_period.is_some() => Some(0.0),
        None => None,
    };
    if let Some(used) = weekly_used {
        windows.push(Window {
            name: weekly_name.into(),
            used_percent: used,
            resets_at: resets,
        });
    }

    for prod in cfg.product_usage.unwrap_or_default() {
        let Some(used) = prod.usage_percent else { continue };
        let raw = prod.product.unwrap_or_default();
        windows.push(Window {
            name: shorten_product(&raw).into(),
            used_percent: used,
            resets_at: resets,
        });
    }

    let cap = cfg.on_demand_cap.as_ref().and_then(|v| v.val).unwrap_or(0.0);
    let used_od = cfg.on_demand_used.as_ref().and_then(|v| v.val).unwrap_or(0.0);
    if cap > 0.0 {
        windows.push(Window {
            name: "on-demand".into(),
            used_percent: (used_od / cap * 100.0).clamp(0.0, 100.0),
            resets_at: resets,
        });
    }

    let mut notes = Vec::new();
    let prepaid = cfg
        .prepaid_balance
        .as_ref()
        .and_then(|v| v.val)
        .unwrap_or(0.0);
    if prepaid > 0.0 {
        notes.push(format!("prepaid {prepaid:.0}"));
    }
    if windows.is_empty() {
        notes.push("no usage windows in billing response".into());
    }

    let plan = if cfg.is_unified == Some(true) {
        Some("unified".into())
    } else {
        None
    };

    let mut report = ProviderReport {
        id: ProviderId::Grok,
        plan,
        windows,
        notes,
    };
    report.sort_windows();
    Ok(report)
}

fn shorten_product(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase().replace('_', "");
    if n.contains("build") {
        "build"
    } else if n.contains("chat") {
        "chat"
    } else if n.contains("api") {
        "api"
    } else {
        "product"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_weekly_unified_pool() {
        let body = r#"{
            "config": {
                "currentPeriod": {
                    "type": "USAGE_PERIOD_TYPE_WEEKLY",
                    "start": "2026-11-26T05:29:54.101422+00:00",
                    "end": "2026-12-03T05:29:54.101422+00:00"
                },
                "creditUsagePercent": 33.0,
                "onDemandCap": {"val": 0},
                "onDemandUsed": {"val": 0},
                "productUsage": [
                    {"product": "GrokBuild", "usagePercent": 19.0},
                    {"product": "GrokChat", "usagePercent": 14.0}
                ],
                "isUnifiedBillingUser": true,
                "prepaidBalance": {"val": 0},
                "billingPeriodStart": "2026-11-26T05:29:54.101422+00:00",
                "billingPeriodEnd": "2026-12-03T05:29:54.101422+00:00"
            }
        }"#;
        let report = parse_usage(body).unwrap();
        assert_eq!(report.plan.as_deref(), Some("unified"));
        assert_eq!(report.windows.len(), 3);
        assert_eq!(report.windows[0].name, "week");
        assert!((report.windows[0].used_percent - 33.0).abs() < 0.01);
        assert_eq!(report.windows[1].name, "build");
        assert_eq!(report.windows[1].used_percent, 19.0);
        assert_eq!(report.windows[2].name, "chat");
        assert_eq!(report.windows[2].used_percent, 14.0);
        assert!(report.windows[0].resets_at.is_some());
        assert!(report.notes.is_empty());
    }

    #[test]
    fn missing_percent_with_period_is_zero() {
        let body = r#"{
            "config": {
                "currentPeriod": {
                    "type": "USAGE_PERIOD_TYPE_WEEKLY",
                    "end": "2026-12-03T05:29:54Z"
                },
                "isUnifiedBillingUser": true
            }
        }"#;
        let report = parse_usage(body).unwrap();
        assert_eq!(report.windows[0].used_percent, 0.0);
    }
}
