//! What can go wrong, and the exit code that says so.
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Wrong use of the command.
    Usage(String),
    /// Data that is damaged, contradicts what is written down, or is out of bounds.
    Refused(String),
    /// A place that may hold personal data, or where nothing should be written.
    Unsafe(String),
    /// Not one of our databases, or one that this version does not know.
    Version(String),
    /// A file or program that could not be used.
    Unusable(String),
    /// Ended from outside, as with Ctrl-C.
    Stopped,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => 2,
            Self::Refused(_) => 3,
            Self::Unsafe(_) => 4,
            Self::Version(_) => 5,
            Self::Unusable(_) => 6,
            Self::Stopped => 130,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(m)
            | Self::Refused(m)
            | Self::Unsafe(m)
            | Self::Version(m)
            | Self::Unusable(m) => f.write_str(m),
            Self::Stopped => f.write_str("stopped"),
        }
    }
}

pub fn refused<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Refused(message.into()))
}

pub fn unusable<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Unusable(message.into()))
}

/// What the system says of a place.
pub fn about(path: &std::path::Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::Unusable(format!("{}: {e}", path.display()))
}
