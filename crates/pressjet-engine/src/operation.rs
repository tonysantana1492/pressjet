//! The operations a request can ask for, with the HTTP paths the server answers them on.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Operation {
    Generate = 1,
    Draw = 2,
    Merge = 3,
    Preview = 4,
    Rasterize = 5,
    Sign = 6,
    Html = 7,
    Check = 8,
    Verify = 9,
    TemplateRender = 10,
    PrepareSigning = 11,
    SealSigning = 12,
    Signing = 14,
    Overlay = 15,
    ValidateSignatures = 16,
    Encrypt = 17,
    EditText = 18,
    ReadText = 19,
}

/// The ten stateless envelope routes served under `/v1/signing/`.
pub const SIGNING_OPERATIONS: [&str; 10] = [
    "prepare",
    "open",
    "view",
    "decide",
    "revoke",
    "seal",
    "void",
    "void-copy",
    "effects",
    "verify",
];

impl Operation {
    pub const ALL: [Operation; 16] = [
        Operation::Generate,
        Operation::Draw,
        Operation::Merge,
        Operation::Overlay,
        Operation::Preview,
        Operation::Rasterize,
        Operation::Sign,
        Operation::Html,
        Operation::Check,
        Operation::Verify,
        Operation::TemplateRender,
        Operation::Signing,
        Operation::ValidateSignatures,
        Operation::Encrypt,
        Operation::EditText,
        Operation::ReadText,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Operation::Generate => "/v1/generate",
            Operation::Draw => "/v1/draw",
            Operation::Merge => "/v1/merge",
            Operation::Overlay => "/v1/overlay",
            Operation::ValidateSignatures => "/v1/validate-signatures",
            Operation::Encrypt => "/v1/encrypt",
            Operation::EditText => "/v1/edit-text",
            Operation::ReadText => "/v1/read-text",
            Operation::Preview => "/v1/preview",
            Operation::Rasterize => "/v1/rasterize",
            Operation::Html => "/v1/html",
            Operation::Sign => "/v1/sign",
            Operation::Check => "/v1/check",
            Operation::Verify => "/v1/verify",
            Operation::TemplateRender => "/v1/templates/{id}/render",
            Operation::Signing => "/v1/signing",
            Operation::PrepareSigning => "prepare-signing",
            Operation::SealSigning => "seal-signing",
        }
    }

    pub fn from_path(path: &str) -> Option<Operation> {
        if Operation::signing_operation(path).is_some() {
            return Some(Operation::Signing);
        }
        Operation::ALL.into_iter().find(|operation| {
            !matches!(operation, Operation::TemplateRender | Operation::Signing)
                && operation.path() == path
        })
    }

    /// The envelope operation named by a `/v1/signing/<name>` path, if it is one of the ten.
    pub fn signing_operation(path: &str) -> Option<&'static str> {
        let name = path.strip_prefix("/v1/signing/")?;
        SIGNING_OPERATIONS.into_iter().find(|operation| *operation == name)
    }

    pub fn from_code(code: u8) -> Option<Operation> {
        [Operation::PrepareSigning, Operation::SealSigning]
            .into_iter()
            .chain(Operation::ALL)
            .find(|operation| *operation as u8 == code)
    }

    /// Previews, rasterized pages, reports and the text of a PDF travel as JSON; everything else is a PDF.
    pub fn content_type(self) -> &'static str {
        match self {
            Operation::Preview
            | Operation::Rasterize
            | Operation::Check
            | Operation::Verify
            | Operation::ReadText
            | Operation::ValidateSignatures
            | Operation::Signing => "application/json",
            _ => "application/pdf",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_paths_map_to_one_operation() {
        for name in SIGNING_OPERATIONS {
            let path = format!("/v1/signing/{name}");
            assert_eq!(Operation::from_path(&path), Some(Operation::Signing), "{path}");
            assert_eq!(Operation::signing_operation(&path), Some(name));
        }
        for path in [
            "/v1/signing",
            "/v1/signing/",
            "/v1/signing/seal/x",
            "/v1/signing/SEAL",
            "/v1/signing/x",
        ] {
            assert_eq!(Operation::from_path(path), None, "{path}");
            assert_eq!(Operation::signing_operation(path), None, "{path}");
        }
        assert_eq!(Operation::Signing.path().trim_start_matches("/v1/"), "signing");
        assert_eq!(Operation::Signing.content_type(), "application/json");
        assert_eq!(Operation::from_code(14), Some(Operation::Signing));
        assert!(Operation::ALL.contains(&Operation::Signing));
    }
}
