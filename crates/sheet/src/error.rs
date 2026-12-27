use std::fmt;

/// A parse, validation, calculation or edit failure with a source location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub location: String,
    pub reason: String,
}

impl Error {
    pub fn new(location: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            location: location.into(),
            reason: reason.into(),
        }
    }

    pub fn line(line: usize, reason: impl Into<String>) -> Self {
        Self::new(format!("line {line}"), reason)
    }

    pub fn address(address: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(address, reason)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.location, self.reason)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
