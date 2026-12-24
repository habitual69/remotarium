#[derive(Debug, Clone, thiserror::Error)]
pub enum RcError {
    #[error("{0}")]
    NotFound(String),
    #[error("rclone refused our login")]
    Unauthorized,
    #[error("{message}")]
    Api {
        path: String,
        status: u16,
        message: String,
    },
    /// No reply arrived. A call that changes something may still have taken effect.
    #[error("lost contact with rclone: {0}")]
    Connection(String),
    #[error("could not understand rclone's reply: {0}")]
    Decode(String),
}

impl RcError {
    pub(crate) fn from_reply(path: &str, status: u16, body: &str) -> Self {
        let raw = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v["error"].as_str().map(str::to_owned))
            .unwrap_or_else(|| body.to_owned());
        // Go panics arrive with a stack trace; only the first line means anything.
        let line = raw.lines().next().unwrap_or_default().trim();
        let message = line
            .trim_start_matches("panic received: ")
            .trim_start_matches("fatal error: ")
            .to_owned();
        match status {
            401 | 403 => Self::Unauthorized,
            404 => Self::NotFound(message),
            _ => Self::Api {
                path: path.to_owned(),
                status,
                message,
            },
        }
    }
}
