use crate::error::Error;
use crate::model::{parse_rfc3339, ProviderId, ProviderReport, Window};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

const USAGE_URL: &str = "https://api2.cursor.sh/auth/usage-summary";
const SAFE_PREFIX: &str = "cursor-safe-storage:v1:";

#[derive(Deserialize)]
struct UsageSummary {
    #[serde(rename = "billingCycleEnd")]
    billing_cycle_end: Option<String>,
    #[serde(rename = "membershipType")]
    membership_type: Option<String>,
    #[serde(rename = "isUnlimited")]
    is_unlimited: Option<bool>,
    #[serde(rename = "individualUsage")]
    individual_usage: Option<IndividualUsage>,
}

#[derive(Deserialize)]
struct IndividualUsage {
    plan: Option<PlanUsage>,
    #[serde(rename = "onDemand")]
    on_demand: Option<OnDemand>,
}

#[derive(Deserialize)]
struct PlanUsage {
    #[serde(rename = "totalPercentUsed")]
    total_percent_used: Option<f64>,
    #[serde(rename = "autoPercentUsed")]
    auto_percent_used: Option<f64>,
    #[serde(rename = "apiPercentUsed")]
    api_percent_used: Option<f64>,
}

#[derive(Deserialize)]
struct OnDemand {
    enabled: Option<bool>,
    used: Option<f64>,
    limit: Option<f64>,
}

#[derive(Deserialize)]
struct LocalState {
    os_crypt: Option<OsCrypt>,
}

#[derive(Deserialize)]
struct OsCrypt {
    encrypted_key: Option<String>,
}

pub fn user_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Cursor")
}

pub fn db_path() -> PathBuf {
    user_data_dir()
        .join("User")
        .join("globalStorage")
        .join("state.vscdb")
}

pub fn local_state_path() -> PathBuf {
    user_data_dir().join("Local State")
}

pub fn fetch(client: &reqwest::blocking::Client) -> Result<ProviderReport, Error> {
    let db = db_path();
    if !db.is_file() {
        return Err(Error::MissingAuth(
            ProviderId::Cursor,
            db.display().to_string(),
        ));
    }
    let stored = read_sqlite_item(&db, "cursorAuth/accessToken")?.ok_or_else(|| {
        Error::Provider(
            ProviderId::Cursor,
            "no cursorAuth/accessToken — open Cursor and sign in".into(),
        )
    })?;
    let membership = read_sqlite_item(&db, "cursorAuth/stripeMembershipType")?;
    let token = unwrap_token(&stored, &local_state_path())?;

    let resp = client
        .get(USAGE_URL)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json")
        .header("User-Agent", "remain/0.2")
        .send()?;
    let status = resp.status();
    let body = resp.text()?;
    if !status.is_success() {
        let hint = if status.as_u16() == 401 || status.as_u16() == 403 {
            "token expired — open Cursor and sign in"
        } else {
            body.trim()
        };
        return Err(Error::Http(
            ProviderId::Cursor,
            status.as_u16(),
            hint.to_string(),
        ));
    }
    parse_usage(&body, membership)
}

pub fn parse_usage(body: &str, membership: Option<String>) -> Result<ProviderReport, Error> {
    let summary: UsageSummary = serde_json::from_str(body)?;
    let resets = summary
        .billing_cycle_end
        .as_deref()
        .and_then(parse_rfc3339);
    let mut windows = Vec::new();
    if let Some(plan) = summary.individual_usage.as_ref().and_then(|u| u.plan.as_ref()) {
        push_pct(&mut windows, "total", plan.total_percent_used, resets);
        push_pct(&mut windows, "auto", plan.auto_percent_used, resets);
        push_pct(&mut windows, "api", plan.api_percent_used, resets);
    }
    if let Some(od) = summary
        .individual_usage
        .as_ref()
        .and_then(|u| u.on_demand.as_ref())
    {
        if od.enabled == Some(true) {
            if let (Some(used), Some(limit)) = (od.used, od.limit) {
                if limit > 0.0 {
                    windows.push(Window {
                        name: "on-demand".into(),
                        used_percent: (used / limit * 100.0).clamp(0.0, 100.0),
                        resets_at: resets,
                    });
                }
            }
        }
    }

    let mut notes = Vec::new();
    if summary.is_unlimited == Some(true) {
        notes.push("unlimited".into());
    }
    if windows.is_empty() {
        notes.push("no usage windows in summary".into());
    }

    let mut report = ProviderReport {
        id: ProviderId::Cursor,
        plan: summary.membership_type.or(membership),
        windows,
        notes,
    };
    report.sort_windows();
    Ok(report)
}

fn push_pct(
    out: &mut Vec<Window>,
    name: &str,
    used: Option<f64>,
    resets: Option<chrono::DateTime<chrono::Utc>>,
) {
    let Some(used) = used else { return };
    out.push(Window {
        name: name.into(),
        used_percent: used,
        resets_at: resets,
    });
}

fn read_sqlite_item(path: &Path, key: &str) -> Result<Option<String>, Error> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let uri = format!("file:{}?mode=ro", path.to_string_lossy().replace('\\', "/"));
    let conn = Connection::open_with_flags(&uri, flags).map_err(|e| {
        Error::Provider(
            ProviderId::Cursor,
            format!("cannot open {}: {e}", path.display()),
        )
    })?;
    let mut stmt = conn
        .prepare("SELECT value FROM ItemTable WHERE key = ?1 LIMIT 1")
        .map_err(|e| Error::Provider(ProviderId::Cursor, e.to_string()))?;
    let mut rows = stmt
        .query([key])
        .map_err(|e| Error::Provider(ProviderId::Cursor, e.to_string()))?;
    let Some(row) = rows
        .next()
        .map_err(|e| Error::Provider(ProviderId::Cursor, e.to_string()))?
    else {
        return Ok(None);
    };
    if let Ok(s) = row.get::<_, String>(0) {
        let t = s.trim();
        return Ok(if t.is_empty() { None } else { Some(t.to_string()) });
    }
    if let Ok(b) = row.get::<_, Vec<u8>>(0) {
        let s = String::from_utf8_lossy(&b).trim().to_string();
        return Ok(if s.is_empty() { None } else { Some(s) });
    }
    Ok(None)
}

fn unwrap_token(stored: &str, local_state: &Path) -> Result<String, Error> {
    let stored = stored.trim();
    if stored.is_empty() {
        return Err(Error::Provider(
            ProviderId::Cursor,
            "empty access token".into(),
        ));
    }
    if !stored.starts_with(SAFE_PREFIX) {
        return Ok(stored.to_string());
    }
    decrypt_safe_storage(stored, local_state)
}

fn decrypt_safe_storage(stored: &str, local_state: &Path) -> Result<String, Error> {
    #[cfg(not(windows))]
    {
        let _ = local_state;
        let _ = stored;
        return Err(Error::Provider(
            ProviderId::Cursor,
            "encrypted Cursor token — remain decrypts it on Windows only".into(),
        ));
    }
    #[cfg(windows)]
    {
        if !local_state.is_file() {
            return Err(Error::Provider(
                ProviderId::Cursor,
                format!(
                    "Cursor Local State missing at {} — open Cursor and sign in",
                    local_state.display()
                ),
            ));
        }
        let raw = fs::read_to_string(local_state)?;
        let ls: LocalState = serde_json::from_str(&raw)?;
        let ek_b64 = ls
            .os_crypt
            .and_then(|o| o.encrypted_key)
            .ok_or_else(|| {
                Error::Provider(ProviderId::Cursor, "Local State has no os_crypt.encrypted_key".into())
            })?;
        let ek = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, ek_b64.as_bytes())
            .map_err(|e| Error::Provider(ProviderId::Cursor, format!("encrypted_key base64: {e}")))?;
        if ek.len() < 5 || &ek[..5] != b"DPAPI" {
            return Err(Error::Provider(
                ProviderId::Cursor,
                "encrypted_key is not DPAPI-wrapped".into(),
            ));
        }
        let master = dpapi_unprotect(&ek[5..])?;
        if master.len() != 32 {
            return Err(Error::Provider(
                ProviderId::Cursor,
                format!("unexpected OSCrypt key length {}", master.len()),
            ));
        }
        let blob = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            stored[SAFE_PREFIX.len()..].as_bytes(),
        )
        .map_err(|e| Error::Provider(ProviderId::Cursor, format!("token blob base64: {e}")))?;
        if blob.len() < 3 + 12 + 16 || &blob[..3] != b"v10" {
            return Err(Error::Provider(
                ProviderId::Cursor,
                "token blob is not Chromium v10".into(),
            ));
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&master));
        let nonce = Nonce::from_slice(&blob[3..15]);
        let plain = cipher.decrypt(nonce, &blob[15..]).map_err(|_| {
            Error::Provider(
                ProviderId::Cursor,
                "could not decrypt Cursor session — open Cursor and sign in".into(),
            )
        })?;
        let token = String::from_utf8(plain)
            .map_err(|_| {
                Error::Provider(ProviderId::Cursor, "decrypted token is not utf-8".into())
            })?
            .trim()
            .to_string();
        if token.is_empty() {
            return Err(Error::Provider(
                ProviderId::Cursor,
                "decrypted token is empty".into(),
            ));
        }
        Ok(token)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, Error> {
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};

    let mut input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &mut input,
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(Error::Provider(
            ProviderId::Cursor,
            "CryptUnprotectData failed".into(),
        ));
    }
    let slice = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) };
    let vec = slice.to_vec();
    unsafe {
        LocalFree(output.pbData as _);
    }
    Ok(vec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pro_spend_pool() {
        let body = r#"{
            "billingCycleStart": "2026-11-01T04:44:35.000Z",
            "billingCycleEnd": "2026-12-01T04:44:35.000Z",
            "membershipType": "pro",
            "limitType": "user",
            "isUnlimited": false,
            "individualUsage": {
                "plan": {
                    "enabled": true,
                    "used": 2000,
                    "limit": 2000,
                    "remaining": 0,
                    "autoPercentUsed": 83.37,
                    "apiPercentUsed": 44.0,
                    "totalPercentUsed": 82.41
                },
                "onDemand": { "enabled": false, "used": 0, "limit": null, "remaining": null }
            },
            "teamUsage": {}
        }"#;
        let report = parse_usage(body, Some("pro".into())).unwrap();
        assert_eq!(report.plan.as_deref(), Some("pro"));
        assert_eq!(report.windows.len(), 3);
        assert_eq!(report.windows[0].name, "total");
        assert!((report.windows[0].used_percent - 82.41).abs() < 0.01);
        assert_eq!(report.windows[1].name, "auto");
        assert_eq!(report.windows[2].name, "api");
        assert_eq!(report.windows[2].used_percent, 44.0);
        assert!(report.windows[0].resets_at.is_some());
        assert!(report.notes.is_empty());
    }
}
