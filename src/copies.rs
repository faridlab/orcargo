//! Copies of the backups in S3 storage, sealed with a passphrase. A helper container with `restic` sends and
//! fetches them, so nothing has to be installed, and they open with `restic` alone too.
//!
//! Orcargo only adds copies. It never removes one, so the key on the server needs no right to delete them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::asker::Asker;
use crate::config::Stack;
use crate::history::{self, Event, History, HistoryError};
use crate::lock::{self, LockError};
use crate::machine::{Machine, RunError};
use crate::probe::{clean, message_of};
use crate::report::{Finding, Outcome};
use crate::secret::Secret;
use crate::settings::Settings;
use crate::units::Length;
use crate::{backup, panel_copies, retention};

/// restic 0.20.0 for every kind of processor. The digest holds what runs with the key and the backups.
const IMAGE: &str =
    "restic/restic:0.20.0@sha256:93999df80d4ac6cb148e82d2ef1fe6a81996f17ff535e772723538211b31555a";
/// The file with the storage and its keys of an app made in the panel, beside its history.
const CHOICE: &str = "backup-copy.env";
const LOCK: &str = "backup-copy.lock";
/// The fewest characters of the passphrase.
pub(crate) const SHORTEST: usize = 12;
/// Getting the image can take long; a question to the storage has a limit of its own in the container.
const LIMIT: Duration = Duration::from_mins(10);
/// How long a new backup may wait for its copy before that is a problem.
const SOON: Duration = Duration::from_mins(15);
/// How long whoever made a backup may take to begin sending it, before the panel does it.
const BEGIN: Duration = Duration::from_mins(2);
/// How long one that failed waits for the next try.
pub(crate) const AGAIN: Duration = Duration::from_hours(1);
pub(crate) const LABEL: &str = "backup copy";

/// Without a limit restic asks again for a quarter of an hour when the key is wrong. It is ended without a word
/// of its own, so that the last line is what the storage answered. The exit code goes to the output, as it says
/// which of the things is wrong.
const LOOK: &str =
    "code=0; timeout -s KILL 60 restic --no-cache cat config > /dev/null || code=$?; echo \"$code\"";
const SEND: &str = r#"exec docker run --rm --init --env-file "$ORCARGO_COPY_ENV" --mount "type=bind,source=$ORCARGO_COPY_FOLDER,target=/copy,readonly" "$ORCARGO_COPY_IMAGE" backup --json --quiet --no-cache --host "$ORCARGO_COPY_HOST" --exclude '/copy/.orcargo-fetch.*' --exclude '/copy/.partial.*' /copy"#;
const FETCH: &str = r#"exec docker run --rm --init --user "$ORCARGO_COPY_USER" --env-file "$ORCARGO_COPY_ENV" -e ORCARGO_COPY -e ORCARGO_COPY_HOST --mount "type=bind,source=$ORCARGO_COPY_FOLDER,target=/copy" --entrypoint sh "$ORCARGO_COPY_IMAGE" -ec "$ORCARGO_COPY_SCRIPT""#;
/// Everything arrives apart and is moved to its place whole, so a broken connection leaves no half backup that
/// looks like a good one. What is there already stays.
const BRING: &str = r#"
bring() {
  for entry in "$1"/* "$1"/.[!.]*; do
    [ -e "$entry" ] || [ -L "$entry" ] || continue
    there="$2/${entry##*/}"
    if [ ! -e "$there" ] && [ ! -L "$there" ]; then
      mv "$entry" "$there"
      echo "fetched ${there#/copy/}"
    elif [ -d "$entry" ] && [ ! -L "$entry" ] && [ -d "$there" ] && [ ! -L "$there" ]; then
      bring "$entry" "$there"
    else
      echo "kept ${there#/copy/}"
    fi
  done
}
rm -rf /copy/.orcargo-fetch.*
work="$(mktemp -d /copy/.orcargo-fetch.XXXXXX)"
trap 'rm -rf "$work"' EXIT
restic --no-cache --quiet restore --host "$ORCARGO_COPY_HOST" --target "$work" "$ORCARGO_COPY:/copy"
bring "$work" /copy
"#;

/// Why there is no copy, or why one was not fetched.
#[derive(Debug, Error)]
pub enum CopyError {
    /// Nobody told Orcargo where the copies go.
    #[error("no storage for copies is set: set `backup.copy` for this environment, or give a catalogue app its file with `orcargo copies init --env-file <file>`")]
    NotSet,
    /// The panel has no storage.
    #[error("this panel has no storage for copies: give it one with `orcargo panel copies init --env-file <file>`")]
    PanelNotSet,
    /// `--env-file` is for catalogue apps.
    #[error("the settings file names the file with the storage in `backup.copy.env_file`; put it there and leave out `--env-file`")]
    NamedInSettings,
    /// The file with the storage cannot be used.
    #[error("the file with the storage, {path}: {reason}")]
    Storage {
        /// The file.
        path: PathBuf,
        /// What is wrong, without a value of it.
        reason: String,
    },
    /// A folder that Docker cannot be given.
    #[error("the folder {0} has a comma or a quote in its name, which cannot be given to Docker")]
    Folder(PathBuf),
    /// The folder with the backups is not there.
    #[error("there is no folder {0} with backups")]
    NoFolder(PathBuf),
    /// Another one is sent or fetched.
    #[error(transparent)]
    Lock(#[from] LockError),
    /// Docker could not be started.
    #[error(transparent)]
    Run(#[from] RunError),
    /// Nothing was made in the storage yet.
    #[error("there is no repository in the storage yet, or its address is another one: make it with `orcargo copies init`")]
    NoRepository,
    /// The passphrase does not open the copies.
    #[error("the passphrase in RESTIC_PASSWORD does not open the copies in the storage")]
    Passphrase,
    /// It did not answer, or refused.
    #[error("the storage cannot be used: {0}")]
    Refused(String),
    /// restic failed on the way.
    #[error("the copy is not complete: {0}")]
    Broken(String),
    /// The folder held no file.
    #[error("no backup was in {0}, so the copy is empty")]
    Empty(PathBuf),
    /// No copy has this name.
    #[error("there is no copy {0} of this stack; `orcargo copies list` shows them")]
    Unknown(String),
    /// Its start or its end could not be written down.
    #[error(transparent)]
    History(#[from] HistoryError),
}

/// Where the copies of a stack, or of the panel, come from and go to.
pub(crate) struct Target {
    /// The file with the storage and its keys, as `docker run --env-file` reads it.
    pub(crate) env: PathBuf,
    /// The folder with the backups.
    pub(crate) folder: PathBuf,
    /// The name that every copy carries, so that several stacks can share a repository.
    pub(crate) host: String,
    /// Since when it is this storage, for a file that Orcargo keeps. What was sent before went somewhere else.
    pub(crate) since: Option<u64>,
}

/// When a file that Orcargo keeps was written.
pub(crate) fn kept_since(machine: &dyn Machine, file: &Path) -> Option<u64> {
    let time = machine.nonempty_file_time(file).ok()??;
    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_secs())
}

/// The history with the copies in this storage only.
pub(crate) fn history_since(
    stack: &Stack,
    machine: &dyn Machine,
    since: Option<u64>,
) -> Result<History, HistoryError> {
    let mut history = History::read(stack, machine)?;
    history
        .copies
        .retain(|copy| since.is_none_or(|since| copy.started >= since));
    Ok(history)
}

pub(crate) fn choice_file(stack: &Stack) -> PathBuf {
    history::folder(stack).join(CHOICE)
}

/// A stack has a `-` in this name, so the panel can have one without.
fn host(stack: &Stack) -> String {
    format!("{}-{}", stack.name, stack.environment)
}

impl Target {
    /// Nothing when nobody asked for copies.
    fn of(stack: &Stack, machine: &dyn Machine) -> Option<Self> {
        let set = stack
            .settings
            .backup
            .as_ref()
            .and_then(|backup| backup.copy.as_ref());
        if let Some(copy) = set {
            return Some(Self {
                env: stack.path(&copy.env_file),
                folder: stack.path(&copy.folder),
                host: host(stack),
                since: None,
            });
        }
        if !backup::stops_app(stack) {
            return None;
        }
        // An app with a file of its own keeps it; the others use the one of their panel.
        let own = choice_file(stack);
        let env = if machine.exists(&own) {
            own
        } else {
            panel_copies::choice_of(stack).filter(|env| machine.exists(env))?
        };
        Some(Self {
            since: kept_since(machine, &env),
            env,
            folder: retention::folder(stack),
            host: host(stack),
        })
    }
}

/// The storage, ready to be asked.
pub(crate) struct Storage<'a> {
    machine: &'a dyn Machine,
    env: String,
    folder: PathBuf,
    host: String,
    /// What the file holds, to hide it in what is told.
    secrets: Settings,
}

impl<'a> Storage<'a> {
    pub(crate) fn new(machine: &'a dyn Machine, target: Target) -> Result<Self, CopyError> {
        let wrong = |reason: String| CopyError::Storage {
            path: target.env.clone(),
            reason,
        };
        let text = machine
            .read(&target.env)
            .map_err(|error| wrong(format!("cannot be read: {}", error.kind())))?;
        verify(&text).map_err(wrong)?;
        let env = target
            .env
            .to_str()
            .ok_or_else(|| wrong("its name is not text".to_owned()))?
            .to_owned();
        let named = target.folder.to_str();
        if named.is_none_or(|name| name.contains([',', '"', '\n'])) {
            return Err(CopyError::Folder(target.folder));
        }
        Ok(Self {
            machine,
            env,
            folder: target.folder,
            host: target.host,
            secrets: Settings::parse(&text),
        })
    }

    /// The passphrase that opens the copies.
    pub(crate) fn passphrase(&self) -> Secret {
        let text = self.secrets.get("RESTIC_PASSWORD").unwrap_or_default();
        Secret::from(text.as_bytes().to_vec())
    }

    /// Runs restic without the folder.
    fn ask(&self, entrypoint: &str, args: &[&str]) -> Result<crate::machine::Output, CopyError> {
        let mut all = vec!["run", "--rm", "--init", "--env-file", &self.env];
        all.extend(["--entrypoint", entrypoint, IMAGE]);
        all.extend(args);
        Ok(self.machine.run("docker", &all, LIMIT)?)
    }

    /// Whether the repository is there and opens. A storage that does not answer is an error.
    fn look(&self) -> Result<(), CopyError> {
        let output = self.ask("sh", &["-c", LOOK])?;
        let said = || message_of(&self.secrets, &output.stderr);
        match output.stdout.trim() {
            "0" if output.success => Ok(()),
            "10" => Err(CopyError::NoRepository),
            "12" => Err(CopyError::Passphrase),
            // What the shells answer when `timeout` ended the program.
            "124" | "137" => {
                let last = output.stderr.lines().rev().find_map(answer);
                let last = message_of(&self.secrets, last.unwrap_or_default());
                Err(CopyError::Refused(if last.is_empty() {
                    "it did not answer within a minute".to_owned()
                } else {
                    format!("no good answer within a minute: {last}")
                }))
            }
            _ => Err(CopyError::Refused(said())),
        }
    }

    fn step(
        &self,
        line: &str,
        more: &[(&str, &str)],
        show: &mut dyn FnMut(&str),
    ) -> Result<bool, CopyError> {
        let folder = self.folder.to_string_lossy();
        let mut variables = vec![
            ("ORCARGO_COPY_ENV", self.env.as_str()),
            ("ORCARGO_COPY_FOLDER", &*folder),
            ("ORCARGO_COPY_HOST", &self.host),
            ("ORCARGO_COPY_IMAGE", IMAGE),
        ];
        variables.extend(more);
        Ok(self.machine.step(line, &variables, show)?)
    }

    pub(crate) fn copies(&self) -> Result<Vec<Copy>, CopyError> {
        self.look()?;
        let args = ["--no-cache", "--json", "snapshots", "--host", &self.host];
        let output = self.ask("restic", &args)?;
        if !output.success {
            let said = message_of(&self.secrets, &output.stderr);
            return Err(CopyError::Refused(said));
        }
        let mut copies: Vec<Copy> = serde_json::from_str(&output.stdout)
            .map_err(|_| CopyError::Refused("the list of copies is not readable".to_owned()))?;
        copies.sort_by(|one, other| other.time.cmp(&one.time));
        Ok(copies)
    }
}

/// What the storage answered, in a line like `Stat(<config/>) returned error, retrying after 1.3s: <answer>`. Other
/// lines, such as the word of a shell about the end of a program, say nothing about the storage.
fn answer(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("retrying after ")?;
    rest.split_once(": ").map(|(_, answer)| answer)
}

/// Looks whether the file holds what restic needs, in the form that Docker reads: a quote would become a part of
/// the value.
fn verify(text: &str) -> Result<(), String> {
    let mut found = std::collections::BTreeMap::new();
    for (at, line) in text.split('\n').enumerate() {
        let at = at.saturating_add(1);
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| format!("line {at} must be `NAME=value`"))?;
        if !(name.starts_with("RESTIC_") || name.starts_with("AWS_")) || name.contains(' ') {
            return Err(format!(
                "line {at} must begin with a name such as RESTIC_REPOSITORY or AWS_ACCESS_KEY_ID"
            ));
        }
        if value.starts_with(['"', '\'']) || value.trim() != value {
            return Err(format!(
                "{name} has quotes, or a space or another invisible character at an end, which would become a part of it"
            ));
        }
        found.insert(name, value);
    }
    for name in [
        "RESTIC_REPOSITORY",
        "RESTIC_PASSWORD",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
    ] {
        if found.get(name).is_none_or(|value| value.is_empty()) {
            return Err(format!("{name} is missing"));
        }
    }
    let of = |name| found.get(name).copied().unwrap_or_default();
    if !of("RESTIC_REPOSITORY").starts_with("s3:") {
        return Err("RESTIC_REPOSITORY must begin with `s3:`".to_owned());
    }
    if of("RESTIC_PASSWORD").chars().count() < SHORTEST {
        return Err(format!(
            "RESTIC_PASSWORD needs at least {SHORTEST} characters"
        ));
    }
    Ok(())
}

/// One copy in the storage.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Copy {
    /// Its name in the storage.
    pub id: String,
    /// When it was made, as restic writes it, in UTC.
    pub time: String,
    /// What it holds; absent for one that an old restic made.
    pub summary: Option<Held>,
}

/// What a copy holds.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Held {
    /// How many files.
    #[serde(rename = "total_files_processed")]
    pub files: u64,
    /// Their length together.
    #[serde(rename = "total_bytes_processed")]
    pub bytes: u64,
}

impl Copy {
    /// The part of its name that is enough to tell it from others.
    #[must_use]
    pub fn short(&self) -> &str {
        self.id.get(..8).unwrap_or(&self.id)
    }

    /// Its time for a person, like `2026-12-30 10:29:58`.
    #[must_use]
    pub fn shown_time(&self) -> String {
        self.time.get(..19).unwrap_or(&self.time).replace('T', " ")
    }
}

/// A copy that was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// Its name in the storage.
    pub id: String,
    /// How many files it holds.
    pub files: u64,
    /// Their length together.
    pub bytes: u64,
    /// How much was new and went over the line.
    pub new_bytes: u64,
}

#[derive(Deserialize)]
struct Summary {
    snapshot_id: Option<String>,
    total_files_processed: u64,
    total_bytes_processed: u64,
    data_added_packed: u64,
}

pub(crate) fn hold(stack: &Stack) -> Result<CopyLock, LockError> {
    let path = history::folder(stack).join(LOCK);
    let busy = "a copy of the backups is being sent or fetched now";
    lock::hold(stack, &path, busy).map(CopyLock)
}

/// The lock of the copies of a stack, until this is dropped.
pub(crate) struct CopyLock(std::fs::File);

impl Drop for CopyLock {
    fn drop(&mut self) {
        // Closing the file is not enough: a program that another thread starts at this moment has it open too
        // for an instant, and the lock would seem to be held on.
        drop(self.0.unlock());
    }
}

/// Makes the repository in the storage, or finds the one that is there. `text` is the file for a catalogue app,
/// which is kept beside its history once the storage answered. The answer is whether a new one was made.
///
/// # Errors
/// Why the storage cannot be used; nothing is kept then.
pub fn init(stack: &Stack, machine: &dyn Machine, given: Option<&Path>) -> Result<bool, CopyError> {
    let set = stack
        .settings
        .backup
        .as_ref()
        .is_some_and(|backup| backup.copy.is_some());
    let target = match given {
        Some(_) if set => return Err(CopyError::NamedInSettings),
        Some(_) if !backup::stops_app(stack) => return Err(CopyError::NotSet),
        Some(file) => Target {
            env: file.to_owned(),
            folder: retention::folder(stack),
            host: host(stack),
            since: None,
        },
        None => Target::of(stack, machine).ok_or(CopyError::NotSet)?,
    };
    let _lock = hold(stack)?;
    let new = Storage::new(machine, target)?.prepare()?;
    if let Some(given) = given {
        keep(machine, given, &choice_file(stack))?;
    }
    Ok(new)
}

pub(crate) fn keep(machine: &dyn Machine, given: &Path, kept: &Path) -> Result<(), CopyError> {
    let wrong = |path: &Path| {
        let path = path.to_owned();
        move |error: std::io::Error| CopyError::Storage {
            path,
            reason: error.to_string(),
        }
    };
    let text = machine.read(given).map_err(wrong(given))?;
    // The same storage once more: what was sent to it before counts on.
    if machine.read(kept).is_ok_and(|there| there == text) {
        return Ok(());
    }
    let written = if machine.exists(kept) {
        machine.replace(kept, &text)
    } else {
        machine.create_private(kept, &text)
    };
    written.map_err(wrong(kept))
}

/// Sends the folder with the backups now. The history keeps that it began and how it ended.
///
/// # Errors
/// Why there is no complete copy.
pub fn send(stack: &Stack, machine: &dyn Machine, by: Option<Asker>) -> Result<Sent, CopyError> {
    let target = Target::of(stack, machine).ok_or(CopyError::NotSet)?;
    recorded(stack, machine, by, || Storage::new(machine, target)?.send())
}

/// Does the work of sending under the lock. The history keeps that it began and how it ended.
pub(crate) fn recorded<E: From<LockError> + From<HistoryError>>(
    stack: &Stack,
    machine: &dyn Machine,
    by: Option<Asker>,
    work: impl FnOnce() -> Result<Sent, E>,
) -> Result<Sent, E> {
    let _lock = hold(stack)?;
    let begun = Event::CopyStarted {
        time: machine.now(),
        by,
    };
    history::write(stack, machine, &begun)?;
    let result = work();
    let ended = Event::CopyFinished {
        time: machine.now(),
        succeeded: result.is_ok(),
    };
    let written = history::write(stack, machine, &ended);
    // Why it failed says more than that this could not be written down.
    let sent = result?;
    written?;
    Ok(sent)
}

/// Sends a copy after a good backup, where somebody asked for copies. The lock of the stack is not needed, so a
/// slow line holds up no update.
pub fn after(
    stack: &Stack,
    machine: &dyn Machine,
    by: Option<Asker>,
) -> Option<Result<Sent, CopyError>> {
    Target::of(stack, machine)?;
    Some(send(stack, machine, by))
}

/// Whether an app of the panel has a good backup that should have been in a copy by now. One that failed is
/// tried again after a while.
#[must_use]
pub fn behind(stack: &Stack, machine: &dyn Machine) -> bool {
    let Some(target) = Target::of(stack, machine) else {
        return false;
    };
    !machine.locked(&history::folder(stack).join(LOCK))
        && history_since(stack, machine, target.since)
            .is_ok_and(|history| late(&history, machine.now()))
}

fn late(history: &History, now: u64) -> bool {
    let made = history
        .backups
        .iter()
        .filter(|backup| backup.succeeded == Some(true))
        .filter_map(|backup| backup.finished)
        .max();
    let Some(made) = made else { return false };
    match history.copies.last() {
        Some(last) if last.succeeded != Some(true) => passed(last.started, now, AGAIN),
        Some(last) if last.started >= made => false,
        // Whoever made the backup sends it too, and is left the time to begin.
        _ => passed(made, now, BEGIN),
    }
}

/// Whether so much time went by. A moment "later than now" is of a clock that went back, and holds nothing up.
pub(crate) fn passed(since: u64, now: u64, time: Duration) -> bool {
    since > now || now.saturating_sub(since) >= time.as_secs()
}

impl Storage<'_> {
    /// Makes the repository when there is none. The answer is whether a new one was made.
    pub(crate) fn prepare(&self) -> Result<bool, CopyError> {
        match self.look() {
            Ok(()) => Ok(false),
            Err(CopyError::NoRepository) => {
                let output = self.ask("restic", &["--no-cache", "init"])?;
                if !output.success {
                    let said = message_of(&self.secrets, &output.stderr);
                    return Err(CopyError::Refused(said));
                }
                self.look()?;
                Ok(true)
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn send(&self) -> Result<Sent, CopyError> {
        if !self.machine.exists(&self.folder) {
            return Err(CopyError::NoFolder(self.folder.clone()));
        }
        self.look()?;
        let (mut summary, mut said) = (None, String::new());
        let good = self.step(SEND, &[], &mut |line| match read(line) {
            Line::Summary(read) => summary = Some(read),
            Line::Said(text) if !text.trim().is_empty() => said = text,
            Line::Said(_) => {}
        })?;
        // Without the name of the copy there is no proof that it was finished.
        let sent = summary
            .filter(|_| good)
            .and_then(|summary| {
                Some(Sent {
                    id: summary.snapshot_id?,
                    files: summary.total_files_processed,
                    bytes: summary.total_bytes_processed,
                    new_bytes: summary.data_added_packed,
                })
            })
            .ok_or_else(|| CopyError::Broken(message_of(&self.secrets, &said)))?;
        if sent.files == 0 {
            return Err(CopyError::Empty(self.folder.clone()));
        }
        Ok(sent)
    }
}

enum Line {
    Summary(Summary),
    Said(String),
}

/// What one line of `restic backup --json` says.
fn read(line: &str) -> Line {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Line::Said(line.to_owned());
    };
    if value.pointer("/message_type").and_then(Value::as_str) == Some("summary") {
        if let Ok(summary) = serde_json::from_value(value) {
            return Line::Summary(summary);
        }
        return Line::Said("the summary of restic is not readable".to_owned());
    }
    let text = ["/error/message", "/message"]
        .iter()
        .find_map(|place| value.pointer(place)?.as_str());
    Line::Said(text.unwrap_or_default().to_owned())
}

/// The copies of this stack in the storage, newest first.
///
/// # Errors
/// Why they are not known.
pub fn list(stack: &Stack, machine: &dyn Machine) -> Result<Vec<Copy>, CopyError> {
    let target = Target::of(stack, machine).ok_or(CopyError::NotSet)?;
    Storage::new(machine, target)?.copies()
}

/// Brings the backups of a copy back into their folder, the newest copy when none is named. What is there
/// already stays. `show` gets a line for every file or folder.
///
/// # Errors
/// Why they did not all come back.
pub fn fetch(
    stack: &Stack,
    machine: &dyn Machine,
    wanted: Option<&str>,
    show: &mut dyn FnMut(&str),
) -> Result<Copy, CopyError> {
    let target = Target::of(stack, machine).ok_or(CopyError::NotSet)?;
    let _lock = hold(stack)?;
    // The files belong to whoever they belonged to: the restore script of an app reads them again.
    Storage::new(machine, target)?.fetch(wanted, "0:0", show)
}

impl Storage<'_> {
    /// Brings a copy into the folder. The helper works as `user`, a number and the number of a group.
    pub(crate) fn fetch(
        &self,
        wanted: Option<&str>,
        user: &str,
        show: &mut dyn FnMut(&str),
    ) -> Result<Copy, CopyError> {
        let copies = self.copies()?;
        let copy = match wanted {
            None => copies.into_iter().next(),
            // Shorter than what is shown could be another one tomorrow.
            Some(name) => copies
                .into_iter()
                .find(|copy| name.len() >= 8 && copy.id.starts_with(name)),
        };
        let copy = copy.ok_or_else(|| CopyError::Unknown(wanted.unwrap_or("at all").to_owned()))?;
        if !self.machine.exists(&self.folder) {
            self.machine
                .create_private_folder(&self.folder)
                .map_err(|_| CopyError::NoFolder(self.folder.clone()))?;
        }
        let variables = [
            ("ORCARGO_COPY", copy.id.as_str()),
            ("ORCARGO_COPY_SCRIPT", BRING),
            ("ORCARGO_COPY_USER", user),
        ];
        let mut said = String::new();
        let good = self.step(FETCH, &variables, &mut |line| {
            if line.starts_with("fetched ") || line.starts_with("kept ") {
                show(&clean(&self.secrets, line));
            } else if !line.trim().is_empty() {
                line.clone_into(&mut said);
            }
        })?;
        if good {
            Ok(copy)
        } else {
            Err(CopyError::Broken(message_of(&self.secrets, &said)))
        }
    }
}

/// How the copies stand by the history, for `status` and the alerts. The storage is not asked. Nothing for a
/// stack where nobody asked for copies.
#[must_use]
pub fn finding(stack: &Stack, machine: &dyn Machine) -> Option<Finding> {
    let target = Target::of(stack, machine)?;
    // A history that cannot be read is told by the last update.
    let history = history_since(stack, machine, target.since).ok()?;
    // Nobody has to do anything for these: the panel sends them.
    if history.copies.is_empty() && target.env != choice_file(stack) && backup::stops_app(stack) {
        let detail = "none yet; the panel sends the good backups by itself";
        return Some(Finding::new(LABEL, Outcome::Ok, detail));
    }
    let max_age = stack.settings.backup.as_ref()?.max_age;
    let sending = machine.locked(&history::folder(stack).join(LOCK));
    Some(judge(&history, max_age, sending, machine.now()))
}

/// How the copies of the panel itself stand by its history.
pub(crate) fn finding_of_panel(
    own: &Stack,
    machine: &dyn Machine,
    history: &History,
    max_age: Length,
) -> Finding {
    if history.copies.is_empty() {
        let detail = "none yet; `orcargo serve` sends the first within a minute";
        return Finding::new(LABEL, Outcome::Ok, detail);
    }
    judge(history, max_age, sending(own, machine), machine.now())
}

/// Whether a copy is being sent or fetched now.
pub(crate) fn sending(stack: &Stack, machine: &dyn Machine) -> bool {
    machine.locked(&history::folder(stack).join(LOCK))
}

fn judge(history: &History, max_age: Length, sending: bool, now: u64) -> Finding {
    let age = |time: u64| Length(Duration::from_secs(now.saturating_sub(time)));
    let good = history
        .copies
        .iter()
        .rev()
        .find(|copy| copy.succeeded == Some(true));
    let Some(last) = history.copies.last() else {
        let detail =
            "none was sent yet: run `orcargo copies init` once, then `orcargo copies send`";
        return Finding::new(LABEL, Outcome::Warn, detail);
    };
    let before = good.map_or_else(
        || "there is no good one".to_owned(),
        |copy| format!("the last good one was sent {} ago", age(copy.started)),
    );
    let (outcome, detail) = match last.succeeded {
        None if sending => (
            Outcome::Ok,
            format!("one is being sent since {}; {before}", age(last.started)),
        ),
        None => (
            Outcome::Fail,
            format!("sending broke off {} ago; {before}", age(last.started)),
        ),
        Some(false) => (
            Outcome::Fail,
            format!("sending failed {} ago; {before}", age(last.started)),
        ),
        Some(true) => {
            let age = age(last.started);
            let missing = history.backups.iter().rev().any(|backup| {
                let made = backup.finished.filter(|_| backup.succeeded == Some(true));
                made.is_some_and(|made| {
                    made > last.started && now.saturating_sub(made) > SOON.as_secs()
                })
            });
            if missing {
                (
                    Outcome::Fail,
                    format!("the newest backup is not in one; the last was sent {age} ago"),
                )
            } else if age > max_age {
                (
                    Outcome::Fail,
                    format!("the last was sent {age} ago; it may be at most {max_age} old"),
                )
            } else {
                (Outcome::Ok, format!("sent {age} ago"))
            }
        }
    };
    Finding {
        time: Some(last.started),
        ..Finding::new(LABEL, outcome, detail)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};
    use std::io;
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;

    use super::*;
    use crate::catalogue::BACKUP;
    use crate::config;
    use crate::machine::{Local, Output};

    pub(crate) const STORAGE: &str = "# where the copies go\nRESTIC_REPOSITORY=s3:https://s3.example.com/copies/shop\nRESTIC_PASSWORD=words of a passphrase\nAWS_ACCESS_KEY_ID=server\nAWS_SECRET_ACCESS_KEY=serversecret\n";
    const SUMMARY: &str = r#"{"message_type":"summary","total_files_processed":2,"total_bytes_processed":3000,"data_added_packed":1000,"snapshot_id":"6ce3fcebc789623d"}"#;
    const TWO: &str = r#"[{"id":"aaaaaaaaaaaa","time":"2026-12-29T10:29:58.7Z"},{"id":"bbbbbbbbbbbb","time":"2026-12-30T10:29:58.7Z","summary":{"total_files_processed":2,"total_bytes_processed":3000}}]"#;

    /// The files of this machine, with a pretend Docker.
    pub(crate) struct Host {
        files: Local,
        /// What the look at the storage answers, one after another; the last one stays.
        pub(crate) looks: RefCell<Vec<&'static str>>,
        pub(crate) lines: RefCell<Vec<&'static str>>,
        /// What a program that is given a text writes, on its output or as its trouble.
        pub(crate) answer: RefCell<Result<String, String>>,
        /// The texts that were given.
        pub(crate) fed: RefCell<Vec<String>>,
        pub(crate) good: Cell<bool>,
        pub(crate) ran: RefCell<Vec<String>>,
        pub(crate) clock: Cell<u64>,
        /// When the file with the storage was written.
        pub(crate) set: Cell<u64>,
    }

    impl Host {
        pub(crate) fn new(folder: PathBuf) -> Self {
            Self {
                files: Local::new(folder),
                looks: RefCell::new(vec!["0"]),
                lines: RefCell::new(vec![SUMMARY]),
                answer: RefCell::new(Ok(String::new())),
                fed: RefCell::default(),
                good: Cell::new(true),
                ran: RefCell::default(),
                clock: Cell::new(100),
                set: Cell::new(0),
            }
        }
    }

    impl Machine for Host {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
            self.ran
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            let stdout = if args.contains(&LOOK) {
                let mut looks = self.looks.borrow_mut();
                if looks.len() > 1 {
                    looks.remove(0)
                } else {
                    looks[0]
                }
            } else if args.contains(&"snapshots") {
                TWO
            } else {
                ""
            };
            Ok(Output {
                success: true,
                stdout: stdout.to_owned(),
                stderr: "Stat(<config/>) returned error, retrying after 1.3s: Stat: the key serversecret is not known\nKilled\n".to_owned(),
            })
        }
        fn feed(
            &self,
            program: &str,
            args: &[&str],
            text: &str,
            _: Duration,
        ) -> Result<Output, RunError> {
            self.ran
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            self.fed.borrow_mut().push(text.to_owned());
            let answer = self.answer.borrow().clone();
            Ok(Output {
                success: answer.is_ok(),
                stdout: answer.clone().unwrap_or_default(),
                stderr: answer.err().unwrap_or_default(),
            })
        }
        fn step(
            &self,
            line: &str,
            variables: &[(&str, &str)],
            show: &mut dyn FnMut(&str),
        ) -> Result<bool, RunError> {
            let folder = variables
                .iter()
                .find(|(name, _)| *name == "ORCARGO_COPY_FOLDER");
            let held = folder.map(|(_, folder)| self.files.list(Path::new(folder)));
            self.ran
                .borrow_mut()
                .push(format!("{line} {variables:?} {held:?}"));
            for line in self.lines.borrow().iter() {
                show(line);
            }
            Ok(self.good.get())
        }
        fn read(&self, path: &Path) -> io::Result<String> {
            self.files.read(path)
        }
        fn replace(&self, path: &Path, text: &str) -> io::Result<()> {
            self.files.replace(path, text)
        }
        fn create(&self, path: &Path, text: &str) -> io::Result<()> {
            self.files.create(path, text)
        }
        fn create_private(&self, path: &Path, text: &str) -> io::Result<()> {
            self.files.create_private(path, text)
        }
        fn create_private_folder(&self, path: &Path) -> io::Result<()> {
            self.files.create_private_folder(path)
        }
        fn list(&self, folder: &Path) -> io::Result<Vec<String>> {
            self.files.list(folder)
        }
        fn append(&self, path: &Path, line: &str) -> io::Result<()> {
            self.files.append(path, line)
        }
        fn has_variable(&self, _: &str) -> bool {
            false
        }
        fn locked(&self, path: &Path) -> bool {
            self.files.locked(path)
        }
        fn wait(&self, _: Duration) {}
        fn exists(&self, path: &Path) -> bool {
            self.files.exists(path)
        }
        fn nonempty_file_time(&self, _: &Path) -> io::Result<Option<std::time::SystemTime>> {
            Ok(Some(
                std::time::UNIX_EPOCH + Duration::from_secs(self.set.get()),
            ))
        }
        fn port_in_use(&self, _: &str, _: u16) -> bool {
            false
        }
        fn now(&self) -> u64 {
            self.clock.set(self.clock.get() + 1);
            self.clock.get()
        }
    }

    struct World {
        folder: PathBuf,
        host: Host,
    }

    impl World {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("orcargo-copies-{}-{name}", std::process::id()));
            std::fs::create_dir_all(folder.join("backups")).unwrap();
            let host = Host::new(folder.clone());
            Self { folder, host }
        }

        fn stack(&self, command: &str, copy: bool) -> Stack {
            let mut backup = serde_json::json!({"max_age": "7d", "last_backup_command": "x", "command": command});
            if copy {
                backup["copy"] = serde_json::json!({"env_file": "copy.env", "folder": "backups"});
                std::fs::write(self.folder.join("copy.env"), STORAGE).unwrap();
            }
            let text = serde_json::json!({"version": 1, "name": "shop", "environments": {"dev": {
                "compose_file": "compose.yaml", "backup": backup}}});
            let file = self.folder.join(config::FILE_NAME);
            std::fs::write(&file, text.to_string()).unwrap();
            config::load(&file, None).unwrap()
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.folder).unwrap();
        }
    }

    #[test]
    fn a_copy_counts_only_when_restic_names_it() {
        let world = World::new("send");
        let (stack, host) = (world.stack("./backup.sh", true), &world.host);
        let sent = send(&stack, host, None).unwrap();
        assert_eq!((sent.files, sent.bytes, sent.new_bytes), (2, 3000, 1000));
        let ran = host.ran.borrow().join("\n");
        assert!(
            ran.contains("shop-dev") && !ran.contains("serversecret"),
            "{ran}"
        );
        assert!(!ran.contains("passphrase"), "{ran}");

        // An exit code that is good without a summary, and a summary beside an exit code that is not.
        host.lines.replace(vec![
            r#"{"message_type":"error","error":{"message":"serversecret went away"}}"#,
        ]);
        let error = send(&stack, host, None).unwrap_err().to_string();
        assert!(
            error.contains("went away") && !error.contains("serversecret"),
            "{error}"
        );
        host.lines.replace(vec![SUMMARY]);
        host.good.set(false);
        assert!(matches!(
            send(&stack, host, None),
            Err(CopyError::Broken(_))
        ));
        host.good.set(true);
        host.looks.replace(vec!["137"]);
        let error = send(&stack, host, None).unwrap_err().to_string();
        assert!(
            error.contains("a minute: Stat: the key") && !error.contains("retrying"),
            "{error}"
        );
        assert!(
            error.contains("within a minute") && !error.contains("serversecret"),
            "{error}"
        );
        let copies = History::read(&stack, host).unwrap().copies;
        let ended: Vec<_> = copies.iter().map(|copy| copy.succeeded).collect();
        assert_eq!(ended, [Some(true), Some(false), Some(false), Some(false)]);
    }

    #[test]
    fn a_program_that_is_just_starting_does_not_keep_the_lock() {
        let world = World::new("lock");
        let stack = world.stack("./backup.sh", true);
        let lock = hold(&stack).unwrap();
        // What a program has for an instant that another thread starts now.
        let theirs = lock.0.try_clone().unwrap();
        assert!(sending(&stack, &world.host));
        drop(lock);
        assert!(!sending(&stack, &world.host));
        drop(theirs);
    }

    #[test]
    fn a_repository_is_only_made_where_none_is() {
        let world = World::new("init");
        let (stack, host) = (world.stack("./backup.sh", true), &world.host);
        let made = |host: &Host| host.ran.borrow().iter().any(|line| line.ends_with(" init"));
        assert!(!init(&stack, host, None).unwrap());
        for wrong in ["12", "124", "1", ""] {
            host.looks.replace(vec![wrong]);
            init(&stack, host, None).unwrap_err();
        }
        assert!(!made(host));
        host.looks.replace(vec!["10", "0"]);
        assert!(init(&stack, host, None).unwrap());
        assert!(made(host));
        let named = init(&stack, host, Some(Path::new("x")));
        assert!(matches!(named, Err(CopyError::NamedInSettings)));
    }

    #[test]
    fn a_catalogue_app_keeps_its_file_once_the_storage_answered() {
        let world = World::new("app");
        let (stack, host) = (world.stack(BACKUP, false), &world.host);
        assert!(after(&stack, host, None).is_none());
        assert!(finding(&stack, host).is_none());
        let given = world.folder.join("given.env");
        std::fs::write(&given, STORAGE).unwrap();
        host.looks.replace(vec!["12"]);
        init(&stack, host, Some(&given)).unwrap_err();
        assert!(!choice_file(&stack).exists());
        host.looks.replace(vec!["0"]);
        for _ in 0..2 {
            init(&stack, host, Some(&given)).unwrap();
        }
        let kept = std::fs::metadata(choice_file(&stack)).unwrap();
        assert_eq!(kept.permissions().mode() & 0o777, 0o600);
        assert_eq!(finding(&stack, host).unwrap().outcome, Outcome::Warn);
        after(&stack, host, None).unwrap().unwrap();
        assert_eq!(finding(&stack, host).unwrap().outcome, Outcome::Ok);
        // Another backup command: Orcargo does not know its folder.
        let other = world.stack("./backup.sh", false);
        assert!(matches!(
            init(&other, host, Some(&given)),
            Err(CopyError::NotSet)
        ));
    }

    /// What happened to an app, by its history.
    fn events(stack: &Stack, host: &Host, lines: &[(&str, u64, bool)]) {
        std::fs::create_dir_all(history::folder(stack)).unwrap();
        for (event, time, good) in lines {
            let line = format!(
                "{{\"event\":\"{event}\",\"time\":{time},\"succeeded\":{good},\"by\":null}}\n"
            );
            host.append(&history::folder(stack).join("history.jsonl"), &line)
                .unwrap();
        }
    }

    #[test]
    fn an_app_without_a_storage_uses_the_one_of_its_panel_and_is_sent_when_it_is_behind() {
        let world = World::new("panel");
        let mut stack = world.stack(BACKUP, false);
        stack.folder = world.folder.join("orcargo-app-0123");
        std::fs::create_dir_all(stack.folder.join("backups")).unwrap();
        let host = &world.host;
        assert!(finding(&stack, host).is_none() && !behind(&stack, host));
        let of_panel = world.folder.join(panel_copies::STORAGE);
        std::fs::create_dir_all(of_panel.parent().unwrap()).unwrap();
        std::fs::write(&of_panel, STORAGE).unwrap();
        // Nobody has to do anything, so it is no problem.
        assert_eq!(finding(&stack, host).unwrap().outcome, Outcome::Ok);
        assert!(!behind(&stack, host), "there is no backup to send");

        events(
            &stack,
            host,
            &[
                ("backup_started", 1000, true),
                ("backup_finished", 1010, true),
            ],
        );
        host.clock.set(1020);
        assert!(!behind(&stack, host), "whoever made it may still begin");
        host.clock.set(1200);
        assert!(behind(&stack, host));
        host.good.set(false);
        send(&stack, host, None).unwrap_err();
        assert!(!behind(&stack, host), "it was tried just now");
        host.clock.set(1200 + 3700);
        assert!(behind(&stack, host));
        host.good.set(true);
        send(&stack, host, None).unwrap();
        host.clock.set(90_000);
        assert!(!behind(&stack, host), "nothing is new since");
        // Another storage has none of them.
        host.set.set(80_000);
        assert!(behind(&stack, host));
        host.set.set(0);
        let ran = host.ran.borrow().join("\n");
        assert!(ran.contains(of_panel.to_str().unwrap()), "{ran}");

        // Its own storage comes first, and a stack that no panel made never takes this one.
        let own = choice_file(&stack);
        std::fs::write(&own, STORAGE).unwrap();
        assert_eq!(Target::of(&stack, host).unwrap().env, own);
        std::fs::remove_file(&own).unwrap();
        let other = world.stack(BACKUP, false);
        assert!(Target::of(&other, host).is_none());
    }

    #[test]
    fn the_file_is_refused_where_docker_would_read_it_in_another_way() {
        assert_eq!(verify(STORAGE), Ok(()));
        for (from, to, word) in [
            ("server\n", "\"server\"\n", "quotes"),
            ("server\n", "server \n", "space"),
            ("server\n", "server\r\n", "invisible"),
            ("AWS_ACCESS_KEY_ID", "export AWS_ACCESS_KEY_ID", "line 4"),
            ("AWS_ACCESS_KEY_ID", "LD_PRELOAD", "line 4"),
            (
                "RESTIC_PASSWORD=words of a passphrase\n",
                "",
                "RESTIC_PASSWORD is missing",
            ),
            ("words of a passphrase", "short", "at least 12"),
            ("s3:https", "/srv", "`s3:`"),
        ] {
            let why = verify(&STORAGE.replacen(from, to, 1)).unwrap_err();
            assert!(why.contains(word), "{why}");
            assert!(
                !why.contains("serversecret") && !why.contains("words of"),
                "{why}"
            );
        }
    }

    #[test]
    fn only_a_copy_of_this_stack_is_fetched() {
        let world = World::new("fetch");
        let (stack, host) = (world.stack("./backup.sh", true), &world.host);
        host.lines
            .replace(vec!["kept a.sql", "fetched b.sql", "Fatal: gone"]);
        let mut shown = Vec::new();
        let copy = fetch(&stack, host, None, &mut |line| shown.push(line.to_owned())).unwrap();
        assert_eq!(
            (copy.short(), &*copy.shown_time()),
            ("bbbbbbbb", "2026-12-30 10:29:58")
        );
        assert_eq!(shown, ["kept a.sql", "fetched b.sql"]);
        let older = fetch(&stack, host, Some("aaaaaaaa"), &mut |_| ()).unwrap();
        assert_eq!(older.id, "aaaaaaaaaaaa");
        for wrong in ["cccccccc", "aaaa", "--help"] {
            let refused = fetch(&stack, host, Some(wrong), &mut |_| ());
            assert!(matches!(refused, Err(CopyError::Unknown(_))));
        }
        host.good.set(false);
        let error = fetch(&stack, host, None, &mut |_| ()).unwrap_err();
        assert!(error.to_string().contains("Fatal: gone"), "{error}");
    }

    /// The script itself, with a pretend `restic` that writes what a copy holds.
    #[test]
    fn what_is_there_stays_and_nothing_arrives_by_half() {
        let world = World::new("bring");
        let place = world.folder.join("backups");
        let tools = world.folder.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::create_dir_all(place.join("daily")).unwrap();
        std::fs::create_dir_all(place.join(".orcargo-fetch.OLD123")).unwrap();
        std::fs::write(place.join("a.sql"), "mine").unwrap();
        std::fs::write(place.join("daily/1.sql"), "mine").unwrap();
        let run = |ending: &str| {
            let stub = format!(
                "#!/bin/sh\nwhile [ \"$1\" != --target ]; do shift; done\ncd \"$2\"\nmkdir -p daily 'new one'\nfor file in a.sql 'b c.sql' .hidden daily/1.sql daily/2.sql 'new one/3.sql'; do echo copy > \"$file\"; done\n{ending}\n"
            );
            std::fs::write(tools.join("restic"), stub).unwrap();
            std::fs::set_permissions(tools.join("restic"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            let path = format!("{}:{}", tools.display(), std::env::var("PATH").unwrap());
            let script = BRING.replace("/copy", place.to_str().unwrap());
            let output = Command::new("sh")
                .args(["-ec", &script])
                .env("PATH", path)
                .env("ORCARGO_COPY", "id")
                .env("ORCARGO_COPY_HOST", "shop-dev")
                .output()
                .unwrap();
            let text = String::from_utf8(output.stdout).unwrap();
            (output.status.success(), text)
        };
        let names = || {
            let mut names: Vec<_> = std::fs::read_dir(&place)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        assert_eq!(run("exit 1"), (false, String::new()));
        assert_eq!(names(), ["a.sql", "daily"]);
        let (good, said) = run("");
        assert!(good, "{said}");
        assert_eq!(names(), [".hidden", "a.sql", "b c.sql", "daily", "new one"]);
        let text = |name: &str| std::fs::read_to_string(place.join(name)).unwrap();
        assert_eq!((&*text("a.sql"), &*text("daily/1.sql")), ("mine", "mine"));
        for name in ["b c.sql", "daily/2.sql", "new one/3.sql"] {
            assert_eq!(text(name), "copy\n");
        }
        assert!(
            said.contains("kept daily/1.sql") && said.contains("fetched b c.sql"),
            "{said}"
        );
    }

    #[test]
    fn a_copy_that_fails_or_stays_behind_is_a_problem() {
        let line = |event: &str, time: u64, more: &str| {
            format!("{{\"event\":\"{event}\",\"time\":{time}{more}}}\n")
        };
        let good = ",\"succeeded\":true";
        let day = Length(Duration::from_hours(24));
        let judged = |text: &str, sending: bool, now: u64| {
            let finding = judge(&History::parse(text), day, sending, now);
            (finding.outcome, finding.detail)
        };
        let sent = line("copy_started", 1000, "") + &line("copy_finished", 1100, good);
        assert_eq!(judged(&sent, false, 1200).0, Outcome::Ok);
        assert_eq!(judged(&sent, false, 1000 + 90_000).0, Outcome::Fail);
        let begun = sent.clone() + &line("copy_started", 2000, "");
        assert_eq!(judged(&begun, true, 2100).0, Outcome::Ok);
        let (outcome, said) = judged(&begun, false, 2100);
        assert!(
            outcome == Outcome::Fail && said.contains("last good one"),
            "{said}"
        );
        let failed = begun + &line("copy_finished", 2050, ",\"succeeded\":false");
        assert_eq!(judged(&failed, false, 2100).0, Outcome::Fail);
        // A backup that nothing was sent after, once there was time for it.
        let newer = sent
            + &line("backup_started", 3000, ",\"by\":null")
            + &line("backup_finished", 3010, good);
        assert_eq!(judged(&newer, false, 3100).0, Outcome::Ok);
        let (outcome, said) = judged(&newer, false, 3010 + 901);
        assert!(
            outcome == Outcome::Fail && said.contains("newest backup"),
            "{said}"
        );
    }
}
