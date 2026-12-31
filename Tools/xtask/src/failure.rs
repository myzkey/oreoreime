//! Why a command stopped, and the exit code that says so.
pub type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
pub struct Failure {
    pub code: u8,
    pub message: String,
}

impl Failure {
    pub fn new(code: u8, message: impl Into<String>) -> Self {
        let message = message.into();
        Self { code, message }
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(2, message)
    }

    /// The command has printed what is wrong.
    pub fn reported() -> Self {
        Self::new(1, "")
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::new(1, message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::new(1, message)
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::new(1, error.to_string())
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        Self::new(1, error.to_string())
    }
}
