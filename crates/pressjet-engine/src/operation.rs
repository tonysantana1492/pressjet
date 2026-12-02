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
    Overlay = 13,
}

impl Operation {
    pub const ALL: [Operation; 11] = [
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
    ];

    pub fn path(self) -> &'static str {
        match self {
            Operation::Generate => "/v1/generate",
            Operation::Draw => "/v1/draw",
            Operation::Merge => "/v1/merge",
            Operation::Overlay => "/v1/overlay",
            Operation::Preview => "/v1/preview",
            Operation::Rasterize => "/v1/rasterize",
            Operation::Html => "/v1/html",
            Operation::Sign => "/v1/sign",
            Operation::Check => "/v1/check",
            Operation::Verify => "/v1/verify",
            Operation::TemplateRender => "/v1/templates/{id}/render",
            Operation::PrepareSigning => "prepare-signing",
            Operation::SealSigning => "seal-signing",
        }
    }

    pub fn from_path(path: &str) -> Option<Operation> {
        Operation::ALL
            .into_iter()
            .find(|operation| *operation != Operation::TemplateRender && operation.path() == path)
    }

    pub fn from_code(code: u8) -> Option<Operation> {
        [Operation::PrepareSigning, Operation::SealSigning]
            .into_iter()
            .chain(Operation::ALL)
            .find(|operation| *operation as u8 == code)
    }

    /// Previews, rasterized pages and layout reports travel as JSON; everything else is a PDF.
    pub fn content_type(self) -> &'static str {
        match self {
            Operation::Preview | Operation::Rasterize | Operation::Check | Operation::Verify => {
                "application/json"
            }
            _ => "application/pdf",
        }
    }
}
