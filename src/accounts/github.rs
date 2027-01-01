//! Owner-only addresses for GitHub connections and the narrow renewal entry point.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::api::{nothing, read, session, text, Request};
use super::{refusal, Accounts};
use crate::config::Stack;
use crate::git::Source;
use crate::github::{self, Api, Connection, Error, Key, Need};
use crate::http::Endpoint;
use crate::machine::Machine;
use crate::panel::{refuse, unknown, Refusal};
use crate::people::Moment;
use crate::secret::random;
use crate::store::{AccessError, Entry, GithubConnection};

type Answer = Result<String, Refusal>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Begin {
    organization: Option<String>,
    origin: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finish {
    code: String,
    state: String,
}

#[derive(Serialize)]
struct Shown {
    number: Connection,
    account: String,
    organization: bool,
    app: String,
    install: String,
    settings: String,
    since: Moment,
    apps: Vec<String>,
}

#[derive(Serialize)]
struct Connections {
    connections: Vec<Shown>,
}

#[derive(Serialize)]
struct Connected<'a> {
    number: Connection,
    account: &'a str,
    install: String,
}

#[derive(Serialize)]
struct Done {}

pub(super) fn github_refusal(error: Error) -> Refusal {
    let mut answer = refuse(error.status(), error.to_string());
    if error == Error::Wait {
        answer.retry_after = Some(60);
    }
    answer
}

impl Accounts {
    pub(super) fn github(&self, request: &Request<'_>) -> Answer {
        let by = session(request.caller)?;
        match request.endpoint {
            Endpoint::Github => self.github_list(),
            Endpoint::BeginGithub => {
                self.change(|change, now| change.may_change_github(by, now).map(drop))?;
                let Begin {
                    organization,
                    origin,
                } = read(request.body)?;
                let connected = self
                    .with(|store| store.github_connections())
                    .map_err(|error| refusal(&error.into()))?;
                // GitHub would make an App first that nothing uses.
                if organization.as_ref().is_some_and(|name| {
                    connected
                        .iter()
                        .any(|one| one.account.eq_ignore_ascii_case(name))
                }) {
                    return Err(refusal(&AccessError::GithubConnected));
                }
                if !crate::http::panel_origin(&origin, request.host) {
                    return Err(github_refusal(Error::Origin));
                }
                let bytes = random().map_err(|error| refusal(&error.into()))?;
                let suffix = random().map_err(|error| refusal(&error.into()))?;
                let begin = self
                    .github_begins
                    .lock()
                    .map_err(|_| unknown())?
                    .begin(by, organization, &origin, self.now(), bytes, suffix)
                    .map_err(github_refusal)?;
                text(&begin)
            }
            Endpoint::FinishGithub => {
                self.change(|change, now| change.may_change_github(by, now).map(drop))?;
                let Finish { code, state } = read(request.body)?;
                let organization = self
                    .github_begins
                    .lock()
                    .map_err(|_| unknown())?
                    .take(by, &state, self.now())
                    .map_err(github_refusal)?;
                let converted = Api(self.messenger.as_ref())
                    .convert(&code, organization.as_deref())
                    .map_err(github_refusal)?;
                let number =
                    self.change(|change, now| change.add_github(by, now, &converted, &self.vault))?;
                text(&Connected {
                    number,
                    account: converted.account(),
                    install: github::install(&converted.slug).map_err(github_refusal)?,
                })
            }
            Endpoint::GithubRepositories(number) => {
                let key = self.github_key(number).map_err(github_refusal)?;
                let answer = Api(self.messenger.as_ref())
                    .repositories(&key, self.now())
                    .map_err(github_refusal)?;
                text(&answer)
            }
            Endpoint::RemoveGithub(number) => {
                nothing(request.body)?;
                self.change(|change, now| {
                    change.may_change_github(by, now)?;
                    if change.github_account(number)?.is_none() {
                        return Err(AccessError::NotFound);
                    }
                    let mut using = self.github_apps(change.stacks()?)?;
                    if let Some(apps) = using.remove(&number) {
                        return Err(AccessError::GithubInUse(apps.join(", ")));
                    }
                    change.remove_github(by, now, number)
                })?;
                text(&Done {})
            }
            _ => Err(unknown()),
        }
    }

    fn github_list(&self) -> Answer {
        let (rows, mut apps) = self
            .with(|store| {
                let rows = store.github_connections()?;
                let apps = if rows.is_empty() {
                    BTreeMap::new()
                } else {
                    self.github_apps(store.stacks()?)?
                };
                Ok::<_, AccessError>((rows, apps))
            })
            .map_err(|error| refusal(&error))?;
        let connections = rows
            .into_iter()
            .map(|row| {
                let using = apps.remove(&row.number).unwrap_or_default();
                connection(row, using)
            })
            .collect::<Result<_, _>>()
            .map_err(github_refusal)?;
        text(&Connections { connections })
    }

    fn github_apps(
        &self,
        entries: Vec<Entry>,
    ) -> Result<BTreeMap<Connection, Vec<String>>, AccessError> {
        let machine = self.messenger.as_ref();
        let mut apps: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for entry in entries.into_iter().filter(|entry| entry.managed) {
            // Read the Git source even when the Compose or Orcargo settings have become unreadable.
            let folder = entry
                .folder
                .join(crate::history::FOLDER)
                .join(entry.environment);
            if machine.exists(&folder.join("removed")) {
                continue;
            }
            if let Some(selection) = Source::at(&folder, machine)?.and_then(|source| source.github)
            {
                apps.entry(selection.connection)
                    .or_default()
                    .push(entry.name);
            }
        }
        Ok(apps)
    }

    pub(super) fn github_key(&self, number: Connection) -> Result<Key, Error> {
        let sealed = self
            .with(|store| store.github_key(number))
            .map_err(|_| Error::Connection)?
            .ok_or(Error::Connection)?;
        Key::open(number, &self.vault, &sealed)
    }

    pub(super) fn prepare_git_build(&self, number: crate::store::Number) -> Result<(), Refusal> {
        let stack = self.app_of_code(number)?;
        let machine = self.messenger.as_ref();
        if let Some(source) =
            Source::of(&stack, machine).map_err(|error| super::git::git_refusal(&error))?
        {
            self.renew_github(&stack, &source, machine, Need::Build)
                .map_err(github_refusal)?;
        }
        Ok(())
    }

    /// Gives a GitHub source a token with enough time left for this use.
    pub(crate) fn renew_github(
        &self,
        stack: &Stack,
        source: &Source,
        machine: &dyn Machine,
        need: Need,
    ) -> Result<(), Error> {
        self.github_renewals
            .renew(stack, source, machine, self.now(), need, |number| {
                self.github_key(number)
            })
    }
}

fn connection(row: GithubConnection, apps: Vec<String>) -> Result<Shown, Error> {
    Ok(Shown {
        number: row.number,
        install: github::install(&row.app)?,
        settings: github::settings(&row.account, &row.app, row.organization)?,
        account: row.account,
        organization: row.organization,
        app: row.app,
        since: row.since,
        apps,
    })
}
