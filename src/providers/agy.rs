use crate::error::Error;
use crate::model::{parse_rfc3339, ProviderId, ProviderReport, Window};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Deserialize)]
struct AgyEnvelope {
    command: Option<AgyCommand>,
}

#[derive(Deserialize)]
struct AgyCommand {
    data: Option<AgyData>,
}

#[derive(Deserialize)]
struct AgyData {
    groups: Option<Vec<AgyGroup>>,
}

#[derive(Deserialize)]
struct AgyGroup {
    name: Option<String>,
    buckets: Option<Vec<AgyBucket>>,
}

#[derive(Deserialize)]
struct AgyBucket {
    name: Option<String>,
    remaining_fraction: Option<f64>,
    reset_time: Option<String>,
}

pub fn agy_bin() -> PathBuf {
    if let Ok(p) = std::env::var("AGY") {
        return PathBuf::from(p);
    }
    if let Some(local) = dirs::data_local_dir() {
        let candidate = local.join("agy").join("bin").join("agy.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("agy")
}

pub fn fetch() -> Result<ProviderReport, Error> {
    let bin = agy_bin();
    if bin != PathBuf::from("agy") && !bin.is_file() {
        return Err(Error::Provider(
            ProviderId::Agy,
            format!("agy not found at {}", bin.display()),
        ));
    }
    let output = run_hidden(&bin)?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        let msg = if err.trim().is_empty() {
            out.trim().to_string()
        } else {
            err.trim().to_string()
        };
        return Err(Error::Provider(
            ProviderId::Agy,
            format!("agy exited {}: {msg}", output.status),
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    parse_usage(&stdout)
}

fn run_hidden(bin: &Path) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new(bin);
    cmd.args([
        "-p",
        "/usage",
        "--output-format",
        "json",
        "--print-timeout",
        "45s",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: agy.exe is a console binary; remain-gui has no
        // console, so a default spawn flashes a black terminal.
        cmd.creation_flags(0x0800_0000);
    }
    cmd.output()
}

pub fn parse_usage(body: &str) -> Result<ProviderReport, Error> {
    let env: AgyEnvelope = serde_json::from_str(body)?;
    let groups = env
        .command
        .and_then(|c| c.data)
        .and_then(|d| d.groups)
        .unwrap_or_default();
    let mut windows = Vec::new();
    for group in groups {
        let gname = group.name.unwrap_or_else(|| "agy".into());
        let short = shorten_group(&gname);
        for bucket in group.buckets.unwrap_or_default() {
            let remaining = bucket.remaining_fraction.unwrap_or(0.0);
            let used = ((1.0 - remaining) * 100.0).clamp(0.0, 100.0);
            let bname = bucket.name.unwrap_or_default();
            let window_name = format!("{short} {}", shorten_bucket(&bname));
            windows.push(Window {
                name: window_name,
                used_percent: used,
                resets_at: bucket.reset_time.as_deref().and_then(parse_rfc3339),
            });
        }
    }
    let mut report = ProviderReport {
        id: ProviderId::Agy,
        plan: None,
        windows,
        notes: Vec::new(),
    };
    report.sort_windows();
    Ok(report)
}

fn shorten_group(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("claude") || n.contains("gpt") || n.contains("3p") {
        "3p"
    } else {
        "gemini"
    }
}

fn shorten_bucket(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("five") || n.contains("5-hour") || n.contains("5 hour") {
        "5h"
    } else if n.contains("week") {
        "week"
    } else {
        "limit"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_groups() {
        let body = r#"{
            "command": {
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                { "name": "Weekly Limit Remaining", "remaining_fraction": 0.78, "reset_time": "2026-12-03T09:54:54Z" },
                                { "name": "Five Hour Limit Remaining", "remaining_fraction": 0.69, "reset_time": "2026-11-30T11:28:20Z" }
                            ]
                        },
                        {
                            "name": "Claude and GPT models",
                            "buckets": [
                                { "name": "Weekly Limit Remaining", "remaining_fraction": 1.0, "reset_time": "2026-12-07T07:15:56Z" }
                            ]
                        }
                    ]
                }
            }
        }"#;
        let report = parse_usage(body).unwrap();
        assert_eq!(report.windows.len(), 3);
        assert_eq!(report.windows[0].name, "gemini 5h");
        assert_eq!(report.windows[1].name, "gemini week");
        assert!((report.windows[1].used_percent - 22.0).abs() < 0.2);
        assert_eq!(report.windows[2].name, "3p week");
        assert_eq!(report.windows[2].used_percent, 0.0);
    }
}
