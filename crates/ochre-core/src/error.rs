//! The one error type commands return.

use std::fmt;

/// What went wrong, worded for the person or agent who sent the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A command name the registry does not know.
    UnknownCommand(String),
    /// A missing, unknown or out-of-range argument.
    Invalid(String),
    /// The command cannot run now (nothing to undo, a transaction is open).
    State(String),
    /// Reading or writing a file failed.
    Io(String),
}

impl Error {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    pub fn state(message: impl Into<String>) -> Self {
        Self::State(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCommand(name) => write!(f, "there is no command named \"{name}\""),
            Self::Invalid(m) | Self::State(m) | Self::Io(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}
