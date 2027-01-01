//! The sealed connections, and who may change them.

use rusqlite::{params, Row};

use super::{AccessError, Change, Store, StoreError, What};
use crate::asker::{Asker, Role};
use crate::github::{Connection, Converted};
use crate::people::{Moment, SessionId};
use crate::secret::Vault;

const LIST: &str =
    "SELECT number, account, organization, json_extract(app, '$.slug'), since FROM github_connections ORDER BY number";

/// The public part of a connection.
pub(crate) struct GithubConnection {
    pub(crate) number: Connection,
    pub(crate) account: String,
    pub(crate) organization: bool,
    pub(crate) app: String,
    pub(crate) since: Moment,
}

fn row(row: &Row<'_>) -> rusqlite::Result<GithubConnection> {
    Ok(GithubConnection {
        number: Connection(row.get(0)?),
        account: row.get(1)?,
        organization: row.get(2)?,
        app: row.get(3)?,
        since: row.get(4)?,
    })
}

impl Store {
    /// Lists the connections without opening keys.
    pub(crate) fn github_connections(&self) -> Result<Vec<GithubConnection>, StoreError> {
        self.read_many(LIST, [], row)
    }

    /// The sealed key for one connection.
    pub(crate) fn github_key(&self, number: Connection) -> Result<Option<Vec<u8>>, StoreError> {
        self.read_one(
            "SELECT sealed FROM github_connections WHERE number = ?1",
            [number.0],
            |row| row.get(0),
        )
    }

    /// The account name for a Git source.
    pub(crate) fn github_account(&self, number: Connection) -> Result<Option<String>, StoreError> {
        self.read_one(
            "SELECT account FROM github_connections WHERE number = ?1",
            [number.0],
            |row| row.get(0),
        )
    }
}

impl Change<'_> {
    /// An owner with a fresh password may connect or remove an App.
    pub(crate) fn may_change_github(
        &self,
        by: SessionId,
        now: Moment,
    ) -> Result<Asker, AccessError> {
        Ok(self.important(by, Role::Owner, now)?.asker())
    }

    /// Refuses duplicate accounts, including another spelling of the same login.
    pub(crate) fn add_github(
        &self,
        by: SessionId,
        now: Moment,
        app: &Converted,
        vault: &Vault,
    ) -> Result<Connection, AccessError> {
        let asker = self.may_change_github(by, now)?;
        let inserted = self.run(
            "INSERT INTO github_connections (account, organization, app, sealed, since)
             VALUES (?1, ?2, json_object('id', ?3, 'slug', ?4), X'', ?5)
             ON CONFLICT(account) DO NOTHING",
            params![app.account(), app.organization(), app.id, app.slug, now],
        )?;
        if inserted == 0 {
            return Err(AccessError::GithubConnected);
        }
        let number = Connection(self.added());
        let sealed = app.key.seal(number, vault)?;
        self.run(
            "UPDATE github_connections SET sealed = ?1 WHERE number = ?2",
            params![sealed, number.0],
        )?;
        self.record(now, Some(&asker), What::GithubConnected, app.account())?;
        Ok(number)
    }

    /// Checks a connection under the same transaction that serializes edits and deletion.
    pub(crate) fn github_account(&self, number: Connection) -> Result<Option<String>, StoreError> {
        self.one(
            "SELECT account FROM github_connections WHERE number = ?1",
            [number.0],
            |row| row.get(0),
        )
    }

    /// Removes a connection once its apps have been checked under this transaction.
    pub(crate) fn remove_github(
        &self,
        by: SessionId,
        now: Moment,
        number: Connection,
    ) -> Result<(), AccessError> {
        let asker = self.may_change_github(by, now)?;
        let account = self.github_account(number)?.ok_or(AccessError::NotFound)?;
        self.run(
            "DELETE FROM github_connections WHERE number = ?1",
            [number.0],
        )?;
        self.record(now, Some(&asker), What::GithubRemoved, &account)?;
        Ok(())
    }
}
