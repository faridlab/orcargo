//! A message of a Git server that says "look now". It is signed, and nothing in it is believed or read: Orcargo then
//! asks the Git server of the app itself, as it does every minute anyway.
//!
//! [`signature`] decides whether a message is right, and touches nothing. [`door`] takes the messages, on a socket
//! that only the gateway reaches.

use std::fmt;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::Stack;
use crate::follow::FollowError;
use crate::git::Source;
use crate::history;
use crate::lock;
use crate::machine::Machine;
use crate::secret::Secret;

pub mod door;
pub mod signature;

/// The file with the address and the secret, beside the history of the app.
const FILE: &str = "webhook.json";
/// The first part of every such address, on the public name of an app.
pub const PATH: &str = "/.well-known/orcargo/hook/";
/// The longest message that is read.
pub const LARGEST: usize = 1024 * 1024;
/// The shortest and the longest token of a Git server that is taken.
const TOKEN: std::ops::RangeInclusive<usize> = 16..=500;

/// Why there is no webhook, or why it cannot be set.
#[derive(Debug, Error)]
pub enum WebhookError {
    /// The app has no Git server that could send one, or its folder cannot be used.
    #[error(transparent)]
    Follow(#[from] FollowError),
    /// The file cannot be read or written.
    #[error("cannot use the webhook of this app: {0}")]
    File(#[from] io::Error),
    /// A token that no Git server gives.
    #[error(
        "this is no signing token: it has 16 to 500 characters without a space, and one that begins with `whsec_` goes on \
         in base64"
    )]
    Token,
}

/// The last part of the address of a webhook: random, made once.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);

impl Id {
    /// Reads one; nothing when it could not have been made here.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let good = text.len() == 32
            && text
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        good.then(|| Self(text.to_owned()))
    }

    /// The path of the address.
    #[must_use]
    pub fn path(&self) -> String {
        format!("{PATH}{}", self.0)
    }
}

impl TryFrom<String> for Id {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::read(&text).ok_or("this is no address of a webhook")
    }
}

impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.0
    }
}

/// The webhook of one app.
#[derive(Debug)]
pub struct Webhook {
    /// Where it is.
    pub id: Id,
    /// What the messages are signed with.
    pub secret: Secret,
}

/// The same as it is written.
#[derive(Serialize, Deserialize)]
struct Written {
    id: Id,
    secret: String,
}

/// What signs the messages from now on.
pub enum Sign {
    /// A new secret, for a Git server that asks for one.
    New,
    /// The token that a Git server made.
    Token(Secret),
}

impl fmt::Debug for Sign {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::New => "New",
            Self::Token(_) => "Token([hidden])",
        })
    }
}

fn path(stack: &Stack) -> PathBuf {
    history::folder(stack).join(FILE)
}

/// The webhook of this app; nothing when it has none.
///
/// # Errors
/// When the file cannot be read.
pub fn of(stack: &Stack, machine: &dyn Machine) -> Result<Option<Webhook>, WebhookError> {
    let text = match machine.read(&path(stack)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    // What the message of the reader quotes could be the secret.
    let written: Option<Written> = serde_json::from_str(&text)
        .map_err(|_| io::Error::other(format!("{FILE} is not as Orcargo wrote it")))?;
    Ok(written.map(|written| Webhook {
        id: written.id,
        secret: written.secret.into_bytes().into(),
    }))
}

fn random<const LENGTH: usize>() -> Result<String, WebhookError> {
    let mut bytes = [0; LENGTH];
    getrandom::fill(&mut bytes).map_err(|error| {
        io::Error::other(format!("the system gives no random numbers: {error}"))
    })?;
    Ok(data_encoding::HEXLOWER.encode(&bytes))
}

/// Whether messages can be signed with this.
///
/// # Errors
/// When it is a token that no Git server gives.
pub fn check(sign: &Sign) -> Result<(), WebhookError> {
    match sign {
        Sign::New => Ok(()),
        Sign::Token(token) => token_of(token).map(drop),
    }
}

fn token_of(token: &Secret) -> Result<&str, WebhookError> {
    std::str::from_utf8(token.expose())
        .ok()
        .filter(|token| {
            TOKEN.contains(&token.len())
                && token.bytes().all(|byte| byte.is_ascii_graphic())
                && signature::is_token(token)
        })
        .ok_or(WebhookError::Token)
}

/// Gives the app a webhook, or its webhook another secret. The address stays the same from the first time on, until
/// the webhook is taken away.
///
/// # Errors
/// When the app has no Git server, the token cannot be one, or the file cannot be written.
pub fn set(stack: &Stack, machine: &dyn Machine, sign: &Sign) -> Result<Webhook, WebhookError> {
    if Source::of(stack, machine)
        .map_err(FollowError::from)?
        .is_none()
    {
        return Err(FollowError::NoServer.into());
    }
    let id = match of(stack, machine)? {
        Some(now) => now.id,
        None => Id(random::<16>()?),
    };
    let secret = match sign {
        Sign::New => random::<32>()?,
        Sign::Token(token) => token_of(token)?.to_owned(),
    };
    let written = Written { id, secret };
    write(stack, machine, Some(&written))?;
    Ok(Webhook {
        id: written.id,
        secret: written.secret.into_bytes().into(),
    })
}

/// Takes the webhook away. A new one gets another address.
///
/// # Errors
/// When the file cannot be written.
pub fn take_away(stack: &Stack, machine: &dyn Machine) -> Result<(), WebhookError> {
    if machine.exists(&path(stack)) {
        write(stack, machine, None)?;
    }
    Ok(())
}

fn write(
    stack: &Stack,
    machine: &dyn Machine,
    written: Option<&Written>,
) -> Result<(), WebhookError> {
    lock::make_folder(stack).map_err(FollowError::from)?;
    let path = path(stack);
    let text = serde_json::to_string(&written).map_err(io::Error::from)? + "\n";
    if machine.exists(&path) {
        machine.replace(&path, &text)?;
    } else {
        machine.create_private(&path, &text)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copies::tests::Host;
    use crate::git::Access;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn only_an_address_made_here_is_read() {
        let good = "0123456789abcdef0123456789abcdef";
        assert_eq!(Id::read(good).unwrap().path(), format!("{PATH}{good}"));
        for bad in [
            "",
            "0123",
            "0123456789ABCDEF0123456789ABCDEF",
            "0123456789abcdef0123456789abcde*",
            "0123456789abcdef0123456789abcdef0",
        ] {
            assert!(Id::read(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_address_stays_and_the_secret_changes() {
        let folder = std::env::temp_dir().join(format!("orcargo-webhook-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("orcargo.yaml");
        let text =
            "version: 1\nname: blog\nenvironments:\n  default:\n    compose_file: compose.yaml\n";
        std::fs::write(&file, text).unwrap();
        let host = Host::new(folder.clone());
        let stack = crate::config::load(&file, None).unwrap();

        assert!(of(&stack, &host).unwrap().is_none());
        // Nothing sends one to an app without a Git server.
        assert!(matches!(
            set(&stack, &host, &Sign::New),
            Err(WebhookError::Follow(FollowError::NoServer))
        ));
        let address = "https://git.example.com/app.git".parse().unwrap();
        Source::keep(&stack, &host, address, None, &Access::Open).unwrap();
        let first = set(&stack, &host, &Sign::New).unwrap();
        assert_eq!(first.secret.expose().len(), 64);
        let mode = std::fs::metadata(path(&stack))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        let token = |text: &str| Sign::Token(text.as_bytes().to_vec().into());
        for bad in [
            "short",
            "with a space in the middle",
            "whsec_not base64 at all",
            "whsec_====!!!!====!!!!",
        ] {
            assert!(
                matches!(set(&stack, &host, &token(bad)), Err(WebhookError::Token)),
                "{bad}"
            );
        }
        let second = set(&stack, &host, &token("whsec_c2VjcmV0IG9mIGEgdGVzdA==")).unwrap();
        assert_eq!(second.id, first.id);
        let read = of(&stack, &host).unwrap().unwrap();
        assert_eq!(read.secret.expose(), b"whsec_c2VjcmV0IG9mIGEgdGVzdA==");

        take_away(&stack, &host).unwrap();
        assert!(of(&stack, &host).unwrap().is_none());
        assert_ne!(set(&stack, &host, &Sign::New).unwrap().id, first.id);
        // What cannot be read says nothing of what it holds.
        std::fs::write(path(&stack), "{\"id\":\"secret-text\"}").unwrap();
        let why = of(&stack, &host).unwrap_err().to_string();
        assert!(!why.contains("secret-text"), "{why}");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
