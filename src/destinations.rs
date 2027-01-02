//! Destinations of the alerts for a stack.

use thiserror::Error;

use crate::alert_webhook::{self, NotAReceiver, Receiver};
use crate::config::{EmailConfig, WatchConfig};
use crate::mail::{self, NotAPost, Post};
use crate::settings::Settings;
use crate::telegram::{Chat, ChatError};

/// Why an alert destination could not be read from the settings.
#[derive(Debug, Error)]
pub enum DestinationError {
    /// A setting was absent or empty.
    #[error("the setting `{0}` is missing or empty in the env file")]
    Missing(String),
    /// A setting could not be used.
    #[error("`{setting}`: {reason}")]
    Invalid {
        /// The name of the setting.
        setting: String,
        /// Why the setting could not be used.
        reason: String,
    },
    /// The chat settings could not be used.
    #[error(transparent)]
    Chat(#[from] ChatError),
}

/// Whom a watcher tells.
#[derive(Debug, Default)]
pub struct Destinations {
    pub(crate) chat: Option<Chat>,
    pub(crate) webhook: Option<Receiver>,
    pub(crate) mail: Option<Post>,
}

impl Destinations {
    /// Only this chat, or nobody.
    #[must_use]
    pub fn chat(chat: Option<Chat>) -> Self {
        Self {
            chat,
            ..Self::default()
        }
    }

    /// From the settings of a stack and its env file.
    pub(crate) fn of_stack(
        config: &WatchConfig,
        settings: Settings,
    ) -> Result<Self, DestinationError> {
        let webhook = config
            .webhook
            .as_ref()
            .map(|webhook| {
                let url = value(&settings, &webhook.url_setting)?;
                let secret = value(&settings, &webhook.secret_setting)?;
                Receiver::new(url, secret, alert_webhook::allowed_url).map_err(|error| {
                    let setting = match error {
                        NotAReceiver::Url => &webhook.url_setting,
                        NotAReceiver::Secret => &webhook.secret_setting,
                    };
                    invalid(setting, &error)
                })
            })
            .transpose()?;
        let mail = config
            .email
            .as_ref()
            .map(|email| post(email, &settings))
            .transpose()?;
        let chat = config
            .telegram
            .as_ref()
            .map(|telegram| Chat::new(telegram, settings))
            .transpose()?;
        Ok(Self {
            chat,
            webhook,
            mail,
        })
    }

    /// Whether anybody is told.
    #[must_use]
    pub fn any(&self) -> bool {
        self.chat.is_some() || self.webhook.is_some() || self.mail.is_some()
    }
}

fn value<'a>(settings: &'a Settings, name: &str) -> Result<&'a str, DestinationError> {
    settings
        .get(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DestinationError::Missing(name.to_owned()))
}

fn invalid(name: &str, error: &impl std::fmt::Display) -> DestinationError {
    DestinationError::Invalid {
        setting: name.to_owned(),
        reason: error.to_string(),
    }
}

fn post(email: &EmailConfig, settings: &Settings) -> Result<Post, DestinationError> {
    let user = email
        .user_setting
        .as_deref()
        .map(|name| value(settings, name))
        .transpose()?;
    let password = email
        .password_setting
        .as_deref()
        .map(|name| value(settings, name))
        .transpose()?;
    let server = value(settings, &email.server_setting)?;
    let from = value(settings, &email.from_setting)?;
    let to = mail::recipients(value(settings, &email.to_setting)?);
    Post::new(server, user, password, from, &to).map_err(|error| {
        if error == NotAPost::Login {
            let names = match (&email.user_setting, &email.password_setting) {
                (Some(user), Some(password)) => format!("{user}` and `{password}"),
                (Some(name), None) | (None, Some(name)) => name.to_owned(),
                (None, None) => email.server_setting.clone(),
            };
            return invalid(&names, &error);
        }
        let name = match error {
            NotAPost::Server | NotAPost::Login => &email.server_setting,
            NotAPost::From => &email.from_setting,
            NotAPost::To => &email.to_setting,
        };
        invalid(name, &error)
    })
}
