//! What an app from code says about itself, from the page: where it keeps its data, what runs before a start, and which
//! page says that it works.

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::api::{bad, nothing, read, session, text, Request};
use super::Accounts;
use crate::code_app::{Before, Entries, EntryError, HealthPage};
use crate::code_file::Start;
use crate::machine::Machine;
use crate::panel::{refuse, Panel, Refusal};
use crate::store::{AccessError, Number};
use crate::update::{self, UpdateError};

type Answer = Result<String, Refusal>;

/// The answers as the page sends and reads them; `null` is none. They are checked apart from the shape of the request,
/// so that the page can say which one cannot be used.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Answers {
    data: Option<String>,
    before: Option<String>,
    health: Option<String>,
}

/// What the page sends to change them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    entries: Answers,
    /// What the page showed before, so that a change of somebody else is not written over.
    was: Answers,
}

#[derive(Serialize)]
struct Shown {
    #[serde(flatten)]
    now: Answers,
    /// What a move of the data was bringing when it was cut off. Nothing starts the app until it is sent again.
    moving: Option<Answers>,
    /// The answers of the version named in the env file, when they could be read.
    code: Option<CodeAnswers>,
}

#[derive(Serialize)]
struct CodeAnswers {
    start: Option<Start>,
    before: Option<Before>,
    health: Option<HealthPage>,
}

impl TryFrom<Answers> for Entries {
    type Error = EntryError;

    fn try_from(answers: Answers) -> Result<Self, EntryError> {
        Ok(Self {
            data: answers.data.map(TryInto::try_into).transpose()?,
            before: answers.before.map(TryInto::try_into).transpose()?,
            health: answers.health.map(TryInto::try_into).transpose()?,
        })
    }
}

impl From<Entries> for Answers {
    fn from(entries: Entries) -> Self {
        Self {
            data: entries.data.map(Into::into),
            before: entries.before.map(Into::into),
            health: entries.health.map(Into::into),
        }
    }
}

/// What a new app says about itself; nothing when the request does not say it.
pub(super) fn given(answers: Option<Answers>) -> Result<Entries, Refusal> {
    answers
        .unwrap_or_default()
        .try_into()
        .map_err(|error: EntryError| bad(&error))
}

fn unread(error: &UpdateError) -> Refusal {
    if matches!(error, UpdateError::Entries(_)) {
        return refuse(StatusCode::CONFLICT, error.to_string());
    }
    // Names files of this machine.
    eprintln!("orcargo: {error}");
    refuse(
        StatusCode::SERVICE_UNAVAILABLE,
        "the files of this app cannot be read; the log of the panel says why",
    )
}

impl Accounts {
    /// What an app says about itself now.
    pub(super) fn entries(&self, request: &Request<'_>, number: Number) -> Answer {
        nothing(request.body)?;
        let stack = self.app_of_code(number)?;
        let machine = self.messenger.as_ref();
        let now = update::entries(&stack, machine).map_err(|error| unread(&error))?;
        let code = match update::code_for_version(&stack, machine, None) {
            Ok(Some((_, runtime))) => Some(CodeAnswers {
                start: runtime.start,
                before: runtime.before,
                health: runtime.health,
            }),
            Ok(None) | Err(_) => None,
        };
        text(&Shown {
            now: now.into(),
            moving: update::moving_to(&stack, machine).map(Into::into),
            code,
        })
    }

    /// Begins to change that. It can move the data of the app, so it is a change as any other.
    pub(super) fn set_entries<M: Machine + Sync>(
        &self,
        panel: &Panel<M>,
        request: &Request<'_>,
        number: Number,
    ) -> Answer {
        let by = session(request.caller)?;
        // Before the body is read: who may not, or has to give the password, learns nothing.
        let actor = self.change(|change, now| {
            let actor = change.may_edit_app(by, now)?;
            if !change.managed_app(number)? {
                return Err(AccessError::NotFound);
            }
            Ok(actor)
        })?;
        let Edit { entries, was } = read(request.body)?;
        let (entries, was) = (given(Some(entries))?, given(Some(was))?);
        let stack = self.app_of_code(number)?;
        let machine = self.messenger.as_ref();
        // Said before anything is written down. The change decides it again under the lock.
        let now = update::entries(&stack, machine).map_err(|error| unread(&error))?;
        if now != was {
            return Err(unread(&EntryError::Meanwhile.into()));
        }
        if now.data.is_some() && entries.data.is_none() {
            return Err(bad(&update::KEEPS_ITS_FOLDER));
        }
        let id = panel.set_entries(&stack, machine, &actor, entries, was)?;
        text(&serde_json::json!({ "id": id }))
    }
}
