//! Whom the panel tells of problems in the apps it made.
//!
//! This module does no work on files or the network. [`crate::store`] keeps the sealed value, and
//! [`crate::accounts`] answers the addresses about it.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::alert_webhook::{self, NotSent, Receiver};
use crate::destinations::Destinations;
use crate::mail::{MailNotSent, NotAPost, Post};
use crate::people::Moment;
use crate::secret::{Place, SealError, Secret, Vault};
use crate::telegram::{self, Chat, Why};

/// Where the sealed destination is kept.
const PLACE: Place = Place::new("alert_destination", "sealed", 1);
/// A token of Telegram has about 46 characters.
const LONGEST_TOKEN: usize = 128;

/// Why what was sent cannot be a destination. No sentence holds what was sent.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum NotADestination {
    /// The token cannot be one of Telegram.
    #[error(
        "this is not a bot token: give the whole text that BotFather showed, a number, a colon, \
         and letters, digits, `_` and `-`"
    )]
    Token,
    /// The chat is neither a number nor the name of a channel.
    #[error(
        "this is not a chat: give its number, which begins with a minus sign for a group, or the \
         name of a public channel beginning with @"
    )]
    Chat,
}

/// The bot and the chat. Neither is ever shown.
pub(crate) struct Destination {
    token: String,
    chat: String,
}

impl fmt::Debug for Destination {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Destination([hidden])")
    }
}

impl Destination {
    /// Reads what a person typed, once. Spaces around either are of the copying.
    ///
    /// # Errors
    /// When the bot token or chat cannot be used.
    pub(crate) fn parse(token: &str, chat: &str) -> Result<Self, NotADestination> {
        let (token, chat) = (token.trim(), chat.trim());
        let number = token.split_once(':').map_or("", |(number, _)| number);
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if token.len() > LONGEST_TOKEN || !digits(number) || !telegram::is_token(token) {
            return Err(NotADestination::Token);
        }
        let channel = chat.strip_prefix('@').is_some_and(|name| {
            (5..=32).contains(&name.len())
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
        let plain = chat.strip_prefix('-').unwrap_or(chat);
        let numbered = digits(plain) && plain.len() <= 20;
        if !channel && !numbered {
            return Err(NotADestination::Chat);
        }
        Ok(Self {
            token: token.to_owned(),
            chat: chat.to_owned(),
        })
    }
}

/// All destinations as written inside the sealed row.
#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Kept {
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The signed receiver, when set.
    pub(crate) webhook: Option<Webhook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The mail destination, when set.
    pub(crate) email: Option<Email>,
}

/// The signed receiver and when it was set.
#[derive(Deserialize, Serialize)]
pub(crate) struct Webhook {
    url: String,
    secret: String,
    /// When this destination was set.
    pub(crate) since: u64,
}

/// The mail settings and when they were set.
#[derive(Deserialize, Serialize)]
pub(crate) struct Email {
    server: String,
    user: String,
    password: String,
    from: String,
    to: Vec<String>,
    /// When this destination was set.
    pub(crate) since: u64,
}

macro_rules! hidden_debug {
    ($($kind:ident),+ $(,)?) => {$(
        impl fmt::Debug for $kind {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($kind), "([hidden])"))
            }
        }
    )+}
}
hidden_debug!(Kept, Webhook, Email);

impl Webhook {
    /// Holds the address and signing secret before sealing.
    #[must_use]
    pub(crate) fn new(url: String, secret: String, since: Moment) -> Self {
        Self {
            url,
            secret,
            since: since.0,
        }
    }

    /// Checks the address and signing secret before use.
    ///
    /// # Errors
    /// When the address or secret cannot be used.
    pub(crate) fn receiver(&self) -> Result<Receiver, alert_webhook::NotAReceiver> {
        Receiver::new(&self.url, &self.secret, alert_webhook::public_only)
    }
}

impl Email {
    /// Holds the mail settings before sealing.
    #[must_use]
    pub(crate) fn new(
        server: String,
        user: String,
        password: String,
        from: String,
        to: Vec<String>,
        since: Moment,
    ) -> Self {
        Self {
            server,
            user,
            password,
            from,
            to,
            since: since.0,
        }
    }

    /// Checks the mail settings before use.
    ///
    /// # Errors
    /// When a setting cannot be used.
    pub(crate) fn post(&self) -> Result<Post, NotAPost> {
        let to: Vec<_> = self.to.iter().map(String::as_str).collect();
        let user = (!self.user.is_empty()).then_some(self.user.as_str());
        let password = (!self.password.is_empty()).then_some(self.password.as_str());
        Post::new(&self.server, user, password, &self.from, &to)
    }
}

impl Kept {
    /// Opens and checks every destination before using any of them.
    #[must_use]
    pub(crate) fn open(vault: &Vault, sealed: &[u8], since: Moment) -> Option<Self> {
        let packed = vault.open(PLACE, sealed).ok()?;
        let mut row: Self = serde_json::from_slice(packed.expose()).ok()?;
        match (&row.token, &row.chat) {
            (Some(token), Some(chat)) => {
                let checked = Destination::parse(token, chat).ok()?;
                let since = Moment(row.since.unwrap_or(since.0));
                row.set_chat(checked, since);
            }
            (None, None) => row.since = None,
            _ => return None,
        }
        if let Some(webhook) = &row.webhook {
            webhook.receiver().ok()?;
        }
        if let Some(email) = &row.email {
            email.post().ok()?;
        }
        Some(row)
    }

    /// Seals the destinations for storage.
    ///
    /// # Errors
    /// When the destinations cannot be encoded or sealed.
    pub(crate) fn seal(&self, vault: &Vault) -> Result<Vec<u8>, SealError> {
        let packed = serde_json::to_vec(self).map_err(|_| SealError::Seal)?;
        vault.seal(PLACE, &Secret::from(packed))
    }

    /// Replaces the chat and records its own time.
    pub(crate) fn set_chat(&mut self, chat: Destination, since: Moment) {
        self.token = Some(chat.token);
        self.chat = Some(chat.chat);
        self.since = Some(since.0);
    }

    /// Removes the chat and says whether there was one.
    pub(crate) fn remove_chat(&mut self) -> bool {
        self.chat = None;
        self.since = None;
        self.token.take().is_some()
    }

    /// When the chat was set, if present.
    #[must_use]
    pub(crate) fn chat_since(&self) -> Option<u64> {
        self.since
    }

    /// Whether the row has at least one destination.
    #[must_use]
    pub(crate) fn any(&self) -> bool {
        self.chat.is_some() || self.webhook.is_some() || self.email.is_some()
    }

    /// Takes the destinations for a watcher.
    #[must_use]
    pub(crate) fn destinations(self) -> Option<Destinations> {
        let chat = match (self.token, self.chat) {
            (Some(token), Some(chat)) => Some(Chat::direct(token, chat)?),
            _ => None,
        };
        let webhook = self
            .webhook
            .as_ref()
            .map(Webhook::receiver)
            .transpose()
            .ok()?;
        let mail = self.email.as_ref().map(Email::post).transpose().ok()?;
        Some(Destinations {
            chat,
            webhook,
            mail,
        })
    }
}

/// The remedy when a destination cannot be edited.
pub(crate) const CANNOT_EDIT: &str =
    "The stored destinations cannot be opened with the key of this panel. Set the chat again, or remove it, first.";

/// What to do before testing a missing webhook.
pub(crate) const NO_WEBHOOK: (&str, &str) = ("not_set", "Set a webhook address before testing it.");
/// What to do before testing a missing email destination.
pub(crate) const NO_EMAIL: (&str, &str) = (
    "not_set",
    "Set the mail server and addresses before testing email.",
);
/// What to do when the sealed destinations cannot be read.
pub(crate) const UNREADABLE_DESTINATIONS: (&str, &str) = ("unreadable", CANNOT_EDIT);

/// The reason and advice for a failed webhook test.
#[must_use]
pub(crate) fn webhook_advice(error: &NotSent) -> (&'static str, &'static str) {
    let advice = match error {
        NotSent::NoCurl => "Install the program `curl` on this machine and test again.",
        NotSent::NoAnswer => "Check that this machine can reach the receiver over HTTPS.",
        NotSent::Redirected(_) => "Set the address that accepts the webhook directly.",
        NotSent::Refused(_) => {
            "Check that the receiver accepts signed alert requests at this address."
        }
        NotSent::Unsigned => {
            "Set the webhook again and give the new signing secret to the receiver."
        }
    };
    (error.word(), advice)
}

/// The reason and advice for a failed mail test.
#[must_use]
pub(crate) fn email_advice(error: &MailNotSent) -> (&'static str, &'static str) {
    let advice = match error {
        MailNotSent::NoCurl => "Install the program `curl` on this machine and test again.",
        MailNotSent::NoSmtp => "Use a build of `curl` that supports SMTP.",
        MailNotSent::WrongLogin => "Check the mail server user and password.",
        MailNotSent::NoTls => {
            "Check that the mail server supports TLS and has a valid certificate."
        }
        MailNotSent::NoNetwork => "Check that this machine can reach the mail server.",
        MailNotSent::Refused => {
            "Check that the mail server accepts the sender and recipient addresses."
        }
    };
    (error.word(), advice)
}

/// The text of the test message. It names nobody.
pub(crate) const TEST: &str =
    "Orcargo\nThis is a test. Problems of the apps made in the panel are told here.";

/// A word for the page, and what to do next, in plain words. Neither holds anything of what
/// Telegram or `curl` said.
pub(crate) const fn advice(why: Why) -> (&'static str, &'static str) {
    match why {
        Why::WrongToken => (
            "wrong_token",
            "Telegram does not know a bot with this token. Copy the token again from BotFather \
             and set it here; a token that was revoked there no longer works.",
        ),
        Why::WrongChat => (
            "wrong_chat",
            "Telegram finds no such chat for this bot. Check the chat number: for a group it \
             begins with a minus sign. Then write one message to the bot, or add it to the \
             group, and test again.",
        ),
        Why::NotStarted => (
            "not_started",
            "The bot may not write first. Open the bot in Telegram, press Start or write one \
             message to it, and test again.",
        ),
        Why::Blocked => (
            "blocked",
            "The bot is blocked in this chat. Unblock it in Telegram, press Start, and test again.",
        ),
        Why::NotAMember => (
            "not_a_member",
            "The bot is not in this group or channel. Add it there, in a channel as an \
             administrator, and test again.",
        ),
        Why::Moved => (
            "moved",
            "The group became a supergroup and has a new number. Find the new chat number and \
             set it here.",
        ),
        Why::TooMany => (
            "too_many",
            "Telegram wants fewer messages for now. Wait a minute and test again.",
        ),
        Why::NoNetwork => (
            "no_network",
            "This machine cannot reach api.telegram.org. Check its network, its DNS and its \
             firewall, then test again.",
        ),
        Why::NoCurl => (
            "no_curl",
            "The program `curl` is not installed on this machine. Install it, then test again.",
        ),
        Why::NoChat => (
            "not_set",
            "Nobody is told yet. Set a bot token and a chat first.",
        ),
        Why::Other => (
            "other",
            "Telegram refused the message. The log of the panel says what it answered.",
        ),
    }
}

/// The same for a destination that is kept and cannot be opened.
pub(crate) const UNREADABLE: (&str, &str) = (
    "unreadable",
    "The stored bot and chat cannot be opened with the key of this panel. Set them again.",
);

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "123456:invented-Token_0";

    #[test]
    fn only_what_can_be_a_bot_and_a_chat_is_taken() {
        for chat in ["42", "-1001234567890", "@a_channel", " -42 "] {
            assert!(Destination::parse(TOKEN, chat).is_ok(), "{chat}");
        }
        for chat in ["", "-", "4 2", "@abc", "@with space", "1e3", "--5", "x"] {
            let refused = Destination::parse(TOKEN, chat).unwrap_err();
            assert_eq!(refused, NotADestination::Chat, "{chat}");
        }
        let long = format!("1:{}", "x".repeat(LONGEST_TOKEN));
        for token in ["", "no-colon", ":x", "x:y", "12:ab/../x", "12:a b", &long] {
            let refused = Destination::parse(token, "42").unwrap_err();
            assert_eq!(refused, NotADestination::Token, "{token}");
        }
    }

    #[test]
    fn a_sealed_destination_opens_with_its_key_only_and_nothing_shows_it() {
        #[derive(Deserialize, Serialize)]
        struct Old {
            token: String,
            chat: String,
        }
        let vault = Vault::random().unwrap();
        let old = Old {
            token: TOKEN.to_owned(),
            chat: "-42".to_owned(),
        };
        let sealed = vault
            .seal(PLACE, &serde_json::to_vec(&old).unwrap().into())
            .unwrap();
        let mut row = Kept::open(&vault, &sealed, Moment(42)).unwrap();
        assert_eq!(row.chat_since(), Some(42));
        row.webhook = Some(Webhook::new(
            "https://hooks.example.com/path".to_owned(),
            "invented signing key".to_owned(),
            Moment(43),
        ));
        let sealed = row.seal(&vault).unwrap();
        assert_eq!(format!("{row:?}"), "Kept([hidden])");
        let holds = |text: &str| sealed.windows(text.len()).any(|at| at == text.as_bytes());
        assert!(!holds(TOKEN) && !holds("invented") && !holds("example.com"));
        let opened = vault.open(PLACE, &sealed).unwrap();
        let decoded: Old = serde_json::from_slice(opened.expose()).unwrap();
        assert!(decoded.token == old.token && decoded.chat == old.chat);
        assert!(Kept::open(&vault, &sealed, Moment(50))
            .unwrap()
            .destinations()
            .unwrap()
            .chat
            .is_some());
        assert!(Kept::open(&Vault::random().unwrap(), &sealed, Moment(42)).is_none());
        assert!(Kept::open(&vault, b"not sealed", Moment(42)).is_none());
    }

    #[test]
    fn every_reason_has_its_own_word_and_no_advice_names_a_secret() {
        let all = [
            Why::WrongToken,
            Why::WrongChat,
            Why::NotStarted,
            Why::Blocked,
            Why::NotAMember,
            Why::Moved,
            Why::TooMany,
            Why::NoNetwork,
            Why::NoCurl,
            Why::NoChat,
            Why::Other,
        ];
        let words: std::collections::BTreeSet<_> = all.iter().map(|why| advice(*why).0).collect();
        assert_eq!(words.len(), all.len());
        assert!(!words.contains(UNREADABLE.0));
    }
}
