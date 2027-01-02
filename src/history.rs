//! What was updated, when, and how it ended. One line for every event, written before the action it
//! names, so a crash or a lost connection never hides that something was going on.

use std::path::PathBuf;

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::asker::Asker;
use crate::config::Stack;
use crate::machine::Machine;
use crate::report::{heading, table, Fit, Outcome};
use crate::restore_points::BackupName;
use crate::rules::{LetThrough, Reason};
use crate::text::ProgramText;
use crate::time::utc;
use crate::version::Version;

/// The history cannot be read or written.
#[derive(Debug, Error)]
#[error("cannot use {path}: {source}")]
pub struct HistoryError {
    path: PathBuf,
    source: std::io::Error,
}

/// The variable that tells `install` and `update` which deployment they carry out.
pub const DEPLOYMENT: &str = "ORCARGO_DEPLOYMENT";

/// The number of one deployment: 32 hexadecimal digits. The machine that deploys makes it, and the
/// server writes it down, so both know that they speak of the same one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct DeploymentId(String);

impl TryFrom<String> for DeploymentId {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let good = text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        good.then_some(Self(text))
            .ok_or("this is not the number of a deployment")
    }
}

impl DeploymentId {
    /// The one that this program was started for. A value of another form is left out.
    #[must_use]
    pub fn of(machine: &dyn Machine) -> Option<Self> {
        machine.variable(DEPLOYMENT)?.try_into().ok()
    }

    /// A new one.
    pub(crate) fn random() -> Result<Self, getrandom::Error> {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes)?;
        Ok(Self(HEXLOWER.encode(&bytes)))
    }

    /// As text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The kind of change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// To another version.
    Update,
    /// Back to the version before.
    Rollback,
    /// The first start; `from` is the same version then.
    Install,
}

/// How a change ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ending {
    /// The version asked for runs.
    Succeeded,
    /// It failed before the database could change, and the old version runs again.
    Restored,
    /// It failed, and a person must decide.
    Failed,
}

/// One line of the file.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A change begins.
    Started {
        /// When.
        time: u64,
        /// The kind of change.
        kind: Kind,
        /// The last version known to work.
        from: Version,
        /// The version asked for.
        to: Version,
        /// When the first attempt began that is not finished or taken back yet; `time` when this is it.
        first: u64,
        /// The moment before the database could change, when an earlier, unfinished attempt came that far.
        before: Option<u64>,
        /// Who asked for it; absent in what an older Orcargo wrote.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Asker>,
        /// Which deployment from another machine this is; absent when it is none, or an older
        /// Orcargo sent it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deployment: Option<DeploymentId>,
        /// Under which number the files of `from` are kept; absent when the change brought no files.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        files: Option<DeploymentId>,
        /// What spoke against it, and why it went on; absent when nothing did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        let_through: Option<LetThrough>,
        /// The backup whose data goes back with the version, when a person chose that version; absent in any
        /// other change, which has only the backup of its own update.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backup: Option<BackupName>,
        /// Going back after an update that failed, which nobody asked for.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_itself: bool,
    },
    /// The next step can change the database.
    DatabaseTouched {
        /// When: the moment to go back to, unless an earlier attempt has one.
        time: u64,
    },
    /// The change ended.
    Finished {
        /// When.
        time: u64,
        /// How.
        ending: Ending,
        /// What went wrong, without values of settings.
        message: String,
        /// Whether something showed that the version works; absent when it failed, or an older Orcargo
        /// wrote it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proven: Option<bool>,
    },
    /// A standalone backup begins.
    BackupStarted {
        /// When.
        time: u64,
        /// Who asked.
        by: Option<Asker>,
        /// The version in the env file then; absent when that is not known, or an older Orcargo wrote it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<Version>,
    },
    /// A standalone backup ended.
    BackupFinished {
        /// When.
        time: u64,
        /// Whether a new backup was reported.
        succeeded: bool,
    },
    /// Older archives of a catalogue app are about to be removed, as its owner chose.
    BackupsRemoved {
        /// When.
        time: u64,
        /// The names of the files in the backup folder.
        names: Vec<String>,
    },
    /// The data of the stack is about to go back to a backup.
    RestoreStarted {
        /// When.
        time: u64,
        /// The name of the backup.
        backup: BackupName,
        /// When that backup was made.
        made: u64,
        /// The version, which stays.
        version: Version,
        /// The moment of the backup that was made just before; absent when a person went without.
        kept: Option<u64>,
        /// Who asked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Asker>,
    },
    /// A restore ended.
    RestoreFinished {
        /// When.
        time: u64,
        /// Whether the data is back and the version runs on it.
        succeeded: bool,
        /// Whether something showed that the version works; absent when the restore failed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        proven: Option<bool>,
        /// What went wrong, without values of settings.
        message: String,
    },
    /// A restore drill begins: the newest archive is put back in a place of its own.
    DrillStarted {
        /// When.
        time: u64,
        /// Who asked.
        by: Option<Asker>,
    },
    /// A restore drill ended.
    DrillFinished {
        /// When.
        time: u64,
        /// Whether the restored copy worked.
        succeeded: bool,
    },
    /// The backups are about to be copied to the storage.
    CopyStarted {
        /// When.
        time: u64,
        /// Who asked.
        by: Option<Asker>,
    },
    /// Copying them ended.
    CopyFinished {
        /// When.
        time: u64,
        /// Whether the copy is complete.
        succeeded: bool,
    },
    /// From here on no release may change the stack.
    HoldStarted {
        /// When.
        time: u64,
        /// Who holds them.
        by: Option<Asker>,
        /// Why.
        reason: Reason,
    },
    /// Releases may change the stack again.
    HoldEnded {
        /// When.
        time: u64,
        /// Who ended it.
        by: Option<Asker>,
    },
}

/// A time in which no release may change the stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    /// When it began.
    pub started: u64,
    /// Why.
    pub reason: ProgramText,
    /// Who holds them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Asker>,
    /// When it ended; absent while it is in force.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// Who ended it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<Asker>,
}

impl Hold {
    /// ` by ann`, or nothing when that was not written down.
    #[must_use]
    pub fn whose(&self) -> String {
        self.by
            .as_ref()
            .map(|by| format!(" by {}", by.shown()))
            .unwrap_or_default()
    }

    /// The hold in force, as a reason that nothing goes on. It goes to everybody who sees how the stack is, so
    /// it names nobody.
    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "releases are held since {}: {}",
            utc(self.started),
            self.reason
        )
    }

    fn told(&self) -> String {
        let ended = self.ended.map_or_else(
            || "in force".to_owned(),
            |ended| {
                let by = self
                    .ended_by
                    .as_ref()
                    .map(|by| format!(" by {}", by.shown()));
                format!("ended {}{}", utc(ended), by.unwrap_or_default())
            },
        );
        format!("releases held{}, {ended}: {}", self.whose(), self.reason)
    }
}

/// A standalone backup, independent of the state of a version change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// When it began.
    pub started: u64,
    /// When it ended, absent if it was interrupted.
    pub finished: Option<u64>,
    /// Whether the backup succeeded, absent if it was interrupted.
    pub succeeded: Option<bool>,
    /// Who asked.
    pub by: Option<Asker>,
    /// The version in the env file then, when that was written down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Version>,
}

/// The backups were sent to the storage, or were meant to be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copied {
    /// When it began.
    pub started: u64,
    /// When it ended, absent if it was interrupted.
    pub finished: Option<u64>,
    /// Whether the copy is complete, absent if it was interrupted.
    pub succeeded: Option<bool>,
    /// Who asked.
    pub by: Option<Asker>,
}

/// The data of the stack went back to a backup, or was meant to. The version stayed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restore {
    /// When it began.
    pub started: u64,
    /// When it ended, absent if it was interrupted.
    pub finished: Option<u64>,
    /// Whether the data is back, absent if it was interrupted.
    pub succeeded: Option<bool>,
    /// Whether something showed that the version works on it; absent when it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proven: Option<bool>,
    /// The name of the backup. The stack or its script gave it.
    pub backup: ProgramText,
    /// When that backup was made.
    pub made: u64,
    /// The version.
    pub version: Version,
    /// The moment of the backup that was made just before; absent when a person went without.
    pub kept: Option<u64>,
    /// What went wrong.
    pub message: ProgramText,
    /// Who asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Asker>,
}

impl Restore {
    /// The restore in one sentence, without its message.
    #[must_use]
    pub fn sentence(&self) -> String {
        format!("{}, {}", self.told(), utc(self.started))
    }

    fn told(&self) -> String {
        let what = format!("data put back to {}", utc(self.made));
        match self.succeeded {
            Some(true) => what,
            Some(false) => format!("{what} failed"),
            None => format!("{what} was interrupted, or still runs"),
        }
    }

    /// What follows the moment: the health, or what went wrong.
    fn rest(&self) -> String {
        match (self.succeeded, self.proven) {
            (Some(true), Some(true)) => "; its health was verified".to_owned(),
            (Some(true), Some(false)) => "; its health was not verified".to_owned(),
            _ if self.message.is_empty() => String::new(),
            _ => format!(": {}", self.message),
        }
    }

    fn outcome(&self) -> Outcome {
        match (self.succeeded, self.proven) {
            (Some(true), Some(false)) => Outcome::Unknown,
            (Some(true), _) => Outcome::Ok,
            (Some(false), _) => Outcome::Fail,
            (None, _) => Outcome::Warn,
        }
    }
}

impl Backup {
    fn told(&self) -> &'static str {
        match self.succeeded {
            Some(true) => "backup succeeded",
            Some(false) => "backup failed",
            None => "backup was interrupted or still runs",
        }
    }

    fn sentence(&self) -> String {
        format!("{}, {}", self.told(), utc(self.started))
    }

    fn outcome(&self) -> Outcome {
        match self.succeeded {
            Some(true) => Outcome::Ok,
            Some(false) => Outcome::Fail,
            None => Outcome::Warn,
        }
    }
}

/// A restore drill. It changes nothing in the stack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drill {
    /// When it began.
    pub started: u64,
    /// When it ended, absent if it was interrupted.
    pub finished: Option<u64>,
    /// Whether the restored copy worked, absent if it was interrupted.
    pub succeeded: Option<bool>,
    /// Who asked.
    pub by: Option<Asker>,
}

/// One change, put together from its events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    /// The kind of change.
    pub kind: Kind,
    /// The last version known to work.
    pub from: Version,
    /// The version asked for.
    pub to: Version,
    /// When it began.
    pub started: u64,
    /// When the first attempt began that was not finished or taken back yet. It names the backup.
    pub first: u64,
    /// The moment before the database could change; absent while it cannot have changed.
    pub before: Option<u64>,
    /// When it ended; absent when it was interrupted.
    pub finished: Option<u64>,
    /// How it ended; absent when it was interrupted.
    pub ending: Option<Ending>,
    /// Whether something showed that the version works, and not only that it runs. Absent when the change
    /// failed, or that was not written down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proven: Option<bool>,
    /// What went wrong.
    pub message: ProgramText,
    /// Who asked for it; absent when that was not written down.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Asker>,
    /// Which deployment from another machine it is, when that was written down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deployment: Option<DeploymentId>,
    /// Under which number the files of `from` are kept, when the change brought new ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<DeploymentId>,
    /// What spoke against it, and why it went on all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub let_through: Option<LetThrough>,
    /// The name of the backup whose data goes back with a version that a person chose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<ProgramText>,
    /// Whether it went back after a failed update without a word of a person. An older Orcargo did not write it down.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_itself: bool,
}

impl Attempt {
    /// Whether a version known to work runs, so nobody has to decide anything.
    #[must_use]
    pub fn settled(&self) -> bool {
        matches!(self.ending, Some(Ending::Succeeded | Ending::Restored))
    }

    /// The change in one sentence.
    #[must_use]
    pub fn sentence(&self) -> String {
        let (what, rest) = self.told();
        format!("{what}, {}{rest}", utc(self.started))
    }

    /// The sentence without its moment: what happened, and what follows the moment.
    fn told(&self) -> (String, String) {
        let (what, mut rest) = self.ended();
        if let Some(passed) = &self.let_through {
            rest = format!("{rest}; {}", passed.sentence());
        }
        (what, rest)
    }

    fn ended(&self) -> (String, String) {
        let what = change_words(self.kind, Some(&self.from), Some(&self.to));
        match self.ending {
            Some(Ending::Succeeded) => {
                let health = match self.proven {
                    Some(true) => "; its health was verified",
                    Some(false) => "; its health was not verified",
                    None => "",
                };
                (what, health.to_owned())
            }
            Some(Ending::Restored) => (
                format!("{what} failed"),
                format!("; {} runs again: {}", self.from, self.message),
            ),
            Some(Ending::Failed) => (format!("{what} failed"), format!(": {}", self.message)),
            None => (
                format!("{what} was interrupted, or still runs"),
                String::new(),
            ),
        }
    }

    fn outcome(&self) -> Outcome {
        match self.ending {
            Some(Ending::Succeeded) if self.proven == Some(false) => Outcome::Unknown,
            Some(Ending::Succeeded) => Outcome::Ok,
            Some(Ending::Failed) => Outcome::Fail,
            Some(Ending::Restored) | None => Outcome::Warn,
        }
    }
}

/// What a version change set out to do.
#[must_use]
pub(crate) fn change_words(kind: Kind, from: Option<&Version>, to: Option<&Version>) -> String {
    fn named(version: Option<&Version>) -> &dyn std::fmt::Display {
        match version {
            Some(version) => version,
            None => &"an unknown version",
        }
    }

    let to = named(to);
    match kind {
        Kind::Update => format!("update from {} to {to}", named(from)),
        Kind::Rollback => format!("back from {} to {to}", named(from)),
        Kind::Install => format!("first start of {to}"),
    }
}

/// Every change of one environment, oldest first.
#[derive(Debug, Default, Serialize)]
pub struct History {
    /// The changes.
    pub attempts: Vec<Attempt>,
    /// Standalone backups, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub backups: Vec<Backup>,
    /// The times the data went back to a backup, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub restores: Vec<Restore>,
    /// Restore drills, oldest first. Empty means that none was written down.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub drills: Vec<Drill>,
    /// Copies of the backups that were sent to the storage, oldest first.
    #[serde(default)]
    pub copies: Vec<Copied>,
    /// The times in which releases were held, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<Hold>,
}

/// The folder that Orcargo makes beside `orcargo.yaml`.
pub(crate) const FOLDER: &str = ".orcargo";

/// The folder where this tool keeps its own files of one environment.
#[must_use]
pub fn folder(stack: &Stack) -> PathBuf {
    stack.folder.join(FOLDER).join(&stack.environment)
}

fn file(stack: &Stack) -> PathBuf {
    folder(stack).join("history.jsonl")
}

/// Reads the file as written, or returns empty text when there is no file.
///
/// # Errors
/// When the file is there but cannot be read.
pub(crate) fn written(stack: &Stack, machine: &dyn Machine) -> Result<String, HistoryError> {
    let path = file(stack);
    match machine.read(&path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(source) => Err(HistoryError { path, source }),
    }
}

impl History {
    /// The hold in force.
    #[must_use]
    pub fn hold(&self) -> Option<&Hold> {
        self.holds.last().filter(|hold| hold.ended.is_none())
    }

    /// The last restore, while it left the data in doubt: it did not succeed, and nothing that succeeded came
    /// after it.
    #[must_use]
    pub fn restore_open(&self) -> Option<&Restore> {
        self.restore_open_at(u64::MAX)
    }

    /// The same as it stood at a moment. The backup just before a restore can end in the second in which the
    /// restore begins, and belongs to the time before it.
    pub(crate) fn restore_open_at(&self, time: u64) -> Option<&Restore> {
        let over = |finished: Option<u64>| finished.is_some_and(|finished| finished <= time);
        let last = self.restores.iter().rfind(|one| one.started < time)?;
        let good = last.succeeded == Some(true) && over(last.finished);
        let settled = self.attempts.iter().any(|attempt| {
            attempt.started >= last.started
                && attempt.ending == Some(Ending::Succeeded)
                && over(attempt.finished)
        });
        (!good && !settled).then_some(last)
    }

    /// Reads the history; without a file it is empty.
    ///
    /// # Errors
    /// When the file is there but cannot be read.
    pub fn read(stack: &Stack, machine: &dyn Machine) -> Result<Self, HistoryError> {
        written(stack, machine).map(|text| Self::parse(&text))
    }

    pub(crate) fn parse(text: &str) -> Self {
        let mut history = Self::default();
        // A line cut off by a crash is left out. That is safe: an event is written before its action,
        // so the action did not happen.
        for event in text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
        {
            match event {
                Event::Started {
                    time,
                    kind,
                    from,
                    to,
                    first,
                    before,
                    by,
                    deployment,
                    files,
                    let_through,
                    backup,
                    by_itself,
                } => {
                    history.attempts.push(Attempt {
                        kind,
                        from,
                        to,
                        started: time,
                        first,
                        before,
                        finished: None,
                        ending: None,
                        proven: None,
                        message: ProgramText::default(),
                        by,
                        deployment,
                        files,
                        let_through,
                        backup: backup.map(|name| name.to_string().into()),
                        by_itself,
                    });
                }
                Event::DatabaseTouched { time } => {
                    if let Some(last) = history.attempts.last_mut() {
                        last.before = last.before.or(Some(time));
                    }
                }
                Event::Finished {
                    time,
                    ending,
                    message,
                    proven,
                } => {
                    if let Some(last) = history.attempts.last_mut() {
                        last.finished = Some(time);
                        last.ending = Some(ending);
                        last.proven = proven;
                        last.message = message.into();
                    }
                }
                Event::BackupStarted { time, by, version } => history.backups.push(Backup {
                    started: time,
                    finished: None,
                    succeeded: None,
                    by,
                    version,
                }),
                Event::BackupFinished { time, succeeded } => {
                    if let Some(last) = history.backups.last_mut() {
                        last.finished = Some(time);
                        last.succeeded = Some(succeeded);
                    }
                }
                Event::RestoreStarted { .. } | Event::RestoreFinished { .. } => {
                    history.note_restore(event);
                }
                // Kept in the file for whoever asks what went away; it is no change of a version.
                Event::BackupsRemoved { .. } => {}
                Event::DrillStarted { .. } | Event::DrillFinished { .. } => {
                    history.note_drill(event);
                }
                Event::CopyStarted { .. } | Event::CopyFinished { .. } => {
                    history.note_copy(event);
                }
                Event::HoldStarted { time, by, reason } => {
                    history.end_hold(time, by.as_ref());
                    history.holds.push(Hold {
                        started: time,
                        reason: reason.to_string().into(),
                        by,
                        ended: None,
                        ended_by: None,
                    });
                }
                Event::HoldEnded { time, by } => history.end_hold(time, by.as_ref()),
            }
        }
        history
    }

    /// The start or the end of a restore.
    fn note_restore(&mut self, event: Event) {
        match event {
            Event::RestoreStarted {
                time,
                backup,
                made,
                version,
                kept,
                by,
            } => self.restores.push(Restore {
                started: time,
                finished: None,
                succeeded: None,
                proven: None,
                backup: String::from(backup).into(),
                made,
                version,
                kept,
                message: ProgramText::default(),
                by,
            }),
            Event::RestoreFinished {
                time,
                succeeded,
                proven,
                message,
            } => {
                if let Some(last) = self.restores.last_mut() {
                    last.finished = Some(time);
                    last.succeeded = Some(succeeded);
                    last.proven = proven;
                    last.message = message.into();
                }
            }
            _ => {}
        }
    }

    /// The start or the end of a copy to the storage.
    fn note_drill(&mut self, event: Event) {
        match event {
            Event::DrillStarted { time, by } => self.drills.push(Drill {
                started: time,
                finished: None,
                succeeded: None,
                by,
            }),
            Event::DrillFinished { time, succeeded } => {
                if let Some(last) = self.drills.last_mut() {
                    last.finished = Some(time);
                    last.succeeded = Some(succeeded);
                }
            }
            _ => {}
        }
    }

    fn note_copy(&mut self, event: Event) {
        match event {
            Event::CopyStarted { time, by } => self.copies.push(Copied {
                started: time,
                finished: None,
                succeeded: None,
                by,
            }),
            Event::CopyFinished { time, succeeded } => {
                if let Some(last) = self.copies.last_mut() {
                    last.finished = Some(time);
                    last.succeeded = Some(succeeded);
                }
            }
            _ => {}
        }
    }

    fn end_hold(&mut self, time: u64, by: Option<&Asker>) {
        if let Some(open) = self.holds.last_mut().filter(|hold| hold.ended.is_none()) {
            open.ended = Some(time);
            open.ended_by = by.cloned();
        }
    }

    /// The history as text for a pipe or a file, newest first.
    #[must_use]
    pub fn text(&self) -> String {
        let events = self.newest_first(
            |attempt| (attempt.started, attempt.sentence()),
            |backup| (backup.started, backup.sentence()),
            |restore| {
                let line = restore.sentence() + &restore.rest();
                (restore.started, line)
            },
            |hold| {
                let line = format!("{}, {}", hold.told(), utc(hold.started));
                (hold.started, line)
            },
        );
        if events.is_empty() {
            return "Nothing was updated yet.\n".to_owned();
        }
        events.into_iter().map(|(_, line)| line + "\n").collect()
    }

    /// The history as a table for a terminal, newest first, with the head of every report.
    #[must_use]
    pub fn terminal_text(
        &self,
        name: &str,
        environment: &str,
        color: bool,
        width: Option<usize>,
    ) -> String {
        let mut text = heading("orcargo history", name, environment, color, width);
        let events = self.newest_first(
            |attempt| {
                let (what, rest) = attempt.told();
                let what = format!("{what}{rest}");
                (attempt.started, (attempt.outcome(), what))
            },
            |backup| {
                let what = backup.told().to_owned();
                (backup.started, (backup.outcome(), what))
            },
            |restore| {
                let what = restore.told() + &restore.rest();
                (restore.started, (restore.outcome(), what))
            },
            |hold| (hold.started, (Outcome::Ok, hold.told())),
        );
        if events.is_empty() {
            text.push_str("Nothing was updated yet.\n");
            return text;
        }
        let events: Vec<_> = events
            .into_iter()
            .map(|(time, (outcome, what))| (outcome, utc(time), what))
            .collect();
        let mut rows = vec![vec!["", "When", "What happened"]];
        rows.extend(
            events
                .iter()
                .map(|(outcome, when, what)| vec![outcome.mark(), when.as_str(), what.as_str()]),
        );
        let fit = width.map(|width| Fit { width, names: &[] });
        text.push_str(&table(&rows, color, fit));
        text
    }

    /// The changes, backups, restores and holds together, each as the caller wants it beside its moment.
    fn newest_first<T>(
        &self,
        attempt: impl Fn(&Attempt) -> (u64, T),
        backup: impl Fn(&Backup) -> (u64, T),
        restore: impl Fn(&Restore) -> (u64, T),
        hold: impl Fn(&Hold) -> (u64, T),
    ) -> Vec<(u64, T)> {
        let mut events: Vec<_> = self
            .attempts
            .iter()
            .map(attempt)
            .chain(self.backups.iter().map(backup))
            .chain(self.restores.iter().map(restore))
            .chain(self.holds.iter().map(hold))
            .collect();
        events.sort_by_key(|(time, _)| *time);
        events.reverse();
        events
    }
}

/// Writes one event.
///
/// # Errors
/// When the file cannot be written.
pub fn write(stack: &Stack, machine: &dyn Machine, event: &Event) -> Result<(), HistoryError> {
    let path = file(stack);
    // The empty line in front ends a line that a crash may have cut off.
    let line = serde_json::to_string(event).map_err(std::io::Error::from);
    line.and_then(|line| machine.append(&path, &format!("\n{line}")))
        .map_err(|source| HistoryError { path, source })
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = r#"{"event":"started","time":100,"kind":"update","from":"1.0","to":"1.1","first":100,"before":null}"#;

    #[test]
    fn puts_events_together() {
        let text = format!(
            "{START}\n{}\n{}\n",
            r#"{"event":"database_touched","time":110}"#,
            r#"{"event":"finished","time":120,"ending":"failed","message":"no"}"#
        );
        let history = History::parse(&text);
        let last = history.attempts.last().unwrap();
        assert!(last.before == Some(110) && !last.settled());
        assert_eq!(last.finished, Some(120));
    }

    #[test]
    fn a_drill_that_failed_differs_from_one_that_was_broken_off_and_from_none() {
        let started = r#"{"event":"drill_started","time":130,"by":null}"#;
        let failed = r#"{"event":"drill_finished","time":140,"succeeded":false}"#;
        let history = History::parse(&format!("{START}\n{started}\n{failed}\n{started}\n"));
        let seen: Vec<_> = history.drills.iter().map(|drill| drill.succeeded).collect();
        assert_eq!(seen, [Some(false), None]);
        // The change of a version beside it stays as it was.
        assert_eq!(
            (history.attempts.len(), history.attempts[0].finished),
            (1, None)
        );
        assert_eq!(History::parse(START).drills, Vec::new());
    }

    #[test]
    fn in_a_terminal_it_is_a_report_like_the_others_and_a_pipe_reads_it_as_before() {
        let failed = r#"{"event":"finished","time":120,"ending":"failed","message":"the step stopped with a long explanation of what to do next"}"#;
        let history = History::parse(&format!("{START}\n{failed}\n"));
        assert_eq!(
            history.text(),
            "update from 1.0 to 1.1 failed, 1970-01-01 00:01:40+00: \
             the step stopped with a long explanation of what to do next\n"
        );
        let text = history.terminal_text("shop", "dev", false, Some(60));
        assert!(
            text.starts_with("orcargo history  ·  shop  dev\n\n"),
            "{text}"
        );
        assert!(text.contains("When"), "{text}");
        assert!(
            text.contains("  FAIL  1970-01-01 00:01:40+00  update"),
            "{text}"
        );
        assert!(
            text.lines().all(|line| line.chars().count() <= 60),
            "{text}"
        );
        assert!(history
            .terminal_text("shop", "dev", true, None)
            .contains("\x1b[1;31m"));
    }

    #[test]
    fn a_line_cut_off_by_a_crash_hides_nothing_before_or_after_it() {
        let text = format!("{START}\n{{\"event\":\"fini\n\n{START}\n");
        let history = History::parse(&text);
        assert_eq!(history.attempts.len(), 2);
        assert!(!history.attempts[0].settled());
    }
}
