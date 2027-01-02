//! Whether a message was signed with the secret of a webhook. No effects here.
//!
//! Two ways are known. GitHub, Gitea and Forgejo sign the body alone, in `X-Hub-Signature-256`. GitLab signs its own
//! number of the message, the time and the body, as the "Standard Webhooks" say it. The older `X-Gitlab-Token` is the
//! secret itself and no signature, so it is not taken.

use data_encoding::{BASE64, HEXLOWER_PERMISSIVE};
use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;

use crate::secret::Secret;

/// How far the time of a message may be from now.
const RECENT: u64 = 5 * 60;
/// What a token of the "Standard Webhooks" begins with.
const TOKEN: &str = "whsec_";
/// More signatures than this in one message are not looked at.
const MOST: usize = 8;

/// The key in a token of the "Standard Webhooks".
fn key_of(token: &str) -> Option<Vec<u8>> {
    BASE64.decode(token.strip_prefix(TOKEN)?.as_bytes()).ok()
}

/// Whether a text can be used as a token: one that begins as those of the "Standard Webhooks" must be one.
#[must_use]
pub fn is_token(text: &str) -> bool {
    !text.starts_with(TOKEN) || key_of(text).is_some_and(|key| !key.is_empty())
}

/// Signs an outgoing message for the Standard Webhooks headers.
#[must_use]
pub(crate) fn sign(secret: &Secret, id: &str, time: u64, body: &[u8]) -> Option<String> {
    let bytes = secret.expose();
    let decoded: Secret;
    let key = if bytes.starts_with(TOKEN.as_bytes()) {
        decoded = key_of(std::str::from_utf8(bytes).ok()?)?.into();
        decoded.expose()
    } else {
        bytes
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(key).ok()?;
    mac.update(format!("{id}.{time}.").as_bytes());
    mac.update(body);
    Some(format!(
        "v1,{}",
        BASE64.encode(&mac.finalize().into_bytes())
    ))
}

/// A message that is being read. Its body goes through here and is not kept.
pub struct Check {
    mac: Hmac<Sha256>,
    /// Any one of these is right.
    signatures: Vec<Vec<u8>>,
}

impl Check {
    /// Begins with the headers of a message, which `header` finds by their small names. Nothing when the message has
    /// no signature that could be right, or comes from another time.
    #[must_use]
    pub fn begin<'a>(
        secret: &Secret,
        header: impl Fn(&str) -> Option<&'a str>,
        now: u64,
    ) -> Option<Self> {
        if let Some(signature) = header("x-hub-signature-256") {
            let signature = signature.strip_prefix("sha256=")?.as_bytes();
            return Some(Self {
                mac: Hmac::new_from_slice(secret.expose()).ok()?,
                signatures: vec![HEXLOWER_PERMISSIVE.decode(signature).ok()?],
            });
        }
        let (id, time) = (header("webhook-id")?, header("webhook-timestamp")?);
        if time.parse::<u64>().ok()?.abs_diff(now) > RECENT {
            return None;
        }
        let signatures: Vec<Vec<u8>> = header("webhook-signature")?
            .split(' ')
            .filter_map(|one| BASE64.decode(one.strip_prefix("v1,")?.as_bytes()).ok())
            .take(MOST)
            .collect();
        let key = key_of(std::str::from_utf8(secret.expose()).ok()?)?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).ok()?;
        mac.update(format!("{id}.{time}.").as_bytes());
        Some(Self { mac, signatures })
    }

    /// Takes the next part of the body.
    pub fn read(&mut self, part: &[u8]) {
        self.mac.update(part);
    }

    /// Whether the message was signed with the secret. It takes the same time for every wrong signature.
    #[must_use]
    pub fn is_right(self) -> bool {
        self.signatures
            .iter()
            .any(|one| self.mac.clone().verify_slice(one).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn secret(text: &str) -> Secret {
        text.as_bytes().to_vec().into()
    }

    fn right(secret_text: &str, headers: &[(&str, &str)], body: &str, now: u64) -> bool {
        let header = |name: &str| {
            let found = headers.iter().find(|(its, _)| *its == name);
            found.map(|(_, value)| *value)
        };
        Check::begin(&secret(secret_text), header, now).is_some_and(|mut check| {
            // In two parts, as it can arrive.
            let (one, two) = body.split_at(body.len() / 2);
            check.read(one.as_bytes());
            check.read(two.as_bytes());
            check.is_right()
        })
    }

    #[test]
    fn signs_with_the_decoded_standard_key() {
        let token = "whsec_ZXhhbXBsZS1zaWduaW5nLWtleQ==";
        let body = r#"{"text":"example"}"#;
        let signature = sign(&secret(token), "example-id", NOW, body.as_bytes()).unwrap();
        let headers = [
            ("webhook-id", "example-id"),
            ("webhook-timestamp", "1800000000"),
            ("webhook-signature", signature.as_str()),
        ];
        assert!(right(token, &headers, body, NOW));
        assert!(!right(token, &headers, "{}", NOW));
        assert!(sign(
            &secret("whsec_invalid!"),
            "example-id",
            NOW,
            body.as_bytes()
        )
        .is_none());
    }

    #[test]
    fn signs_with_the_raw_key_when_there_is_no_prefix() {
        let token = "example signing key";
        let mut reference = Hmac::<Sha256>::new_from_slice(token.as_bytes()).unwrap();
        reference.update(b"example-id.1800000000.example body");
        let signature = sign(&secret(token), "example-id", NOW, b"example body").unwrap();
        let actual = BASE64
            .decode(signature.strip_prefix("v1,").unwrap().as_bytes())
            .unwrap();
        assert!(reference.verify_slice(&actual).is_ok());
    }

    /// The example in GitHub's own documentation.
    #[test]
    fn a_body_that_was_signed_is_right_and_every_other_is_not() {
        const SECRET: &str = "It's a Secret to Everybody";
        const HEADER: &str = "x-hub-signature-256";
        let good = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
        let body = "Hello, World!";
        assert!(right(SECRET, &[(HEADER, good)], body, NOW));
        assert!(!right(SECRET, &[(HEADER, good)], "Hello, World?", NOW));
        assert!(!right("another", &[(HEADER, good)], body, NOW));
        for bad in [
            "",
            "sha256=",
            "sha256=75",
            &good[7..],
            "sha1=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17",
            "sha256=857107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17",
        ] {
            assert!(!right(SECRET, &[(HEADER, bad)], body, NOW), "{bad}");
        }
        assert!(!right(SECRET, &[], body, NOW));
        // The secret itself is no signature.
        assert!(!right(SECRET, &[("x-gitlab-token", SECRET)], body, NOW));
    }

    /// The example of the "Standard Webhooks" libraries.
    #[test]
    fn a_message_of_the_standard_counts_for_five_minutes() {
        const SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
        const SENT: u64 = 1_614_265_330;
        let body = r#"{"test": 2432232314}"#;
        let headers = |time: &'static str, signature: &'static str| {
            [
                ("webhook-id", "msg_p5jXN8AQM9LWM0D4loKWxJek"),
                ("webhook-timestamp", time),
                ("webhook-signature", signature),
            ]
        };
        let good = "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=";
        let several = "v1,AAAA v2,zzzz v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=";
        for signature in [good, several] {
            assert!(right(SECRET, &headers("1614265330", signature), body, SENT));
        }
        let sent = headers("1614265330", good);
        assert!(right(SECRET, &sent, body, SENT + RECENT));
        assert!(right(SECRET, &sent, body, SENT - RECENT));
        assert!(!right(SECRET, &sent, body, SENT + RECENT + 1));
        assert!(!right(SECRET, &sent, "{}", SENT));
        // Another time than the one that was signed.
        assert!(!right(SECRET, &headers("1614265331", good), body, SENT));
        assert!(!right(SECRET, &headers("soon", good), body, SENT));
        assert!(!right(SECRET, &headers("1614265330", "v1,"), body, SENT));
        assert!(!right("a secret made here", &sent, body, SENT));
    }
}
