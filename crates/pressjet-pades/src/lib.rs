//! Pressjet's PDF signature engine.

pub mod algorithm;
pub mod assurance;
pub mod chain;
mod clock;
pub mod cms;
pub mod error;
pub mod evidence;
pub mod key;
pub mod pdf;
pub mod provider;
pub mod report;
pub mod revocation;
pub mod sign;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
pub mod transport;
pub mod tsp;
pub mod validate;

pub use algorithm::{AlgorithmPolicy, Curve, DigestAlgorithm, SignatureAlgorithm, SignatureScheme};
pub use chain::TrustStore;
pub use error::{Error, Result};
pub use pdf::appearance::{Appearance, VisibleSignature};
pub use pdf::prepare::{
    DocMdpPermission, FieldLock, PreparedPdf, SignatureOptions, prepare_signature,
};
pub use provider::{CallbackProvider, SigningProvider, SoftwareKey};
pub use sign::{ExternalSignature, Level, Services, SignatureCheckpoint, extend, finish, sign};
pub use validate::{Indication, ValidationPolicy, ValidationReport, validate};
pub use x509_cert::Certificate;
