//! Sealed alert destinations of the panel, kept in one row.

use rusqlite::{params, Row};

use super::{AccessError, Change, Store, StoreError, What};
use crate::asker::{Asker, Role};
use crate::people::{Moment, SessionId};

/// How many seconds lie between two test messages at least.
pub(crate) const TEST_EVERY: u64 = 30;

/// The destination as it is kept.
#[derive(Debug)]
pub(crate) struct Destination {
    /// The destinations, sealed.
    pub(crate) sealed: Vec<u8>,
    /// Since when it is this one.
    pub(crate) since: Moment,
}

/// An update to the sealed destinations.
pub(crate) enum AlertEdit {
    /// There was nothing to change.
    Keep,
    /// Remove the row.
    Remove,
    /// Store these sealed bytes.
    Write(Vec<u8>),
}

const KEPT: &str = "SELECT sealed, since, tested FROM alert_destination";

fn kept(row: &Row<'_>) -> rusqlite::Result<(Destination, Option<Moment>)> {
    let destination = Destination {
        sealed: row.get(0)?,
        since: row.get(1)?,
    };
    Ok((destination, row.get(2)?))
}

impl Store {
    /// The destination, when one is set.
    pub(crate) fn alert_destination(&self) -> Result<Option<Destination>, StoreError> {
        let found = self.read_one(KEPT, [], kept)?;
        Ok(found.map(|(destination, _)| destination))
    }
}

impl Change<'_> {
    /// Whether the one of this session may set or remove the destination now: an owner who gave
    /// their password a short while ago. It decides where the names of apps and their troubles go.
    pub(crate) fn may_set_alerts(&self, by: SessionId, now: Moment) -> Result<Asker, AccessError> {
        Ok(self.important(by, Role::Owner, now)?.asker())
    }

    /// Reads and changes the sealed destinations in this transaction.
    ///
    /// # Errors
    /// When authorization or the database fails, or when the edit refuses the stored value.
    pub(crate) fn edit_alert_destination<T, E>(
        &self,
        by: SessionId,
        now: Moment,
        about: &str,
        what: What,
        edit: impl FnOnce(Option<&Destination>) -> Result<(AlertEdit, T), E>,
    ) -> Result<Result<T, E>, AccessError> {
        let asker = self.may_set_alerts(by, now)?;
        let kept = self.one(KEPT, [], kept)?;
        let (update, answer) = match edit(kept.as_ref().map(|(destination, _)| destination)) {
            Ok(update) => update,
            Err(error) => return Ok(Err(error)),
        };
        match update {
            AlertEdit::Keep => return Ok(Ok(answer)),
            AlertEdit::Remove => {
                self.run("DELETE FROM alert_destination", [])?;
            }
            AlertEdit::Write(sealed) => {
                // Setting a destination again does not restart the shared test timer.
                self.run(
                    "INSERT INTO alert_destination (one, sealed, since) VALUES (1, ?1, ?2)
                     ON CONFLICT (one) DO UPDATE SET sealed = excluded.sealed, since = excluded.since",
                    params![sealed, now],
                )?;
            }
        }
        self.record(now, Some(&asker), what, about)?;
        Ok(Ok(answer))
    }

    /// Writes down that an owner asks for a test message now, and gives the destination to send it
    /// to; nothing when none is set.
    ///
    /// # Errors
    /// `Wait` when the last one was asked for less than [`TEST_EVERY`] seconds ago.
    pub(crate) fn begin_alert_test(
        &self,
        by: SessionId,
        now: Moment,
        about: &str,
    ) -> Result<Option<Destination>, AccessError> {
        let asker = self.asker(by, now)?;
        if asker.role < Role::Owner {
            return Err(AccessError::NotAllowed);
        }
        let found = self.one(KEPT, [], kept)?;
        let tested = match found.as_ref().and_then(|(_, tested)| *tested) {
            Some(tested) => Some(tested),
            // Removing the last destination deletes the row. Its activity still holds the test time.
            None => self.one(
                "SELECT at FROM activity WHERE what = 'alerts_tested' ORDER BY number DESC LIMIT 1",
                [],
                |row| row.get::<_, Moment>(0),
            )?,
        };
        // A moment "later than now" is of a clock that went back, and holds nothing up.
        if let Some(tested) = tested.filter(|tested| *tested <= now) {
            let waited = now.since(tested);
            if waited < TEST_EVERY {
                return Err(AccessError::Wait(TEST_EVERY.saturating_sub(waited)));
            }
        }
        let Some((destination, _)) = found else {
            return Ok(None);
        };
        self.run("UPDATE alert_destination SET tested = ?1", [now])?;
        self.record(now, Some(&asker.asker()), What::AlertsTested, about)?;
        Ok(Some(destination))
    }
}
