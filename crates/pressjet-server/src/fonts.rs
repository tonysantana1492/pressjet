//! The deployment's own fonts and verification key. Fonts: every TrueType or OpenType file in `PRESSJET_FONTS_DIR`, installed
//! once per process before anything renders. The server reads them at startup so a bad file
//! stops it there, and each worker and local command installs the same files.

use std::path::Path;

pub const VARIABLE: &str = "PRESSJET_FONTS_DIR";
const MAXIMUM_FILES: usize = 64;

/// Installs the fonts of the directory `PRESSJET_FONTS_DIR` names, if any, and returns their
/// family names.
pub fn install_from_environment() -> Result<Vec<String>, String> {
    match std::env::var_os(VARIABLE) {
        Some(directory) => install_from(Path::new(&directory)),
        None => Ok(Vec::new()),
    }
}

fn install_from(directory: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|_| format!("{VARIABLE} is not a readable directory"))?;
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
                matches!(extension.to_ascii_lowercase().as_str(), "ttf" | "otf")
            })
        })
        .collect();

    if paths.len() > MAXIMUM_FILES {
        return Err(format!("{VARIABLE} holds more than {MAXIMUM_FILES} fonts"));
    }

    paths.sort();

    let files = paths
        .iter()
        .map(|path| std::fs::read(path).map_err(|_| format!("cannot read {}", path.display())))
        .collect::<Result<Vec<_>, _>>()?;

    pressjet_engine::install_fonts(files).map_err(|reason| format!("{VARIABLE}: {reason}"))
}

/// The variable that holds the deployment's verification key: a 32-byte Ed25519 seed in base64.
pub const VERIFICATION_KEY: &str = "PRESSJET_VERIFICATION_KEY";
pub const VERIFICATION_PUBLIC_KEY: &str = "PRESSJET_INTERNAL_VERIFICATION_PUBLIC_KEY";

pub fn install_verification_public_key_from_environment() -> Result<(), String> {
    if let Ok(key) = std::env::var(VERIFICATION_PUBLIC_KEY) {
        pressjet_engine::install_verification_public_key(&key)?;
    }
    Ok(())
}

/// Installs the verification key `PRESSJET_VERIFICATION_KEY` holds, if any, and returns its
/// public half.
pub fn install_verification_key_from_environment() -> Result<Option<String>, String> {
    use base64::Engine;

    let Some(seed) = std::env::var_os(VERIFICATION_KEY) else { return Ok(None) };
    let seed = seed.to_str().unwrap_or_default().trim().to_owned();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&seed)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&seed))
        .map_err(|_| format!("{VERIFICATION_KEY} is not base64"))?;

    pressjet_engine::install_verification_key(&bytes)
        .map(Some)
        .map_err(|reason| format!("{VERIFICATION_KEY}: {reason}"))
}
