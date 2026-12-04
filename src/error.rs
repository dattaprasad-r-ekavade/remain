use crate::model::ProviderId;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} auth file missing: {1}")]
    MissingAuth(ProviderId, String),
    #[error("{0}: {1}")]
    Provider(ProviderId, String),
    #[error("{0} HTTP {1}: {2}")]
    Http(ProviderId, u16, String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Reqwest(#[from] reqwest::Error),
}
