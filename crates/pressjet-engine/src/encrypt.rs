//! Password protection with AES-256 (the PDF 2.0 standard security handler, V5 R6).
//!
//! Only AES-256 is written; RC4 and AES-128 are never produced. The file key is 32 random bytes
//! from the operating system. Encrypting a signed PDF rewrites every string and stream, which
//! breaks its signatures, so signed input is refused: sign the encrypted copy's source instead,
//! or deliver the signed PDF and protect it in transit.

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{EncryptionState, EncryptionVersion, Permissions};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::merge::load;

const KEYS: [&str; 4] = ["userPassword", "ownerPassword", "permissions", "encryptMetadata"];
/// ISO 32000-2, 7.6.4.3.3: passwords are UTF-8 and truncated to 127 bytes after SASLprep; longer
/// ones are refused rather than silently truncated.
const MAXIMUM_PASSWORD_BYTES: usize = 127;

fn permission(name: &str) -> Option<Permissions> {
    Some(match name {
        "print" => Permissions::PRINTABLE,
        "printHighQuality" => Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY,
        "modify" => Permissions::MODIFIABLE,
        "copy" => Permissions::COPYABLE,
        "annotate" => Permissions::ANNOTABLE,
        "fillForms" => Permissions::FILLABLE,
        "accessibility" => Permissions::COPYABLE_FOR_ACCESSIBILITY,
        "assemble" => Permissions::ASSEMBLABLE,
        _ => return None,
    })
}

fn password(
    fields: &serde_json::Map<String, Value>,
    name: &str,
    required: bool,
) -> Result<Zeroizing<String>, String> {
    let invalid = || format!("{name} must be a string of at most {MAXIMUM_PASSWORD_BYTES} bytes");
    match fields.get(name) {
        None if required => Err(format!("{name} is required")),
        None => Ok(Zeroizing::new(String::new())),
        Some(value) => {
            let text = value.as_str().ok_or_else(invalid)?;
            if text.len() > MAXIMUM_PASSWORD_BYTES || text.contains('\0') {
                return Err(invalid());
            }
            if required && text.is_empty() {
                return Err(format!("{name} must not be empty"));
            }
            Ok(Zeroizing::new(text.to_owned()))
        }
    }
}

/// Encrypts `pdf` with AES-256. `request` holds `ownerPassword` (required), `userPassword`
/// (empty opens without a password but applies the permissions), `permissions` (any of `print`,
/// `printHighQuality`, `modify`, `copy`, `annotate`, `fillForms`, `accessibility`, `assemble`;
/// none when absent) and `encryptMetadata` (default `true`).
pub fn encrypt_pdf(pdf: &[u8], request: Option<&Value>) -> Result<Vec<u8>, String> {
    let fields = request
        .and_then(Value::as_object)
        .ok_or("Send the encryption options as \"encryption\"")?;
    if let Some(unknown) = fields.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!("Unknown encryption option {unknown}"));
    }
    let owner = password(fields, "ownerPassword", true)?;
    let user = password(fields, "userPassword", false)?;
    if *owner == *user {
        return Err(
            "ownerPassword must differ from userPassword, or the restrictions mean nothing".into(),
        );
    }
    let mut permissions = Permissions::empty();
    if let Some(names) = fields.get("permissions") {
        let names = names.as_array().ok_or("permissions must be a list")?;
        for name in names {
            let name = name.as_str().ok_or("permissions must be a list of names")?;
            permissions |= permission(name).ok_or_else(|| format!("Unknown permission {name}"))?;
        }
    }
    let encrypt_metadata = match fields.get("encryptMetadata") {
        None => true,
        Some(value) => value.as_bool().ok_or("encryptMetadata must be true or false")?,
    };

    let mut document = load(pdf)?;
    if crate::pdf_signature::protected_by_signature(&document) {
        return Err("Encrypting would invalidate the PDF's signatures; encrypt before signing is not supported either, so deliver signed PDFs unencrypted".into());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    getrandom::fill(key.as_mut()).map_err(|_| "No randomness for the encryption key")?;
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: key.as_ref(),
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: &owner,
        user_password: &user,
        permissions,
    })
    .map_err(|_| "The encryption could not be set up")?;
    document.encrypt(&state).map_err(|_| "The PDF could not be encrypted")?;
    let mut bytes = Vec::with_capacity(pdf.len() + 4096);
    document.save_to(&mut bytes).map_err(|_| "The encrypted PDF could not be written")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::encrypt_pdf;

    const PLAIN: &[u8] = include_bytes!("../../../spec/fixtures/stamp/reportlab.pdf");

    #[test]
    fn writes_aes_256_that_opens_with_either_password_and_not_without() {
        let request = json!({ "ownerPassword": "owner-secret", "userPassword": "reader", "permissions": ["print"] });
        let encrypted = encrypt_pdf(PLAIN, Some(&request)).unwrap();
        let document = lopdf::Document::load_mem(&encrypted).unwrap();
        let reference = document.trailer.get(b"Encrypt").unwrap().as_reference().unwrap();
        let dictionary = document.get_dictionary(reference).unwrap();
        assert_eq!(dictionary.get(b"V").unwrap().as_i64().unwrap(), 5);
        assert_eq!(dictionary.get(b"R").unwrap().as_i64().unwrap(), 6);
        let filter = dictionary
            .get(b"CF")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"StdCF")
            .unwrap()
            .as_dict()
            .unwrap();
        assert_eq!(filter.get(b"CFM").unwrap().as_name().unwrap(), b"AESV3");

        for password in ["reader", "owner-secret"] {
            let mut opened = lopdf::Document::load_mem(&encrypted).unwrap();
            assert!(opened.decrypt(password).is_ok(), "{password}");
        }
        let mut wrong = lopdf::Document::load_mem(&encrypted).unwrap();
        assert!(wrong.decrypt("guess").is_err());
        // Encrypted input is refused by every rewriting operation, this one included.
        assert!(encrypt_pdf(&encrypted, Some(&request)).is_err());
    }

    #[test]
    fn refuses_a_signed_pdf() {
        use pressjet_pades::testkit::{KeySpec, TestPki};
        let pki = TestPki::new();
        let signed = pressjet_pades::sign(
            PLAIN,
            &pressjet_pades::SignatureOptions::default(),
            pressjet_pades::Level::BB,
            &pki.signer(KeySpec::P256),
            pressjet_pades::Services::default(),
            &pressjet_pades::AlgorithmPolicy::default(),
        )
        .unwrap();
        let request = json!({ "ownerPassword": "owner-secret" });
        assert!(encrypt_pdf(&signed, Some(&request)).unwrap_err().contains("signatures"));
    }

    #[test]
    fn refuses_weak_or_unclear_options() {
        for bad in [
            json!({ "userPassword": "x" }),
            json!({ "ownerPassword": "" }),
            json!({ "ownerPassword": "same", "userPassword": "same" }),
            json!({ "ownerPassword": "a".repeat(128) }),
            json!({ "ownerPassword": "owner", "permissions": ["everything"] }),
            json!({ "ownerPassword": "owner", "algorithm": "RC4" }),
        ] {
            assert!(encrypt_pdf(PLAIN, Some(&bad)).is_err(), "{bad}");
        }
    }
}
