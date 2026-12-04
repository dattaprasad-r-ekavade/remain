pub mod agy;
pub mod claude;
pub mod codex;
pub mod cursor;
pub mod grok;

use crate::error::Error;
use crate::model::{ProviderId, ProviderReport};

pub fn fetch_one(id: ProviderId, client: &reqwest::blocking::Client) -> Result<ProviderReport, Error> {
    let mut report = match id {
        ProviderId::Codex => codex::fetch(client)?,
        ProviderId::Claude => claude::fetch(client)?,
        ProviderId::Agy => agy::fetch()?,
        ProviderId::Cursor => cursor::fetch(client)?,
        ProviderId::Grok => grok::fetch(client)?,
    };
    report.sort_windows();
    Ok(report)
}
