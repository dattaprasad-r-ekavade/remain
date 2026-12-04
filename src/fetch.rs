use crate::model::{ProviderId, ProviderReport};
use crate::providers;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;

pub fn default_providers() -> Vec<ProviderId> {
    vec![
        ProviderId::Codex,
        ProviderId::Claude,
        ProviderId::Agy,
        ProviderId::Cursor,
        ProviderId::Grok,
    ]
}

pub fn parse_only(only: &[String]) -> Result<Vec<ProviderId>, String> {
    if only.is_empty() {
        return Ok(default_providers());
    }
    let mut out = Vec::new();
    for raw in only {
        let id = match raw.trim().to_ascii_lowercase().as_str() {
            "codex" | "chatgpt" => ProviderId::Codex,
            "claude" => ProviderId::Claude,
            "agy" | "antigravity" | "gemini" => ProviderId::Agy,
            "cursor" => ProviderId::Cursor,
            "grok" | "xai" | "grok-cli" => ProviderId::Grok,
            other => {
                return Err(format!(
                    "unknown provider '{other}' (use codex, claude, agy, cursor, grok)"
                ))
            }
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(out)
}

pub fn build_client() -> Result<reqwest::blocking::Client, reqwest::Error> {
    reqwest::blocking::Client::builder()
        .user_agent("remain/0.3.1")
        .timeout(std::time::Duration::from_secs(45))
        .build()
}

pub fn fetch_all(ids: &[ProviderId]) -> (Vec<ProviderReport>, Vec<(ProviderId, String)>) {
    let client = match build_client() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("http client: {e}");
            return (
                Vec::new(),
                ids.iter().map(|id| (*id, msg.clone())).collect(),
            );
        }
    };
    let mut handles = Vec::new();
    for &id in ids {
        let client = client.clone();
        handles.push(thread::spawn(move || (id, providers::fetch_one(id, &client))));
    }
    let mut by_id = std::collections::HashMap::new();
    for h in handles {
        match h.join() {
            Ok((id, res)) => {
                by_id.insert(id, res);
            }
            Err(_) => {}
        }
    }
    let mut ok = Vec::new();
    let mut errors = Vec::new();
    for id in ids {
        match by_id.remove(id) {
            Some(Ok(report)) => ok.push(report),
            Some(Err(e)) => errors.push((*id, e.to_string())),
            None => errors.push((*id, "fetch thread panicked".into())),
        }
    }
    (ok, errors)
}

#[derive(Debug)]
pub enum FetchEvent {
    Started,
    Report(ProviderReport),
    Error(ProviderId, String),
    Finished,
}

pub fn spawn_fetch(ids: Vec<ProviderId>, tx: Sender<FetchEvent>) {
    thread::spawn(move || {
        let _ = tx.send(FetchEvent::Started);
        if ids.is_empty() {
            let _ = tx.send(FetchEvent::Finished);
            return;
        }
        let client = match build_client() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("http client: {e}");
                for id in &ids {
                    let _ = tx.send(FetchEvent::Error(*id, msg.clone()));
                }
                let _ = tx.send(FetchEvent::Finished);
                return;
            }
        };
        let left = Arc::new(AtomicUsize::new(ids.len()));
        for id in ids {
            let client = client.clone();
            let tx = tx.clone();
            let left = left.clone();
            thread::spawn(move || {
                match providers::fetch_one(id, &client) {
                    Ok(report) => {
                        let _ = tx.send(FetchEvent::Report(report));
                    }
                    Err(e) => {
                        let _ = tx.send(FetchEvent::Error(id, e.to_string()));
                    }
                }
                if left.fetch_sub(1, Ordering::SeqCst) == 1 {
                    let _ = tx.send(FetchEvent::Finished);
                }
            });
        }
    });
}
