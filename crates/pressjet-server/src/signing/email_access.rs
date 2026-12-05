use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use super::{mail, optional};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Off,
    SignIn,
    Signup,
}

impl Mode {
    pub fn read(mail: mail::Mode) -> Result<Self, String> {
        match optional("PRESSJET_CLOUD_EMAIL_ACCESS")?.as_deref() {
            None | Some("off") => Ok(Self::Off),
            Some("signin") if mail.enabled() => Ok(Self::SignIn),
            Some("signup") if mail.enabled() => Ok(Self::Signup),
            Some("signin" | "signup") => {
                Err("Cloud email access needs signing email delivery".into())
            }
            Some(_) => Err("PRESSJET_CLOUD_EMAIL_ACCESS must be off, signin or signup".into()),
        }
    }

    pub fn enabled(self) -> bool {
        self != Self::Off
    }

    pub fn signup(self) -> bool {
        self == Self::Signup
    }
}

pub(super) const LINK_SECONDS: i32 = 600;

pub(super) fn proof(secret: &[u8], attempt: &str) -> String {
    sign(secret, b"pressjet-cloud-email-access-v1\0", attempt)
}

pub(super) fn invitation_proof(secret: &[u8], invite: &str) -> String {
    sign(secret, b"pressjet-cloud-team-invite-v1\0", invite)
}

fn sign(secret: &[u8], domain: &[u8], attempt: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC accepts this key length");
    mac.update(domain);
    mac.update(attempt.as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}
