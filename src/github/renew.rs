//! Shares freshness and retry limits between background checks and builds in the running panel.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{Api, Connection, Error, Key, Selection};
use crate::config::Stack;
use crate::git::Source;
use crate::machine::Machine;
use crate::people::Moment;
use crate::store::Store;

/// Looks that come by themselves every minute do not ask GitHub more often than this after a failure.
const APART: Duration = Duration::from_secs(60);

/// What the token is needed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// A look for a new commit, which comes by itself.
    Look,
    /// A build that a person ordered. It can wait for another one before it fetches.
    Build,
}

impl Need {
    /// How many seconds the token has to work from now on.
    const fn reserve(self) -> u64 {
        match self {
            Self::Look => 15 * 60,
            Self::Build => 50 * 60,
        }
    }
}

#[derive(Default)]
struct Attempt {
    freshness: Option<(Selection, Moment)>,
    started: Option<Instant>,
    active: bool,
    failed: Option<Error>,
}

impl Attempt {
    fn begin(
        &mut self,
        selection: Selection,
        need: Need,
        time: Moment,
        now: Instant,
    ) -> Result<bool, Error> {
        let due = time.after(need.reserve());
        if self
            .freshness
            .is_some_and(|(kept, expires)| kept == selection && expires >= due)
        {
            return Ok(false);
        }
        if self.active
            || need == Need::Look
                && self
                    .started
                    .is_some_and(|started| now.duration_since(started) < APART)
        {
            return Err(self.failed.unwrap_or(Error::Wait));
        }
        self.active = true;
        self.started = Some(now);
        self.failed = None;
        Ok(true)
    }
}

/// Expiry is remembered in this process only. No installation token is cached here.
#[derive(Default)]
pub(crate) struct Renewals(Mutex<BTreeMap<PathBuf, Attempt>>);

impl Renewals {
    /// Remembers the expiry of a credential written by the repository picker.
    pub(crate) fn kept(
        &self,
        stack: &Stack,
        selection: Selection,
        expires: Moment,
    ) -> Result<(), Error> {
        let mut apps = self.0.lock().map_err(|_| Error::Source)?;
        apps.entry(crate::history::folder(stack))
            .or_default()
            .freshness = Some((selection, expires));
        Ok(())
    }

    /// Opens the key only when a token is due. The key reader must release the store before returning.
    pub(crate) fn renew(
        &self,
        stack: &Stack,
        source: &Source,
        machine: &dyn Machine,
        now: Moment,
        need: Need,
        key: impl FnOnce(Connection) -> Result<Key, Error>,
    ) -> Result<(), Error> {
        let Some(selection) = source.github else {
            return Ok(());
        };
        let path = crate::history::folder(stack);
        {
            let mut apps = self.0.lock().map_err(|_| Error::Source)?;
            let started = apps.entry(path.clone()).or_default().begin(
                selection,
                need,
                now,
                Instant::now(),
            )?;
            if !started {
                return Ok(());
            }
        }
        let result = replace(stack, source, machine, now, selection, key);
        let mut apps = self.0.lock().map_err(|_| Error::Source)?;
        let attempt = apps.get_mut(&path).ok_or(Error::Source)?;
        attempt.active = false;
        match result {
            Ok(expires) => attempt.freshness = Some((selection, expires)),
            Err(error) => attempt.failed = Some(error),
        }
        result.map(|_| ())
    }
}

fn replace(
    stack: &Stack,
    source: &Source,
    machine: &dyn Machine,
    now: Moment,
    selection: Selection,
    key: impl FnOnce(Connection) -> Result<Key, Error>,
) -> Result<Moment, Error> {
    let key = key(selection.connection)?;
    let grant = Api(machine).grant(&key, selection.repository, now)?;
    if grant.address != source.address {
        return Err(Error::Renamed);
    }
    source
        .replace_github_token(stack, machine, &grant.token)
        .map_err(|_| Error::Source)?;
    Ok(grant.expires)
}

/// A terminal command has no remembered expiry, so it opens the panel store and renews once.
pub(crate) fn terminal(
    data: &Path,
    stack: &Stack,
    source: &Source,
    machine: &dyn Machine,
) -> Result<(), Error> {
    Renewals::default().renew(
        stack,
        source,
        machine,
        Moment(machine.now()),
        Need::Build,
        |number| {
            let mut store = Store::existing(data)
                .map_err(|_| Error::Connection)?
                .ok_or(Error::Connection)?;
            let sealed = store
                .github_key(number)
                .map_err(|_| Error::Connection)?
                .ok_or(Error::Connection)?;
            let vault = store.vault().map_err(|_| Error::Vault)?;
            Key::open(number, &vault, &sealed)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_until_due_and_only_a_person_tries_again_at_once() {
        let selection = serde_json::from_str(r#"{"connection":1,"repository":2}"#).unwrap();
        let (time, now) = (Moment(10_000), Instant::now());
        let mut attempt = Attempt {
            freshness: Some((selection, time.after(20 * 60))),
            ..Attempt::default()
        };
        assert_eq!(attempt.begin(selection, Need::Look, time, now), Ok(false));
        let later = time.after(6 * 60);
        assert_eq!(attempt.begin(selection, Need::Look, later, now), Ok(true));
        attempt.active = false;
        attempt.failed = Some(Error::Network);
        let soon = now + Duration::from_secs(59);
        assert_eq!(
            attempt.begin(selection, Need::Look, later, soon),
            Err(Error::Network)
        );
        assert_eq!(attempt.begin(selection, Need::Build, later, soon), Ok(true));
        attempt.active = false;
        let after = soon + APART;
        assert_eq!(attempt.begin(selection, Need::Look, later, after), Ok(true));
    }
}
