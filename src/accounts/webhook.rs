//! The webhook of an app from the page: where it answers, and what its messages are signed with. The secret is in the one
//! answer that made it, and in no other, no refusal and no line of the activity.

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::api::{bad, read, text};
use super::git::follow_refusal;
use super::Accounts;
use crate::follow::FollowError;
use crate::gateway;
use crate::git::Source;
use crate::panel::{refuse, Refusal};
use crate::people::SessionId;
use crate::store::{Number, What};
use crate::webhook::{self, Sign, WebhookError};

type Answer = Result<String, Refusal>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    on: bool,
    /// The signing token that the Git server made; without it a secret is made here.
    token: Option<String>,
}

#[derive(Serialize)]
struct Shown {
    webhook: Option<Reached>,
}

#[derive(Serialize)]
struct Reached {
    /// One for each public name of the app.
    addresses: Vec<String>,
    /// What is missing before a message gets through, one thing each.
    missing: Vec<String>,
}

#[derive(Serialize)]
struct Set {
    /// The secret that was made now. It is not shown again.
    secret: Option<String>,
}

fn unusable(error: &dyn std::fmt::Display) -> Refusal {
    // Names files of this machine.
    eprintln!("orcargo: {error}");
    refuse(
        StatusCode::INTERNAL_SERVER_ERROR,
        "something is wrong on this machine; the log of the panel says what",
    )
}

fn refusal(error: &WebhookError) -> Refusal {
    match error {
        WebhookError::Follow(error) => follow_refusal(error),
        WebhookError::Token => bad(error),
        WebhookError::File(_) => unusable(error),
    }
}

impl Accounts {
    /// Where the Git server of an app says that there is a new commit.
    pub(super) fn webhook_of(&self, number: Number) -> Answer {
        let stack = self.app_of_code(number)?;
        let machine = self.messenger.as_ref();
        let found = webhook::of(&stack, machine).map_err(|error| refusal(&error))?;
        let reached = found
            .map(|found| gateway::webhook_ways(&stack, machine, &self.data, &found.id))
            .transpose()
            .map_err(|error| unusable(&error))?;
        text(&Shown {
            webhook: reached.map(|ways| Reached {
                addresses: ways.addresses,
                missing: ways.missing,
            }),
        })
    }

    /// Gives an app a webhook, or its webhook another secret, or takes it away.
    pub(super) fn set_webhook(&self, by: SessionId, number: Number, body: &str) -> Answer {
        self.may_edit(by, number)?;
        let Wanted { on, token } = read(body)?;
        let sign = token.map_or(Sign::New, |token| Sign::Token(token.into_bytes().into()));
        let stack = self.app_of_code(number)?;
        let machine = self.messenger.as_ref();
        if on {
            // Before it is written down: what cannot be done is no act.
            let source = Source::of(&stack, machine).map_err(FollowError::from);
            if source.map_err(|error| follow_refusal(&error))?.is_none() {
                return Err(follow_refusal(&FollowError::NoServer));
            }
            webhook::check(&sign).map_err(|error| refusal(&error))?;
        }
        let word = if on { "on" } else { "off" };
        let about = format!("{number}: {} {}, {word}", stack.name, stack.environment);
        // Asked again: the role or the session can have gone meanwhile.
        self.change(|change, now| {
            let asker = change.may_edit_app(by, now)?;
            Ok(change.record(now, Some(&asker), What::Webhook, &about)?)
        })?;
        if !on {
            webhook::take_away(&stack, machine).map_err(|error| refusal(&error))?;
            return text(&Set { secret: None });
        }
        let made = webhook::set(&stack, machine, &sign).map_err(|error| refusal(&error))?;
        text(&Set {
            secret: matches!(sign, Sign::New)
                .then(|| String::from_utf8_lossy(made.secret.expose()).into_owned()),
        })
    }
}
