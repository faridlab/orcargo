//! The panel's alert settings and test messages.

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::api::{bad, nothing, read, session, text, Done, Request};
use super::Accounts;
use crate::alert_webhook;
use crate::alerts::{self, Destination, Email, Kept, Webhook};
use crate::destinations::Destinations;
use crate::http::Endpoint;
use crate::mail::{Mail, NotAPost};
use crate::notice::Notice;
use crate::panel::{refuse, unknown, Refusal};
use crate::people::Moment;
use crate::store::{AlertEdit, What};
use crate::telegram::Why;

type Answer = Result<String, Refusal>;
type Advice = (&'static str, &'static str);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chat,
    Webhook,
    Email,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Chat => "telegram",
            Self::Webhook => "webhook",
            Self::Email => "email",
        }
    }

    fn missing(self) -> Advice {
        match self {
            Self::Chat => alerts::advice(Why::NoChat),
            Self::Webhook => alerts::NO_WEBHOOK,
            Self::Email => alerts::NO_EMAIL,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChatInput {
    token: String,
    chat: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WebhookInput {
    url: String,
}

#[derive(Serialize)]
struct SigningSecret {
    secret: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmailInput {
    server: String,
    user: String,
    password: String,
    from: String,
    to: Vec<String>,
}

impl EmailInput {
    fn at(self, now: Moment) -> Email {
        Email::new(
            self.server,
            self.user,
            self.password,
            self.from,
            self.to,
            now,
        )
    }
}

#[derive(Serialize)]
struct Part {
    set: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<u64>,
}

impl Part {
    fn of(since: Option<u64>) -> Self {
        Self {
            set: since.is_some(),
            since,
        }
    }
}

#[derive(Serialize)]
struct State {
    set: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    readable: Option<bool>,
    webhook: Part,
    email: Part,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Tested {
    Sent {
        sent: bool,
    },
    NotSent {
        sent: bool,
        reason: &'static str,
        advice: &'static str,
    },
}

fn test_answer(result: Result<(), Advice>) -> Answer {
    text(&match result {
        Ok(()) => Tested::Sent { sent: true },
        Err((reason, advice)) => Tested::NotSent {
            sent: false,
            reason,
            advice,
        },
    })
}

fn unusable(error: &impl std::fmt::Display) -> Refusal {
    eprintln!("orcargo: {error}");
    refuse(
        StatusCode::INTERNAL_SERVER_ERROR,
        "something is wrong on this machine; the log of the panel says what",
    )
}

fn mail_input(body: &str) -> Result<EmailInput, Refusal> {
    read(body).map_err(|otherwise| {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
            return otherwise;
        };
        for (key, field) in [
            ("server", "`server`"),
            ("user", "the login"),
            ("password", "the login"),
            ("from", "`from`"),
        ] {
            if value.get(key).and_then(serde_json::Value::as_str).is_none() {
                return bad(&format!("{field} must be text"));
            }
        }
        if !value
            .get("to")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|to| to.iter().all(serde_json::Value::is_string))
        {
            return bad(&"`to` must be a list of addresses");
        }
        otherwise
    })
}

impl Accounts {
    /// The destinations of the apps and of the panel itself.
    ///
    /// # Errors
    /// When the database cannot be read or the destinations cannot be opened.
    pub(crate) fn alert_destinations(&self) -> Result<Destinations, String> {
        let kept = self
            .with(|store| store.alert_destination())
            .map_err(|error| error.to_string())?;
        let Some(kept) = kept else {
            return Ok(Destinations::default());
        };
        Kept::open(&self.vault, &kept.sealed, kept.since)
            .and_then(Kept::destinations)
            .ok_or_else(|| alerts::CANNOT_EDIT.to_owned())
    }

    /// Answers the addresses about the alert destinations.
    pub(super) fn alerts(&self, request: &Request<'_>) -> Answer {
        match request.endpoint {
            Endpoint::Alerts => self.alert_state(),
            Endpoint::SetAlerts => self.set_chat(request),
            Endpoint::SetAlertWebhook => self.set_alert_webhook(request),
            Endpoint::SetAlertEmail => self.set_alert_email(request),
            Endpoint::RemoveAlerts => self.remove_alert(request, Kind::Chat),
            Endpoint::RemoveAlertWebhook => self.remove_alert(request, Kind::Webhook),
            Endpoint::RemoveAlertEmail => self.remove_alert(request, Kind::Email),
            Endpoint::TestAlerts => self.test_alert(request, Kind::Chat),
            Endpoint::TestAlertWebhook => self.test_alert(request, Kind::Webhook),
            Endpoint::TestAlertEmail => self.test_alert(request, Kind::Email),
            _ => Err(unknown()),
        }
    }

    fn alert_state(&self) -> Answer {
        let kept = self
            .with(|store| store.alert_destination())
            .map_err(|error| unusable(&error))?;
        let row = kept
            .as_ref()
            .and_then(|kept| Kept::open(&self.vault, &kept.sealed, kept.since));
        let unreadable = kept.is_some() && row.is_none();
        let since = row.as_ref().and_then(Kept::chat_since).or_else(|| {
            kept.as_ref()
                .filter(|_| unreadable)
                .map(|kept| kept.since.0)
        });
        text(&State {
            set: since.is_some(),
            kind: since.map(|_| Kind::Chat.name()),
            since,
            readable: since.map(|_| !unreadable),
            webhook: Part::of(
                row.as_ref()
                    .and_then(|row| row.webhook.as_ref())
                    .map(|webhook| webhook.since),
            ),
            email: Part::of(
                row.as_ref()
                    .and_then(|row| row.email.as_ref())
                    .map(|email| email.since),
            ),
        })
    }

    fn confirm_alert_edit(
        &self,
        request: &Request<'_>,
    ) -> Result<crate::people::SessionId, Refusal> {
        let by = session(request.caller)?;
        self.change(|change, now| change.may_set_alerts(by, now).map(drop))?;
        Ok(by)
    }

    fn set_chat(&self, request: &Request<'_>) -> Answer {
        let by = self.confirm_alert_edit(request)?;
        let input: ChatInput = read(request.body)?;
        let chat = Destination::parse(&input.token, &input.chat).map_err(|error| bad(&error))?;
        self.edit_alert(by, Kind::Chat, What::AlertsSet, |row, now| {
            row.set_chat(chat, now);
            Ok((true, ()))
        })?;
        text(&Done {})
    }

    fn set_alert_webhook(&self, request: &Request<'_>) -> Answer {
        let by = self.confirm_alert_edit(request)?;
        let answer = self.edit_alert(by, Kind::Webhook, What::AlertsSet, |row, now| {
            let input: WebhookInput =
                read(request.body).map_err(|_| bad(&"give a webhook address in `url`"))?;
            if !alert_webhook::public_only(&input.url) {
                return Err(bad(&"the webhook address must start with https:// and not lead to this machine or a private network"));
            }
            let secret = alert_webhook::new_secret().map_err(|error| unusable(&error))?;
            row.webhook = Some(Webhook::new(input.url, secret.clone(), now));
            Ok((true, SigningSecret { secret }))
        })?;
        text(&answer)
    }

    fn set_alert_email(&self, request: &Request<'_>) -> Answer {
        let by = self.confirm_alert_edit(request)?;
        self.edit_alert(by, Kind::Email, What::AlertsSet, |row, now| {
            let email = mail_input(request.body)?.at(now);
            email.post().map_err(|error| {
                let field = match error {
                    NotAPost::Server => "`server`",
                    NotAPost::Login => "the login",
                    NotAPost::From => "`from`",
                    NotAPost::To => "`to`",
                };
                bad(&format!("{field}: {error}"))
            })?;
            row.email = Some(email);
            Ok((true, ()))
        })?;
        text(&Done {})
    }

    fn remove_alert(&self, request: &Request<'_>, kind: Kind) -> Answer {
        let by = self.confirm_alert_edit(request)?;
        self.edit_alert(by, kind, What::AlertsRemoved, |row, _| {
            nothing(request.body)?;
            let removed = match kind {
                Kind::Chat => row.remove_chat(),
                Kind::Webhook => row.webhook.take().is_some(),
                Kind::Email => row.email.take().is_some(),
            };
            Ok((removed, ()))
        })?;
        text(&Done {})
    }

    fn edit_alert<T>(
        &self,
        by: crate::people::SessionId,
        kind: Kind,
        what: What,
        edit: impl FnOnce(&mut Kept, Moment) -> Result<(bool, T), Refusal>,
    ) -> Result<T, Refusal> {
        self.change(|change, now| {
            change.edit_alert_destination(by, now, kind.name(), what, |kept| {
                let (mut row, repair) = match kept {
                    Some(kept) => match Kept::open(&self.vault, &kept.sealed, kept.since) {
                        Some(row) => (row, false),
                        None if kind == Kind::Chat => (Kept::default(), true),
                        None => return Err(refuse(StatusCode::CONFLICT, alerts::CANNOT_EDIT)),
                    },
                    None => (Kept::default(), false),
                };
                let (changed, answer) = edit(&mut row, now)?;
                let update = if !changed && !repair {
                    AlertEdit::Keep
                } else if row.any() {
                    AlertEdit::Write(row.seal(&self.vault).map_err(|error| unusable(&error))?)
                } else {
                    AlertEdit::Remove
                };
                Ok((update, answer))
            })
        })?
    }

    fn test_alert(&self, request: &Request<'_>, kind: Kind) -> Answer {
        let by = session(request.caller)?;
        nothing(request.body)?;
        let kept = self.change(|change, now| change.begin_alert_test(by, now, kind.name()))?;
        let Some(kept) = kept else {
            return test_answer(Err(kind.missing()));
        };
        let Some(to) =
            Kept::open(&self.vault, &kept.sealed, kept.since).and_then(Kept::destinations)
        else {
            return test_answer(Err(if kind == Kind::Chat {
                alerts::UNREADABLE
            } else {
                alerts::UNREADABLE_DESTINATIONS
            }));
        };
        test_answer(self.send_alert_test(&to, kind))
    }

    fn send_alert_test(&self, to: &Destinations, kind: Kind) -> Result<(), Advice> {
        let machine = self.messenger.as_ref();
        match kind {
            Kind::Chat => to
                .chat
                .as_ref()
                .ok_or_else(|| kind.missing())?
                .send(machine, alerts::TEST)
                .map_err(|error| {
                    eprintln!("orcargo: the test message of the alerts was not sent: {error}");
                    alerts::advice(error.why())
                }),
            Kind::Webhook => {
                let receiver = to.webhook.as_ref().ok_or_else(|| kind.missing())?;
                let time = machine.now();
                let notice = Notice::Test;
                let id = notice.new_id("orcargo", "panel", time);
                let body = notice.body("orcargo", "panel", time, &id);
                receiver
                    .send(machine, &id, &body.to_string())
                    .map_err(|error| {
                        eprintln!("orcargo: the webhook test was not sent: {error}");
                        alerts::webhook_advice(&error)
                    })
            }
            Kind::Email => {
                let post = to.mail.as_ref().ok_or_else(|| kind.missing())?;
                let time = machine.now();
                let id = Notice::Test.new_id("orcargo", "panel", time);
                let lines: Vec<_> = alerts::TEST.lines().skip(1).map(str::to_owned).collect();
                post.send(
                    machine,
                    &Mail {
                        title: "Orcargo",
                        lines: &lines,
                        time,
                        id: &id,
                    },
                )
                .map_err(|error| {
                    eprintln!("orcargo: the email test was not sent: {error}");
                    alerts::email_advice(&error)
                })
            }
        }
    }
}
