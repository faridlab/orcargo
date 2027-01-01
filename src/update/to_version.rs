//! `orcargo rollback --to`: an app made in the panel goes back to one of the versions that ran before. Nothing is built.
//!
//! What becomes of the data is the choice of a person each time. On the data as it is now, a version that does not work
//! makes room again for the one that ran a moment ago. After data was put back only a person decides.

use super::{
    back_up_first, back_up_question, code_for_version, utc, Change, Database, Ending, Event, Kind,
    Machine, Person, Stack, UpdateError,
};
use crate::history::History;
use crate::restore_points::{self, BackupName};
use crate::version::Version;
use crate::versions::{self, Earlier, Versions, VersionsError};

/// What a person asks for.
#[derive(Debug, Clone, Copy)]
pub struct Back<'a> {
    /// The version that starts again.
    pub version: &'a Version,
    /// What becomes of the data; nothing when they did not say.
    pub database: Option<Database>,
    /// When the backup was made that goes back with it, as they saw it; nothing when they saw none.
    pub made: Option<u64>,
    /// They agreed to exactly this already, in the window of a page, so nothing is asked.
    pub agreed: bool,
}

impl From<VersionsError> for UpdateError {
    fn from(error: VersionsError) -> Self {
        match error {
            VersionsError::History(error) => Self::History(error),
            error => Self::NothingBefore(error.to_string()),
        }
    }
}

/// The version that is asked for, when the app can go back to it now.
fn find(list: &Versions, to: &Version) -> Result<Earlier, UpdateError> {
    let refused = |why: String| Err(UpdateError::NothingBefore(why));
    if let Some(why) = &list.blocked {
        return refused(why.clone());
    }
    if *to == list.version {
        return Err(UpdateError::Same(to.clone()));
    }
    let Some(found) = list.earlier.iter().find(|one| one.version == *to) else {
        return refused(format!(
            "{to} is not one of the last versions that ran here; `orcargo versions` lists them"
        ));
    };
    match &found.refused {
        Some(why) => refused(format!("cannot go back to {to}: {why}")),
        None => Ok(found.clone()),
    }
}

/// What a person can choose for the data.
fn choices(now: &Version, to: &Earlier) -> String {
    let version = &to.version;
    let keep = format!(
        "Later versions may have changed the data, and going back changes the code, not the data. Choose:\n  \
         orcargo rollback --to {version} --database keep      It starts on the data as it is now. When it does not work, {now} starts again."
    );
    match to.backup {
        Some(made) => format!(
            "{keep}\n  \
             orcargo rollback --to {version} --database restore   After a backup of now, the data of {}, from the newest backup of\n  \
             {version}, takes its place; everything written since then is lost.",
            utc(made)
        ),
        None => format!("{keep}\nThere is no backup with the data of {version}."),
    }
}

/// The name and the moment of the backup that goes back with the version.
fn backup_of(
    list: &Versions,
    to: &Version,
    seen: Option<u64>,
) -> Result<(BackupName, u64), UpdateError> {
    let found = list
        .backups
        .iter()
        .find(|point| point.version.as_ref() == Some(to));
    let Some(point) = found else {
        return Err(UpdateError::NothingBefore(format!(
            "there is no backup with the data of {to}; `--database keep` starts it on the data as it is now"
        )));
    };
    if seen.is_some_and(|seen| seen != point.time) {
        return Err(UpdateError::NotRestored(format!(
            "the newest backup of {to} is another one now, from {}; look at the list again",
            utc(point.time)
        )));
    }
    let name = point
        .name
        .to_string()
        .parse()
        .map_err(|error: restore_points::NameError| UpdateError::NotRestored(error.to_string()))?;
    Ok((name, point.time))
}

/// An error while a restore left the data in doubt: no version starts on that.
fn whole_data(stack: &Stack, machine: &dyn Machine) -> Result<(), UpdateError> {
    match History::read(stack, machine)?.restore_open() {
        Some(open) => Err(UpdateError::NothingBefore(format!(
            "{}, so the data may be only partly there; put a backup back first",
            open.sentence()
        ))),
        None => Ok(()),
    }
}

/// Brings an app back to one of the versions that ran before.
///
/// # Errors
/// Why nothing was changed, or what failed.
pub fn rollback_to(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    wish: &Back<'_>,
) -> Result<(), UpdateError> {
    let mut change = Change::new(stack, machine, person)?;
    let to = wish.version;
    let list = versions::list(stack, machine)?;
    let found = find(&list, to)?;
    let from = &list.version;
    let database = match wish.database {
        None if list.data => return Err(UpdateError::Failed(choices(from, &found))),
        Some(Database::Restore { .. }) if !list.data => {
            return Err(UpdateError::NothingBefore(
                "Orcargo makes no backups of this app, so there is no data to put back".to_owned(),
            ));
        }
        database => database.unwrap_or(Database::Keep),
    };
    let backup = match database {
        Database::Restore { .. } => Some(backup_of(&list, to, wish.made)?),
        Database::Keep => None,
    };
    if backup.is_none() {
        whole_data(stack, machine)?;
    }
    let code = code_for_version(stack, machine, Some(to))?;
    change.person.show(&format!(
        "\n{}, {}: back from {from} to {to}.",
        stack.name, stack.environment
    ));
    let kept = confirm_and_keep(&mut change, wish, database, backup.as_ref())?;

    change.before = backup.as_ref().map(|(_, made)| *made);
    change.backup = backup.as_ref().map(|(name, _)| name);
    // The owner's page can belong to a later version. A page from the image belongs to this one.
    change.running_is_enough = stack.settings.rollback.automatic
        && code.is_none_or(|(_, runtime)| runtime.health.is_none());
    change.begin(&Event::Started {
        time: machine.now(),
        kind: Kind::Rollback,
        from: from.clone(),
        to: to.clone(),
        first: change.first,
        before: change.before,
        by: change.person.asker(),
        deployment: None,
        files: None,
        let_through: None,
        backup: backup.as_ref().map(|(name, _)| name.clone()),
        by_itself: false,
    })?;
    let steps = match backup {
        Some(_) => restore_points::steps(stack).unwrap_or_default(),
        None => Vec::new(),
    };
    let result = change
        .set_version(to)
        .map_err(|error| error.to_string())
        .and_then(|()| change.steps(&steps, to))
        .and_then(|()| change.start(to));
    match result {
        Ok(proven) => {
            change.succeed(proven)?;
            change.person.show(&format!("\n{to} runs."));
            Ok(())
        }
        Err(reason) if backup.is_none() => Err(return_to(&mut change, from, reason)?),
        Err(reason) => {
            change.finish(Ending::Failed, &reason)?;
            let kept = kept.map_or_else(
                || "No backup of the data from before was made.".to_owned(),
                |kept| {
                    format!(
                        "The data from before is in the backup of {}. To have {from} with that data again: `orcargo update {from}`, then \
                         `orcargo restore` with the name that `orcargo backups` shows.",
                        utc(kept)
                    )
                },
            );
            Err(UpdateError::Failed(format!(
                "{reason}\n\nGoing back did not finish, and the data may be only partly there. Fix the cause and run \
                 `orcargo rollback --database restore` to go on. {kept}"
            )))
        }
    }
}

/// Asks before going back and, when asked, keeps the data as it is now.
fn confirm_and_keep(
    change: &mut Change<'_>,
    wish: &Back<'_>,
    database: Database,
    backup: Option<&(BackupName, u64)>,
) -> Result<Option<u64>, UpdateError> {
    let to = wish.version;
    let (question, ask) = match (database, backup) {
        // Losing data is always asked, also where other changes are not.
        (Database::Restore { without_backup }, Some((_, made))) => {
            (back_up_question(&utc(*made), without_backup), true)
        }
        _ => (
            format!("{to} starts on the data as it is now, and the app stops for a moment. Go on?"),
            change.stack.settings.confirm,
        ),
    };
    if ask && !wish.agreed && !change.person.agrees(&question) {
        return Err(UpdateError::Refused);
    }
    let mut kept = None;
    if let Database::Restore {
        without_backup: false,
    } = database
    {
        kept = Some(back_up_first(change)?);
        // Making a backup must not have touched the one that is asked for.
        let still = backup_of(&versions::list(change.stack, change.machine)?, to, None)?;
        if Some(&still) != backup {
            return Err(UpdateError::NotRestored(format!(
                "the backup with the data of {to} changed while the data of now was backed up"
            )));
        }
    }

    Ok(kept)
}

/// Starts the version that ran a moment ago. No step touched its data.
fn return_to(
    change: &mut Change,
    from: &Version,
    reason: String,
) -> Result<UpdateError, UpdateError> {
    change.person.show(&format!(
        "\n{reason}\n\nIt goes back by itself. Starting {from} again."
    ));
    change.running_is_enough = true;
    match change.go_back(from) {
        Ok(_) => {
            change.finish(Ending::Restored, &reason)?;
            Ok(UpdateError::TakenBack {
                reason,
                data: "The data was not put back or replaced.".to_owned(),
                version: from.clone(),
            })
        }
        Err(second) => {
            let message = format!("{reason}; then {from} did not start again: {second}");
            change.finish(Ending::Failed, &message)?;
            Ok(UpdateError::Failed(format!(
                "{message}\n\nFix the cause, then run `orcargo update {from}` to start that again, or `orcargo rollback` to go on."
            )))
        }
    }
}
