//! GitHub App manifests, keys, and the validated parts of GitHub's answers.

mod calls;
mod renew;

use std::collections::BTreeMap;

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use rsa::pkcs1::DecodeRsaPrivateKey as _;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey as _;
use rsa::signature::{SignatureEncoding as _, Signer as _};
use rsa::PrivateKey;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::people::{Moment, SessionId};
use crate::secret::{Place, SealError, Secret, Vault};

pub(crate) use calls::Api;
pub(crate) use renew::{terminal, Need, Renewals};

/// The number of a connection and the immutable number of a repository on GitHub.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    pub(crate) connection: Connection,
    pub(crate) repository: RepositoryId,
}

/// A connection in this panel.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub(crate) struct Connection(pub(crate) i64);

/// A repository at GitHub.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct RepositoryId(u64);

/// Refusals contain only text chosen here, even when a server echoes its credentials.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub(crate) enum Error {
    #[error("use this panel's own origin")]
    Origin,
    #[error("give a GitHub organization name of up to 39 letters, digits and single hyphens")]
    Organization,
    #[error("begin again from the GitHub settings of this panel")]
    BeginAgain,
    #[error("GitHub did not complete the connection. Begin again from this panel.")]
    Conversion,
    #[error("GitHub does not recognize this App. Is the clock of this machine right? If it is, remove the connection and connect again.")]
    Key,
    #[error("GitHub did not let Orcargo read this repository. Add it to the App installation on GitHub.")]
    Repository,
    #[error("The repository moved or changed its name on GitHub. Choose it again in the app's Git settings.")]
    Renamed,
    #[error("Install the App on GitHub and choose the repositories it may read.")]
    Installation,
    #[error("GitHub wants fewer requests. Wait a minute and try again.")]
    Wait,
    #[error("GitHub did not answer. Check this machine's network and try again.")]
    Network,
    #[error("Install curl on this machine and try again.")]
    Curl,
    #[error("GitHub sent an answer Orcargo could not use. Try again.")]
    Answer,
    #[error("The GitHub connection is unavailable. Check the connection in the panel.")]
    Connection,
    #[error("The panel's sealed keys cannot be opened. Use the panel's key file or its ORCARGO_SECRET and try again.")]
    Vault,
    #[error("The app's Git source changed or could not be written. Check it in the panel and try again.")]
    Source,
}

impl Error {
    /// The panel's response to a refusal.
    pub(crate) const fn status(self) -> axum::http::StatusCode {
        use axum::http::StatusCode as S;
        match self {
            Self::Origin | Self::Organization => S::BAD_REQUEST,
            Self::BeginAgain
            | Self::Conversion
            | Self::Key
            | Self::Repository
            | Self::Renamed
            | Self::Installation
            | Self::Source => S::CONFLICT,
            Self::Connection => S::NOT_FOUND,
            Self::Wait => S::TOO_MANY_REQUESTS,
            Self::Network | Self::Curl | Self::Answer | Self::Vault => S::SERVICE_UNAVAILABLE,
        }
    }
}

/// One pending manifest per browser sign-in.
#[derive(Default)]
pub(crate) struct Begins(BTreeMap<i64, Pending>);

struct Pending {
    bytes: [u8; 32],
    since: Moment,
    organization: Option<String>,
}

impl Pending {
    fn live(&self, now: Moment) -> bool {
        self.since <= now && now.since(self.since) < 3600
    }
}

#[derive(Serialize)]
pub(crate) struct Begin {
    action: String,
    manifest: String,
}

impl Begins {
    /// Makes the manifest and replaces any previous begin from the same browser sign-in.
    pub(crate) fn begin(
        &mut self,
        session: SessionId,
        organization: Option<String>,
        origin: &str,
        now: Moment,
        bytes: [u8; 32],
        suffix: [u8; 3],
    ) -> Result<Begin, Error> {
        if organization
            .as_deref()
            .is_some_and(|name| !organization_name(name))
        {
            return Err(Error::Organization);
        }
        let state = BASE64URL_NOPAD.encode(&bytes);
        let settings = organization.as_ref().map_or_else(
            || "settings/apps".to_owned(),
            |name| format!("organizations/{name}/settings/apps"),
        );
        let action = format!("https://github.com/{settings}/new?state={state}");
        let manifest = serde_json::json!({
            "name": format!("orcargo-{}", HEXLOWER.encode(&suffix)),
            "url": "https://github.com/faridlab/orcargo",
            "redirect_url": format!("{origin}/"),
            "setup_url": format!("{origin}/?github=installed"),
            "setup_on_update": true,
            "public": false,
            "default_permissions": {"contents": "read", "metadata": "read"},
            "default_events": [],
        })
        .to_string();
        self.0.retain(|_, pending| pending.live(now));
        self.0.insert(
            session.0,
            Pending {
                bytes,
                since: now,
                organization,
            },
        );
        Ok(Begin { action, manifest })
    }

    /// Takes a matching state before any request to GitHub.
    pub(crate) fn take(
        &mut self,
        session: SessionId,
        state: &str,
        now: Moment,
    ) -> Result<Option<String>, Error> {
        let pending = self
            .0
            .get(&session.0)
            .filter(|pending| pending.live(now))
            .ok_or(Error::BeginAgain)?;
        let expected = BASE64URL_NOPAD.encode(&pending.bytes);
        if state.len() != expected.len() {
            return Err(Error::BeginAgain);
        }
        let different = expected
            .bytes()
            .zip(state.bytes())
            .fold(0, |sum, (a, b)| sum | (a ^ b));
        if std::hint::black_box(different) != 0 {
            return Err(Error::BeginAgain);
        }
        self.0
            .remove(&session.0)
            .map(|pending| pending.organization)
            .ok_or(Error::BeginAgain)
    }
}

fn organization_name(name: &str) -> bool {
    (1..=39).contains(&name.len())
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn path_part(text: &str) -> bool {
    !text.is_empty()
        && !matches!(text, "." | "..")
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn repository_name(text: &str) -> bool {
    text.split_once('/')
        .is_some_and(|(owner, name)| path_part(owner) && path_part(name))
}

fn printable_token(text: &str) -> bool {
    (1..=2000).contains(&text.len()) && text.bytes().all(|b| (b' '..=b'~').contains(&b))
}

struct Jwt(Zeroizing<String>);

impl Jwt {
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Jwt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Jwt([hidden])")
    }
}

/// The two values kept sealed together.
#[derive(Deserialize, Serialize)]
pub(crate) struct Key {
    client_id: String,
    pem: String,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Key([hidden])")
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.client_id.zeroize();
        self.pem.zeroize();
    }
}

impl Key {
    pub(crate) fn seal(&self, number: Connection, vault: &Vault) -> Result<Vec<u8>, SealError> {
        let packed = serde_json::to_vec(self).map_err(|_| SealError::Seal)?;
        vault.seal(place(number), &Secret::from(packed))
    }

    pub(crate) fn open(number: Connection, vault: &Vault, sealed: &[u8]) -> Result<Self, Error> {
        let plain = vault.open(place(number), sealed).map_err(|_| Error::Key)?;
        serde_json::from_slice(plain.expose()).map_err(|_| Error::Key)
    }

    fn private(&self) -> Result<PrivateKey, Error> {
        if !path_part(&self.client_id) || self.pem.len() > 20_000 {
            return Err(Error::Key);
        }
        PrivateKey::from_pkcs1_pem(&self.pem)
            .or_else(|_| PrivateKey::from_pkcs8_pem(&self.pem))
            .map_err(|_| Error::Key)
    }

    fn jwt(&self, now: Moment) -> Result<Jwt, Error> {
        #[derive(Serialize)]
        struct Claims<'a> {
            iat: i128,
            exp: i128,
            iss: &'a str,
        }
        let claims = Zeroizing::new(
            serde_json::to_string(&Claims {
                iat: i128::from(now.0) - 60,
                exp: i128::from(now.0) + 540,
                iss: &self.client_id,
            })
            .map_err(|_| Error::Key)?,
        );
        let mut jwt = Zeroizing::new(format!(
            "{}.{}",
            BASE64URL_NOPAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#),
            BASE64URL_NOPAD.encode(claims.as_bytes()),
        ));
        let signing = SigningKey::<Sha256>::new(self.private()?);
        let signature = signing.try_sign(jwt.as_bytes()).map_err(|_| Error::Key)?;
        jwt.push('.');
        jwt.push_str(&BASE64URL_NOPAD.encode(&signature.to_bytes()));
        Ok(Jwt(jwt))
    }
}

const fn place(number: Connection) -> Place {
    Place::new("github_connections", "sealed", number.0)
}

#[derive(Deserialize)]
struct Owner {
    login: String,
    #[serde(rename = "type")]
    kind: OwnerKind,
}

#[derive(Deserialize)]
enum OwnerKind {
    User,
    Organization,
}

/// The parts of the manifest conversion that Orcargo uses.
pub(crate) struct Converted {
    pub(crate) id: i64,
    pub(crate) slug: String,
    owner: Owner,
    pub(crate) key: Key,
}

impl<'de> Deserialize<'de> for Converted {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // Unknown fields, including the client and webhook secrets, are skipped by the decoder.
        #[derive(Deserialize)]
        struct Response {
            id: i64,
            slug: String,
            owner: Owner,
            client_id: String,
            pem: String,
        }
        let Response {
            id,
            slug,
            owner,
            client_id,
            pem,
        } = Response::deserialize(d)?;
        Ok(Self {
            id,
            slug,
            owner,
            key: Key { client_id, pem },
        })
    }
}

impl Converted {
    pub(crate) fn account(&self) -> &str {
        &self.owner.login
    }

    pub(crate) fn organization(&self) -> bool {
        matches!(self.owner.kind, OwnerKind::Organization)
    }

    fn checked(self, organization: Option<&str>) -> Result<Self, Error> {
        let owner_matches = match organization {
            Some(name) => self.organization() && name.eq_ignore_ascii_case(self.account()),
            None => !self.organization(),
        };
        if !owner_matches
            || self.id <= 0
            || !path_part(&self.slug)
            || !path_part(self.account())
            || !path_part(&self.key.client_id)
        {
            return Err(Error::Conversion);
        }
        drop(self.key.private()?);
        Ok(self)
    }
}

/// Where an owner installs the App.
pub(crate) fn install(slug: &str) -> Result<String, Error> {
    if !path_part(slug) {
        return Err(Error::Answer);
    }
    Ok(format!("https://github.com/apps/{slug}/installations/new"))
}

/// Where an owner administers the App.
pub(crate) fn settings(account: &str, slug: &str, organization: bool) -> Result<String, Error> {
    if !path_part(account) || !path_part(slug) {
        return Err(Error::Answer);
    }
    let path = if organization {
        format!("organizations/{account}/settings/apps")
    } else {
        "settings/apps".to_owned()
    };
    Ok(format!("https://github.com/{path}/{slug}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs1v15::{Signature, VerifyingKey};
    use rsa::signature::Verifier as _;

    // Invented RSA key, generated solely to verify JWTs in tests.
    const PEM: &str = include_str!("github/test-key.pem");

    #[test]
    fn jwt_has_the_required_claims_and_an_rs256_signature() {
        let key = Key {
            client_id: "invented-client".to_owned(),
            pem: PEM.to_owned(),
        };
        let jwt = key.jwt(Moment(1_800_000_000)).unwrap();
        assert_eq!(format!("{key:?}"), "Key([hidden])");
        assert_eq!(format!("{jwt:?}"), "Jwt([hidden])");
        let (signed, signature) = jwt.as_str().rsplit_once('.').unwrap();
        let (header, claims) = signed.split_once('.').unwrap();
        let read = |encoded: &str| {
            let bytes = BASE64URL_NOPAD.decode(encoded.as_bytes()).unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        assert_eq!(read(header), serde_json::json!({"alg":"RS256","typ":"JWT"}));
        assert_eq!(
            read(claims),
            serde_json::json!({
                "iat":1_799_999_940, "exp":1_800_000_540, "iss":"invented-client"
            })
        );
        let bytes = BASE64URL_NOPAD.decode(signature.as_bytes()).unwrap();
        let signature = Signature::try_from(bytes.as_slice()).unwrap();
        let public = rsa::PublicKey::from(&key.private().unwrap());
        let verifying = VerifyingKey::<Sha256>::new(public);
        verifying.verify(signed.as_bytes(), &signature).unwrap();
    }

    #[test]
    fn the_same_key_can_be_read_as_pkcs8() {
        use rsa::pkcs8::{EncodePrivateKey as _, LineEnding};
        let mut key = Key {
            client_id: "invented-client".to_owned(),
            pem: PEM.to_owned(),
        };
        let private = key.private().unwrap();
        let pem = private.to_pkcs8_pem(LineEnding::LF).unwrap();
        key.pem = pem.to_string();
        let jwt = key.jwt(Moment(1_800_000_000)).unwrap();
        assert_eq!(jwt.as_str().split('.').count(), 3);
    }

    #[test]
    fn a_begin_expires_after_an_hour_and_the_manifest_has_read_permissions_only() {
        let mut begins = Begins::default();
        let session = SessionId(1);
        let now = Moment(10000);
        let origin = "http://127.0.0.1:7420";
        let begun = begins
            .begin(
                session,
                Some("example-team".to_owned()),
                origin,
                now,
                [90; 32],
                [1, 2, 3],
            )
            .unwrap();
        let (_, state) = begun.action.split_once("?state=").unwrap();
        assert_eq!(
            begins.take(session, state, now.after(3600)),
            Err(Error::BeginAgain)
        );
        let manifest: serde_json::Value = serde_json::from_str(&begun.manifest).unwrap();
        assert_eq!(
            manifest,
            serde_json::json!({
                "name":"orcargo-010203", "url":"https://github.com/faridlab/orcargo",
                "redirect_url":format!("{origin}/"), "setup_url":format!("{origin}/?github=installed"),
                "setup_on_update":true, "public":false, "default_events":[],
                "default_permissions":{"contents":"read","metadata":"read"},
            })
        );
        for bad in ["-team", "team-", "a--b", "a/b", "a_b", &"x".repeat(40)] {
            assert_eq!(
                begins
                    .begin(session, Some(bad.to_owned()), origin, now, [0; 32], [0; 3])
                    .err(),
                Some(Error::Organization)
            );
        }
    }

    #[test]
    fn github_names_cannot_redirect_a_request_and_tokens_have_no_fixed_format() {
        for name in [
            "team/../repo",
            "team/.",
            "team/..",
            "team/a?x=1",
            "team/a%2F",
        ] {
            assert!(!repository_name(name));
        }
        assert!(repository_name("my.team/repo-name_1"));
        for token in ["a", r#"invented token"x\"#, &"x".repeat(2000)] {
            assert!(printable_token(token));
        }
        for token in ["", "a\nb", "a\u{007f}", &"x".repeat(2001)] {
            assert!(!printable_token(token));
        }
    }
}
