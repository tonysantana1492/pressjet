//! One error type for signing, augmentation and validation. Messages name what failed and never
//! carry key material, passwords or tokens.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The PDF could not be read, or it cannot take a signature as it is.
    Pdf(String),
    /// A DER structure could not be decoded or encoded.
    Encoding(String),
    /// An algorithm, key size or curve that the active policy refuses.
    Policy(String),
    /// A certificate is malformed or cannot fill its role.
    Certificate(String),
    /// A signing provider failed or returned a signature its certificate does not verify.
    Provider(String),
    /// A time-stamp authority refused or answered with an unusable token.
    Timestamp(String),
    /// Revocation data could not be obtained or does not verify.
    Revocation(String),
    /// A network transport failed or refused a destination.
    Network(String),
    /// The signature needs more bytes than the PDF reserved for it.
    Space { needed: usize, reserved: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pdf(reason) => write!(formatter, "PDF: {reason}"),
            Self::Encoding(reason) => write!(formatter, "encoding: {reason}"),
            Self::Policy(reason) => write!(formatter, "policy: {reason}"),
            Self::Certificate(reason) => write!(formatter, "certificate: {reason}"),
            Self::Provider(reason) => write!(formatter, "signing provider: {reason}"),
            Self::Timestamp(reason) => write!(formatter, "time-stamp: {reason}"),
            Self::Revocation(reason) => write!(formatter, "revocation: {reason}"),
            Self::Network(reason) => write!(formatter, "network: {reason}"),
            Self::Space { needed, reserved } => write!(
                formatter,
                "the signature needs {needed} bytes but only {reserved} were reserved"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<der::Error> for Error {
    fn from(error: der::Error) -> Self {
        Self::Encoding(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
