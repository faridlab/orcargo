//! Apps from code that an owner sends as a zip file: the file, a new app of it, and a new version.

use axum::http::StatusCode;
use serde::{Deserialize, Deserializer};

use super::api::{app_refusal, bad, read, session, text, Request};
use super::entries::{given, Answers};
use super::Accounts;
use crate::apps;
use crate::build;
use crate::build_source::ZipName;
use crate::machine::{Local, Machine};
use crate::panel::{refuse, unknown, Panel, Refusal, Sent};
use crate::store::{AccessError, Number};
use crate::uploads::{self, Piece, UploadError};
use crate::version::Version;

type Answer = Result<String, Refusal>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewApp {
    name: String,
    upload: String,
    #[serde(default, deserialize_with = "file_name")]
    file: Option<ZipName>,
    entries: Option<Answers>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewVersion {
    /// Without a file, the newest commit of the Git server of the app is built.
    upload: Option<String>,
    #[serde(default, deserialize_with = "file_name")]
    file: Option<ZipName>,
}

fn file_name<'de, D: Deserializer<'de>>(value: D) -> Result<Option<ZipName>, D::Error> {
    let text = String::deserialize(value)?;
    ZipName::from_request(&text)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

fn upload_refusal(error: &UploadError) -> Refusal {
    let status = match error {
        UploadError::BrokeOff | UploadError::NotZip => StatusCode::BAD_REQUEST,
        UploadError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        // The page then sends it again.
        UploadError::Gone => StatusCode::GONE,
        UploadError::File(_) | UploadError::Random(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refuse(status, error.to_string())
}

impl Accounts {
    /// Keeps a file that arrives in parts, for this person.
    pub(crate) fn keep_file(&self, person: i64, next: impl FnMut() -> Option<Piece>) -> Answer {
        let id = uploads::keep(&self.data, person, next).map_err(|error| upload_refusal(&error))?;
        text(&serde_json::json!({ "upload": id }))
    }

    pub(super) fn next_version(&self) -> Result<Version, Refusal> {
        build::version_at(self.now().0).ok_or_else(|| {
            refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "the clock of this machine gives no usable time",
            )
        })
    }

    /// Makes an app of the code that was sent, and begins to build it.
    pub(super) fn app_from_code<M: Machine + Sync>(
        &self,
        panel: &Panel<M>,
        request: &Request<'_>,
    ) -> Answer {
        let by = session(request.caller)?;
        // Before the body is read: who may not, or has to give the password, learns nothing.
        self.change(|change, now| change.may_create_app(by, now))?;
        let NewApp {
            name,
            upload,
            file,
            entries,
        } = read(request.body)?;
        let name = apps::Name::parse(name).map_err(|error| bad(&error))?;
        let entries = given(entries)?;
        let actor = &request.caller.ok_or_else(unknown)?.asker;
        let person = actor.person().ok_or_else(unknown)?;
        uploads::check(&self.data, person, &upload).map_err(|error| upload_refusal(&error))?;
        let (version, now) = (self.next_version()?, self.now());
        let machine = Local::new(self.data.clone());
        let app = self
            .with(|store| {
                build::make(
                    store,
                    &machine,
                    name,
                    &version,
                    &entries,
                    Some(actor),
                    now,
                    |change| change.may_create_app(by, now),
                )
            })
            .map_err(app_refusal)?;
        let begun = app.stack.as_ref().ok_or_else(unknown).and_then(|stack| {
            let claim = |to: &std::path::Path| {
                uploads::claim(&self.data, person, &upload, to)
                    .map_err(|error| upload_refusal(&error))
            };
            panel.build(
                stack,
                &Local::new(stack.folder.clone()),
                actor,
                version,
                Sent::File {
                    claim: Box::new(claim),
                    name: file,
                },
            )
        });
        let id = begun.map_err(|why| Refusal {
            message: format!(
                "the app is on the list, but its build did not begin: {}. Open it and send the file there",
                why.message
            ),
            ..why
        })?;
        text(&serde_json::json!({ "number": app.number, "id": id }))
    }

    /// Begins to build a new version of an app from the code that was sent, or from its Git server.
    pub(super) fn version_from_code<M: Machine + Sync>(
        &self,
        panel: &Panel<M>,
        request: &Request<'_>,
        number: Number,
    ) -> Answer {
        let by = session(request.caller)?;
        // As above.
        let actor = self.change(|change, now| {
            let actor = change.may_edit_app(by, now)?;
            if !change.managed_app(number)? {
                return Err(AccessError::NotFound);
            }
            Ok(actor)
        })?;
        let NewVersion { upload, file } = read(request.body)?;
        let person = actor.person().ok_or_else(unknown)?;
        if upload.is_none() && file.is_some() {
            return Err(refuse(
                StatusCode::BAD_REQUEST,
                "give an upload with the file name",
            ));
        }
        let sent = match &upload {
            None => {
                self.prepare_git_build(number)?;
                Sent::Git
            }
            Some(upload) => {
                uploads::check(&self.data, person, upload)
                    .map_err(|error| upload_refusal(&error))?;
                Sent::File {
                    claim: Box::new(move |to| {
                        uploads::claim(&self.data, person, upload, to)
                            .map_err(|error| upload_refusal(&error))
                    }),
                    name: file,
                }
            }
        };
        let version = self.next_version()?;
        let id = panel.build_app(number, &actor, version, sent)?;
        text(&serde_json::json!({ "id": id }))
    }
}
