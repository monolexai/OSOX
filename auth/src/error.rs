use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    Deny(String),
    Model(String),
    Custody(String),
    Usage(String),
    Io(String),
    Limited(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Deny(s)
            | Error::Model(s)
            | Error::Custody(s)
            | Error::Usage(s)
            | Error::Io(s)
            | Error::Limited(s) => {
                write!(f, "{s}")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub fn exit_code(e: &Error) -> i32 {
    match e {
        Error::Model(_) | Error::Io(_) | Error::Limited(_) => 1,
        Error::Deny(_) => 2,
        Error::Custody(_) => 3,
        Error::Usage(_) => 4,
    }
}
