use chrono::{DateTime, Local, TimeZone, Utc};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Codex,
    Claude,
    Agy,
    Cursor,
    Grok,
}

impl ProviderId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Agy => "agy",
            Self::Cursor => "cursor",
            Self::Grok => "grok",
        }
    }
}

impl std::fmt::Display for ProviderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Window {
    pub name: String,
    /// Percent already used, 0–100.
    pub used_percent: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

impl Window {
    pub fn left_percent(&self) -> f64 {
        (100.0 - self.used_percent).clamp(0.0, 100.0)
    }

    pub fn resets_local(&self) -> String {
        match self.resets_at {
            None => "—".to_string(),
            Some(utc) => {
                let local: DateTime<Local> = utc.with_timezone(&Local);
                local.format("%a %d %b %H:%M").to_string()
            }
        }
    }

    pub fn hours_until_reset_at(&self, now: DateTime<Utc>) -> Option<f64> {
        let at = self.resets_at?;
        let ms = at.signed_duration_since(now).num_milliseconds();
        Some((ms as f64 / 3_600_000.0).max(0.0))
    }

    pub fn leftover_per_hour_at(&self, now: DateTime<Utc>) -> Option<f64> {
        let hours = self.hours_until_reset_at(now)?;
        let left = self.left_percent();
        if hours < 0.02 {
            return Some(left);
        }
        Some(left / hours)
    }

    pub fn leftover_per_day_at(&self, now: DateTime<Utc>) -> Option<f64> {
        let hours = self.hours_until_reset_at(now)?;
        let left = self.left_percent();
        let days = (hours / 24.0).max(0.02);
        Some(left / days)
    }

    /// 5h windows pace per hour. Week/month (and Cursor/Grok period buckets) pace per day.
    pub fn pace_grain(&self) -> PaceGrain {
        pace_grain(&self.name)
    }

    pub fn pace_label_at(&self, now: DateTime<Utc>) -> Option<String> {
        let hours = self.hours_until_reset_at(now)?;
        let left = self.left_percent();
        if hours < 0.02 {
            return Some("resets now".into());
        }
        if hours < 1.0 {
            let mins = (hours * 60.0).ceil().max(1.0);
            return Some(format!("{left:.0}% in {mins:.0}m"));
        }
        match self.pace_grain() {
            PaceGrain::Hour => Some(format_pace(left / hours, PaceGrain::Hour)),
            PaceGrain::Day => {
                let days = (hours / 24.0).max(0.04);
                Some(format_pace(left / days, PaceGrain::Day))
            }
        }
    }

    pub fn remaining_label_at(&self, now: DateTime<Utc>) -> Option<String> {
        let hours = self.hours_until_reset_at(now)?;
        if hours < 0.02 {
            return Some("now".into());
        }
        if hours < 1.0 {
            let mins = (hours * 60.0).ceil().max(1.0);
            return Some(format!("{mins:.0}m left"));
        }
        if hours < 24.0 {
            Some(format!("{hours:.1}h left"))
        } else {
            Some(format!("{:.1}d left", hours / 24.0))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaceGrain {
    Hour,
    Day,
}

pub fn pace_grain(name: &str) -> PaceGrain {
    let n = name.trim().to_ascii_lowercase();
    if n.contains("week") || n.contains("month") {
        return PaceGrain::Day;
    }
    if n.contains("5h") || n.contains("5-hour") || n.contains("5 hour") || n.contains("five") {
        return PaceGrain::Hour;
    }
    match n.as_str() {
        "total" | "auto" | "api" | "on-demand" | "build" | "chat" | "product" => PaceGrain::Day,
        _ => PaceGrain::Hour,
    }
}

fn format_pace(rate: f64, grain: PaceGrain) -> String {
    match grain {
        PaceGrain::Hour => format!("{rate:.1}%/h"),
        PaceGrain::Day => format!("{rate:.1}%/d"),
    }
}

/// Stable display order: pool (gemini, then 3p), then 5h, week, breakdowns.
pub fn window_sort_key(name: &str) -> (u8, u8) {
    let n = name.trim().to_ascii_lowercase();
    let group = if n.starts_with("3p") { 1 } else { 0 };
    let slot = if n.ends_with("5h") || n == "5h" {
        0
    } else if n.contains("opus") {
        2
    } else if n.contains("week") {
        1
    } else if n.contains("month") {
        2
    } else {
        match n.as_str() {
            "total" => 0,
            "auto" => 1,
            "api" => 2,
            "build" => 2,
            "chat" => 3,
            "on-demand" => 9,
            _ => 5,
        }
    };
    (group, slot)
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderReport {
    pub id: ProviderId,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub notes: Vec<String>,
}

impl ProviderReport {
    pub fn sort_windows(&mut self) {
        self.windows.sort_by_key(|w| window_sort_key(&w.name));
    }
}

pub fn unix_seconds(secs: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_opt(secs, 0).single()
}

pub fn parse_rfc3339(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn at(name: &str, hours_from_now: f64, used: f64) -> (Window, DateTime<Utc>) {
        let now = Utc.with_ymd_and_hms(2026, 11, 30, 17, 0, 0).unwrap();
        let ms = (hours_from_now * 3_600_000.0).round() as i64;
        let w = Window {
            name: name.into(),
            used_percent: used,
            resets_at: Some(now + Duration::milliseconds(ms)),
        };
        (w, now)
    }

    #[test]
    fn leftover_per_hour_spreads_evenly() {
        let (w, now) = at("5h", 3.5, 13.0);
        let rate = w.leftover_per_hour_at(now).unwrap();
        assert!((rate - (87.0 / 3.5)).abs() < 0.01);
        assert_eq!(w.pace_label_at(now).as_deref(), Some("24.9%/h"));
        assert_eq!(w.remaining_label_at(now).as_deref(), Some("3.5h left"));
    }

    #[test]
    fn weekly_pace_is_percent_per_day() {
        let (w, now) = at("week", 24.0 * 6.0, 9.0);
        assert_eq!(w.pace_grain(), PaceGrain::Day);
        assert_eq!(w.pace_label_at(now).as_deref(), Some("15.2%/d"));
        assert_eq!(w.remaining_label_at(now).as_deref(), Some("6.0d left"));
        let rate = w.leftover_per_day_at(now).unwrap();
        assert!((rate - (91.0 / 6.0)).abs() < 0.01);
    }

    #[test]
    fn monthly_pace_is_percent_per_day() {
        let (w, now) = at("month", 24.0 * 20.0, 40.0);
        assert_eq!(w.pace_label_at(now).as_deref(), Some("3.0%/d"));
    }

    #[test]
    fn window_order_is_5h_then_week_then_3p() {
        let names = ["gemini week", "3p week", "gemini 5h", "3p 5h"];
        let mut keys: Vec<_> = names.iter().copied().collect();
        keys.sort_by_key(|n| window_sort_key(n));
        assert_eq!(keys, ["gemini 5h", "gemini week", "3p 5h", "3p week"]);
    }

    #[test]
    fn under_one_hour_shows_minutes() {
        let (w, now) = at("5h", 0.4, 20.0);
        assert_eq!(w.pace_label_at(now).as_deref(), Some("80% in 24m"));
        assert_eq!(w.remaining_label_at(now).as_deref(), Some("24m left"));
    }

    #[test]
    fn missing_reset_has_no_pace() {
        let w = Window {
            name: "x".into(),
            used_percent: 10.0,
            resets_at: None,
        };
        let now = Utc.with_ymd_and_hms(2026, 11, 30, 17, 0, 0).unwrap();
        assert!(w.leftover_per_hour_at(now).is_none());
        assert!(w.pace_label_at(now).is_none());
    }
}
