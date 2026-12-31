//! What happened to the deployments of an environment on a server, and the ways to recover. The server
//! keeps its own history; the deployments that were started from here are files of this machine. This
//! reads both and tells of each deployment once.
//!
//! Two facts stay apart: how the last attempt ended, and which version runs. And what is not known
//! is said to be unknown.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::asker::Asker;
use crate::config::Stack;
use crate::deploy::{message_of_server, quoted, DeployError, Server};
use crate::history::{Attempt, Ending as Ended, History, Kind as Change, Restore};
use crate::job::{Job, Jobs, Origin as Ordered, Summaries};
use crate::machine::{Machine, Output};
use crate::probe;
use crate::progress::Stage;
use crate::report::{paint, Outcome};
use crate::rules::LetThrough;
use crate::settings::Settings;
use crate::text::ProgramText;
use crate::time::utc;

/// What the server prints before how the lock of its stack is.
const LOCK: &str = "orcargo-lock ";
/// The most entries that a terminal shows.
const SHOWN: usize = 20;
/// The columns of a terminal.
const WIDTH: usize = 80;

/// Why there is no timeline at all.
#[derive(Debug, Error)]
pub enum TimelineError {
    /// No server is set, or its address cannot be used.
    #[error(transparent)]
    Server(#[from] DeployError),
    /// The files of the deployments from here cannot be read.
    #[error("cannot read the deployments that were started from here: {0}")]
    Jobs(#[from] std::io::Error),
}

/// What became of reading the history on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// It was read.
    Read,
    /// Nothing was deployed there: no settings file is in the folder.
    Absent,
    /// It could not be read; `reason` says why.
    Unreachable,
    /// The Orcargo there cannot tell its history.
    TooOld,
}

/// The kind of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// To another version.
    Update,
    /// Back to the version before.
    Rollback,
    /// The first start.
    Install,
    /// A backup by itself.
    Backup,
    /// The data went back to a backup; the version stayed.
    Restore,
    /// A restore drill.
    Drill,
    /// A deployment that only this machine knows of.
    Deploy,
}

/// How an entry ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// It did what was asked.
    Succeeded,
    /// It failed, and the version before runs again.
    Restored,
    /// It failed.
    Failed,
    /// It ended before anything began on the server.
    Stopped,
    /// It is not over.
    Running,
    /// It was broken off.
    Interrupted,
    /// Not known: it may still run, or how it ended was not seen.
    Unknown,
}

/// Where an entry was started, as far as this machine can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// On a page of this machine.
    Panel,
    /// In a terminal of this machine.
    Terminal,
    /// Only the server knows it.
    Server,
}

/// What a change did to the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Database {
    /// The steps that can change it were never reached.
    Unchanged,
    /// They were reached.
    MayHaveChanged,
    /// Not written down.
    Unknown,
}

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// What it was.
    pub kind: Kind,
    /// The version before.
    pub from: Option<String>,
    /// The version asked for.
    pub to: Option<String>,
    /// When it began, by the clock of where it was written down.
    pub started: u64,
    /// When it ended.
    pub finished: Option<u64>,
    /// How it ended.
    pub ending: Ending,
    /// Whether something showed that the version works; nothing when it failed or that is not known.
    pub proven: Option<bool>,
    /// What went wrong, or what this machine saw go wrong.
    pub message: Option<ProgramText>,
    /// Who asked for it.
    pub by: Option<Asker>,
    /// Where it was started.
    pub origin: Origin,
    /// Its number among the changes of this machine.
    pub job: Option<u64>,
    /// What it did to the database.
    pub database: Database,
    /// What spoke against it, and why it went on all the same; left out when nothing did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub let_through: Option<LetThrough>,
}

/// The last backup that is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupFact {
    /// Whether the settings file says how to look for backups; nothing when it does not.
    pub configured: Option<bool>,
    /// When the last one was; nothing when none is known.
    pub last: Option<u64>,
    /// Whether it worked; nothing when that is not known.
    pub succeeded: Option<bool>,
}

/// The last restore drill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DrillFact {
    /// When it was; nothing when none was ever written down.
    pub last: Option<u64>,
    /// Whether it worked; nothing when that is not known.
    pub succeeded: Option<bool>,
}

/// A way to go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// The first start again.
    RetryInstall,
    /// The same update again.
    RetryUpdate,
    /// The version before, on the database as it is.
    RollbackCode,
    /// The version before, and the database from before the update.
    RollbackRestore,
    /// The same version, with the data of a backup.
    Restore,
}

/// Where a command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// On the server, over SSH.
    Server,
    /// On this machine, which sends the files.
    Laptop,
}

/// One way to go on, for a person to choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// Which one.
    pub kind: Way,
    /// The command.
    pub command: String,
    /// Where it runs.
    pub runs_on: Place,
    /// The SSH address of the server, for a command that runs there.
    pub address: Option<String>,
    /// The folder to run it in, on that machine.
    pub folder: Option<String>,
    /// Everything written to the database since this moment is lost; nothing when nothing is.
    pub loses_since: Option<u64>,
    /// When it is the right one.
    pub note: String,
}

/// What can be done now, from what is written down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recovery {
    /// The version that is known to work now; nothing when the last change does not tell.
    pub active: Option<String>,
    /// Whether nobody has to decide anything; nothing while a change works or may work there, or when
    /// there was none.
    pub settled: Option<bool>,
    /// What the last change did to the database.
    pub database: Database,
    /// The moment before the database could change, as long as going back to it is possible.
    pub restore_point: Option<u64>,
    /// The last backup.
    pub backup: BackupFact,
    /// The last restore drill.
    pub drill: DrillFact,
    /// The ways to go on.
    pub options: Vec<Choice>,
}

/// Everything that is known about the deployments of one environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Timeline {
    /// When it was put together, by the clock of this machine.
    pub observed: u64,
    /// What became of reading the history on the server.
    pub server: Source,
    /// Why it could not be read, or not completely.
    pub reason: Option<ProgramText>,
    /// What happened, newest first.
    pub entries: Vec<Entry>,
    /// The ways to recover; nothing when the server's history is not completely known.
    pub recovery: Option<Recovery>,
}

/// Whether a change of the stack works on the server now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lock {
    Held,
    Free,
    /// It could not be looked at.
    Unknown,
}

impl Lock {
    /// The shell lines that look at the lock of a stack, once in the place of each `look`. They make
    /// no file, and share the lock for an instant only.
    fn script(environment: &str) -> String {
        let lock = quoted(&format!(".orcargo/{environment}/lock"));
        format!(
            "look() {{\n\
             [ -e {lock} ] || {{ echo '{LOCK}free' >&2; return; }}\n\
             command -v flock >/dev/null 2>&1 && [ -r {lock} ] || {{ echo '{LOCK}unknown' >&2; return; }}\n\
             flock -s -n {lock} true 2>/dev/null\n\
             case $? in 0) echo '{LOCK}free' >&2;; 1) echo '{LOCK}held' >&2;; *) echo '{LOCK}unknown' >&2;; esac\n\
             }}\n\
             look"
        )
    }

    /// From what was seen before and after the history was read: a change can begin or end between.
    fn of(seen: &[&str]) -> Self {
        if seen.contains(&"held") {
            Self::Held
        } else if seen == ["free", "free"] {
            Self::Free
        } else {
            Self::Unknown
        }
    }
}

/// What the server told.
#[derive(Debug)]
enum Told {
    History {
        history: History,
        /// How many entries this Orcargo does not understand.
        unread: usize,
        lock: Lock,
        /// When the server says that its last backup was made, however that was ordered.
        backed_up: Option<u64>,
        /// Why that could not be asked.
        unsaid: Option<String>,
    },
    Absent,
    Unreachable(String),
    TooOld(String),
}

impl Told {
    fn ask(server: &Server<'_>, stack: &Stack, settings: &Settings) -> Self {
        let look = Lock::script(&stack.environment);
        let mut told = match server.ask(&look, "history", "look") {
            Err(error) => Self::Unreachable(probe::clean(settings, &error.to_string())),
            Ok(None) => Self::Absent,
            Ok(Some(answer)) => Self::from(&answer, settings),
        };
        if let (
            Self::History {
                backed_up, unsaid, ..
            },
            Some(_),
        ) = (&mut told, &stack.settings.backup)
        {
            // The history knows backups that were made by themselves, not those of an update.
            match server.report(false) {
                Ok(report) => {
                    *backed_up = report.and_then(|report| {
                        let mut findings = report.findings.into_iter();
                        findings.find(|finding| finding.label == "backup")?.time
                    });
                }
                Err(error) => {
                    *unsaid = Some(probe::clean(
                        settings,
                        &format!("the server could not be asked for its last backup: {error}"),
                    ));
                }
            }
        }
        told
    }

    fn from(answer: &Output, settings: &Settings) -> Self {
        /// Each entry by itself, so one of a newer Orcargo does not hide the others.
        #[derive(Deserialize)]
        struct Raw {
            attempts: Vec<Value>,
            #[serde(default)]
            backups: Vec<Value>,
            #[serde(default)]
            restores: Vec<Value>,
            #[serde(default)]
            drills: Vec<Value>,
            #[serde(default)]
            copies: Vec<Value>,
            #[serde(default)]
            holds: Vec<Value>,
        }
        let mut seen = Vec::new();
        let mut said = String::new();
        for line in answer.stderr.lines() {
            match line.strip_prefix(LOCK) {
                Some(state) => seen.push(state.trim()),
                None => said = said + line + "\n",
            }
        }
        let Ok(raw) = serde_json::from_str::<Raw>(&answer.stdout) else {
            let old = ["unrecognized subcommand", "unexpected argument"];
            if old.iter().any(|words| said.contains(words)) {
                return Self::TooOld(
                    "the Orcargo on the server cannot tell its history; send a newer one with `--program`"
                        .to_owned(),
                );
            }
            let why = if said.trim().is_empty() {
                "the server did not return its history".to_owned()
            } else {
                message_of_server(&said)
            };
            return Self::Unreachable(probe::clean(settings, &why));
        };
        let mut unread = 0;
        let mut attempts: Vec<Attempt> = each(raw.attempts, &mut unread);
        for attempt in &mut attempts {
            attempt.message = probe::clean(settings, &attempt.message).into();
            if let Some(passed) = &mut attempt.let_through {
                for text in passed.refusals.iter_mut().chain([&mut passed.reason]) {
                    *text = probe::clean(settings, text).into();
                }
            }
        }
        let mut restores: Vec<Restore> = each(raw.restores, &mut unread);
        for restore in &mut restores {
            restore.message = probe::clean(settings, &restore.message).into();
        }
        let history = History {
            attempts,
            restores,
            backups: each(raw.backups, &mut unread),
            drills: each(raw.drills, &mut unread),
            copies: each(raw.copies, &mut unread),
            holds: each(raw.holds, &mut unread),
        };
        Self::History {
            history,
            unread,
            lock: Lock::of(&seen),
            backed_up: None,
            unsaid: None,
        }
    }
}

/// Those that can be read, and counts the others.
fn each<T: DeserializeOwned>(values: Vec<Value>, unread: &mut usize) -> Vec<T> {
    let all = values.len();
    let read: Vec<T> = values
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect();
    *unread += all - read.len();
    read
}

/// What this machine knows about how a deployment ended, and what that means for the database.
fn known_here(job: &Job) -> (Ending, Database) {
    let reached = |stage: Stage| job.followed.stages.iter().any(|one| one.stage == stage);
    let on_server = begun(job);
    if job.running {
        return (Ending::Running, Database::Unknown);
    }
    if job.finished.is_none() {
        // The last part may have done more than was written, but what is sent changes nothing by itself.
        let nothing = !job.followed.stages.is_empty() && !on_server;
        let database = if nothing {
            Database::Unchanged
        } else {
            Database::Unknown
        };
        return (Ending::Interrupted, database);
    }
    match job.problem.as_deref() {
        None => (Ending::Succeeded, Database::Unknown),
        Some(_) if !on_server => (Ending::Stopped, Database::Unchanged),
        Some(problem) if server_failed(problem) || reached(Stage::Verify) => {
            (Ending::Failed, Database::Unknown)
        }
        // Such as a lost connection: the server may have gone on.
        Some(_) => (Ending::Unknown, Database::Unknown),
    }
}

/// Whether the server itself said that its work failed, so that work is over.
fn server_failed(problem: &str) -> bool {
    // The sentence names a folder somewhere; everything around it is always the same.
    const FOLDER: char = '\0';
    let sentence = DeployError::Failed(FOLDER.to_string()).to_string();
    sentence
        .split_once(FOLDER)
        .is_some_and(|(before, after)| problem.starts_with(before) && problem.ends_with(after))
}

/// Whether the server can have begun this deployment. The file of an older Orcargo names no parts, so
/// there only a no of the person says that it did not.
fn begun(job: &Job) -> bool {
    if job.followed.stages.is_empty() {
        let refused = DeployError::Refused.to_string();
        return job.problem.as_deref() != Some(refused.as_str());
    }
    job.followed
        .stages
        .iter()
        .any(|one| matches!(one.stage, Stage::Start | Stage::Server | Stage::Verify))
}

/// The number that a deployment from here gave to the server.
fn number_of(job: &Job) -> Option<&str> {
    let release = job.followed.release.as_ref()?;
    Some(release.deployment.as_str()).filter(|number| !number.is_empty())
}

/// The deployment of this machine that an attempt of the server belongs to: only the one that gave it
/// its number. Nothing else is proof, so without a number both are shown.
fn deployment_of<'a>(attempts: &[Attempt], attempt: &Attempt, jobs: &[&'a Job]) -> Option<&'a Job> {
    let number = attempt.deployment.as_ref()?;
    let twice = attempts
        .iter()
        .filter(|other| other.deployment.as_ref() == Some(number))
        .nth(1);
    let mut found = jobs
        .iter()
        .filter(|job| number_of(job) == Some(number.as_str()));
    let job = found.next()?;
    (twice.is_none() && found.next().is_none()).then_some(*job)
}

/// How a record without an end stands: only one that holds the lock still works.
fn open_ending(is_last: bool, lock: Lock) -> Ending {
    match lock {
        _ if !is_last => Ending::Interrupted,
        Lock::Held => Ending::Running,
        Lock::Free => Ending::Interrupted,
        Lock::Unknown => Ending::Unknown,
    }
}

/// How the last of each kind stands when it has no end.
struct OpenEndings {
    attempt: Ending,
    backup: Ending,
    restore: Ending,
}

/// One lock serves all of them, so the earlier ones are over once a later one began.
fn open_endings(history: &History, lock: Lock) -> OpenEndings {
    let attempt = history.attempts.last().map_or(0, |last| last.started);
    let backup = history.backups.last().map_or(0, |last| last.started);
    let restore = history.restores.last().map_or(0, |last| last.started);
    let last = attempt.max(backup).max(restore);
    OpenEndings {
        attempt: open_ending(attempt == last, lock),
        backup: open_ending(backup == last, lock),
        restore: open_ending(restore == last, lock),
    }
}

fn database_of(attempt: &Attempt, may_go_on: bool) -> Database {
    match attempt.before {
        Some(_) => Database::MayHaveChanged,
        // A first start makes the database, and nothing is written down about that.
        None if attempt.kind == Change::Install || may_go_on => Database::Unknown,
        None => Database::Unchanged,
    }
}

fn origin_of(job: &Job) -> Origin {
    match job.followed.origin {
        Some(Ordered::Terminal) => Origin::Terminal,
        // Backups and apps of the panel, and those never go to a server.
        Some(Ordered::Schedule | Ordered::Commit) => Origin::Server,
        // An older Orcargo wrote down only what a page ordered.
        Some(Ordered::Panel) | None => Origin::Panel,
    }
}

/// An attempt of the server, with the deployment from here that it belongs to. `open` is how it stands
/// when it has no end.
fn of_attempt(attempt: &Attempt, job: Option<&Job>, open: Ending) -> Entry {
    let ending = match attempt.ending {
        Some(Ended::Succeeded) => Ending::Succeeded,
        Some(Ended::Restored) => Ending::Restored,
        Some(Ended::Failed) => Ending::Failed,
        None => open,
    };
    let may_go_on = matches!(ending, Ending::Running | Ending::Unknown);
    let own = Some(&attempt.message).filter(|message| !message.is_empty());
    // What went wrong here, such as a lost connection, is over once the server says that it worked.
    let seen_here = job
        .and_then(|job| job.problem.as_ref())
        .filter(|_| ending != Ending::Succeeded);
    Entry {
        kind: match attempt.kind {
            Change::Update => Kind::Update,
            Change::Rollback => Kind::Rollback,
            Change::Install => Kind::Install,
        },
        // An install writes its own version there.
        from: (attempt.kind != Change::Install).then(|| attempt.from.to_string()),
        to: Some(attempt.to.to_string()),
        started: attempt.started,
        finished: attempt.finished,
        ending,
        proven: attempt.proven,
        message: own.or(seen_here).cloned(),
        by: job
            .and_then(|job| job.by.clone())
            .or_else(|| attempt.by.clone()),
        origin: job.map_or(Origin::Server, origin_of),
        job: job.map(|job| job.id),
        database: database_of(attempt, may_go_on),
        let_through: attempt.let_through.clone(),
    }
}

/// A deployment that the server says nothing of.
fn of_job(job: &Job) -> Entry {
    let (ending, database) = known_here(job);
    Entry {
        kind: Kind::Deploy,
        from: None,
        to: job.deploys().map(|version| version.to_string()),
        started: job.started,
        finished: job.finished,
        ending,
        proven: None,
        message: job.problem.clone(),
        by: job.by.clone(),
        origin: origin_of(job),
        job: Some(job.id),
        database,
        let_through: None,
    }
}

/// A backup or a drill: neither goes to another version, nor changes the database. `open` is how it
/// stands when it has no end.
fn beside(
    kind: Kind,
    (started, finished): (u64, Option<u64>),
    succeeded: Option<bool>,
    by: Option<Asker>,
    open: Ending,
) -> Entry {
    Entry {
        kind,
        from: None,
        to: None,
        started,
        finished,
        ending: match succeeded {
            Some(true) => Ending::Succeeded,
            Some(false) => Ending::Failed,
            None => open,
        },
        proven: None,
        message: None,
        by,
        origin: Origin::Server,
        job: None,
        database: Database::Unchanged,
        let_through: None,
    }
}

/// Everything that happened, newest first, each deployment once where that is certain.
fn entries(history: &History, lock: Lock, jobs: &[&Job]) -> Vec<Entry> {
    let opens = open_endings(history, lock);
    // The history says nothing of a drill that a later one followed, and its lock is another one.
    let drill_open = open_ending(true, Lock::Unknown);
    let open = |left: usize, last: Ending| if left == 0 { last } else { Ending::Interrupted };
    let mut all = Vec::new();
    let mut known = BTreeSet::new();
    let attempts = &history.attempts;
    for (left, attempt) in (0..attempts.len()).rev().zip(attempts) {
        let job = deployment_of(attempts, attempt, jobs);
        known.extend(job.map(|job| job.id));
        all.push(of_attempt(attempt, job, open(left, opens.attempt)));
    }
    let alone = jobs.iter().filter(|job| !known.contains(&job.id));
    all.extend(alone.map(|job| of_job(job)));
    let backups = &history.backups;
    for (left, one) in (0..backups.len()).rev().zip(backups) {
        let times = (one.started, one.finished);
        let open = open(left, opens.backup);
        all.push(beside(
            Kind::Backup,
            times,
            one.succeeded,
            one.by.clone(),
            open,
        ));
    }
    let restores = &history.restores;
    for (left, one) in (0..restores.len()).rev().zip(restores) {
        let times = (one.started, one.finished);
        let open = open(left, opens.restore);
        all.push(Entry {
            proven: one.proven,
            message: Some(&one.message)
                .filter(|message| !message.is_empty())
                .cloned(),
            database: Database::MayHaveChanged,
            ..beside(Kind::Restore, times, one.succeeded, one.by.clone(), open)
        });
    }
    let drills = &history.drills;
    for (left, one) in (0..drills.len()).rev().zip(drills) {
        let times = (one.started, one.finished);
        let open = open(left, drill_open);
        all.push(beside(
            Kind::Drill,
            times,
            one.succeeded,
            one.by.clone(),
            open,
        ));
    }
    // What came later in its own file stays later.
    all.sort_by_key(|entry| entry.started);
    all.reverse();
    all
}

/// What `recovery` looks at besides the history.
struct Known<'a> {
    stack: &'a Stack,
    lock: Lock,
    /// When the server says that its last backup was made.
    backed_up: Option<u64>,
    /// Whether a deployment from here works now.
    deploying: bool,
}

/// The ways to go on after the last change of the server. While something works there, there is
/// nothing to choose.
fn recovery(history: &History, known: &Known<'_>) -> Recovery {
    let last = history.attempts.last();
    let open = open_endings(history, known.lock).attempt;
    let busy = known.deploying || known.lock == Lock::Held;
    let may_go_on = last.is_some_and(|last| last.ending.is_none() && open != Ending::Interrupted);
    // A rollback that is done used the restore point up, and `rollback` refuses to go further back.
    let went_back = last
        .is_some_and(|last| last.kind == Change::Rollback && last.ending == Some(Ended::Succeeded));
    let drill = history.drills.last();
    let half = history.restore_open().is_some();
    let mut ways = last
        .filter(|_| !busy)
        .map(|last| options(last, may_go_on, known.stack))
        .unwrap_or_default();
    if half && !busy {
        let writer = Writer {
            stack: known.stack,
            first: "",
        };
        let note = "The last restore did not finish, so the data may be only partly there. Choose a backup from this list, \
                    then run `orcargo restore <name>`.";
        ways.insert(
            0,
            writer.choice(Way::Restore, Place::Server, "backups", note),
        );
    }
    Recovery {
        active: last.filter(|_| !half).and_then(|last| match last.ending? {
            Ended::Succeeded => Some(last.to.to_string()),
            Ended::Restored => Some(last.from.to_string()),
            Ended::Failed => None,
        }),
        settled: last
            .filter(|_| !busy && !may_go_on)
            .map(|last| last.settled() && !half),
        database: last.map_or(Database::Unknown, |last| database_of(last, may_go_on)),
        restore_point: last.filter(|_| !went_back).and_then(|last| last.before),
        backup: last_backup(history, known),
        drill: DrillFact {
            last: drill.map(|drill| drill.finished.unwrap_or(drill.started)),
            succeeded: drill.and_then(|drill| drill.succeeded),
        },
        options: ways,
    }
}

/// The later one of the last backup by itself and the last one that the server can find.
fn last_backup(history: &History, known: &Known<'_>) -> BackupFact {
    let written = history
        .backups
        .last()
        .map(|one| (one.finished.unwrap_or(one.started), one.succeeded));
    // One that can be found was made.
    let found = known.backed_up.map(|time| (time, Some(true)));
    let last = match (written, found) {
        (Some(written), Some(found)) if written.0 > found.0 => Some(written),
        (written, found) => found.or(written),
    };
    let configured = known.stack.settings.backup.is_some() || known.backed_up.is_some();
    BackupFact {
        configured: configured.then_some(true),
        last: last.map(|(time, _)| time),
        succeeded: last.and_then(|(_, succeeded)| succeeded),
    }
}

/// Where a command runs, and how it begins and ends.
struct Writer<'a> {
    stack: &'a Stack,
    /// What is said before the note.
    first: &'a str,
}

impl Writer<'_> {
    fn choice(&self, kind: Way, place: Place, command: &str, note: &str) -> Choice {
        let server = self.stack.settings.server.as_ref();
        let (address, folder) = match place {
            Place::Server => (
                server.and_then(|server| server.address.clone()),
                server.map(|server| server.folder.clone()),
            ),
            Place::Laptop => (None, Some(self.stack.folder.to_string_lossy().into_owned())),
        };
        Choice {
            kind,
            command: format!("orcargo {command} --env {}", word(&self.stack.environment)),
            runs_on: place,
            address,
            folder,
            loses_since: None,
            note: format!("{}{note}", self.first),
        }
    }
}

/// What `deploy`, `install`, `update` and `rollback` would accept after this change.
fn options(last: &Attempt, may_go_on: bool, stack: &Stack) -> Vec<Choice> {
    let settings = &stack.settings;
    let writer = Writer {
        stack,
        // Nobody should start something on top of it unseen.
        first: if may_go_on {
            "First see with `orcargo status` that nothing works there. "
        } else {
            ""
        },
    };
    let to = &last.to;
    // The files of a deployment come from the laptop, so it is tried again from there.
    let deployed = last.deployment.is_some();
    if last.kind == Change::Install {
        if last.settled() || settings.install.is_empty() {
            return Vec::new();
        }
        let (place, command) = if deployed {
            (Place::Laptop, format!("deploy {to} --first"))
        } else {
            (Place::Server, format!("install {to}"))
        };
        let note = "Fix the cause and run the first start again; there is no earlier version to go back to.";
        return vec![writer.choice(Way::RetryInstall, place, &command, note)];
    }
    if settings.update.is_none() {
        return Vec::new();
    }
    let mut all = Vec::new();
    if last.kind == Change::Update && last.ending != Some(Ended::Succeeded) {
        let (place, command) = if deployed {
            (Place::Laptop, format!("deploy {to}"))
        } else {
            (Place::Server, format!("update {to}"))
        };
        let note = "Fix the cause and update again, to this version or a newer one.";
        all.push(writer.choice(Way::RetryUpdate, place, &command, note));
    }
    let back_to = match (last.kind, last.ending) {
        (Change::Update, Some(Ended::Restored)) | (Change::Rollback, Some(Ended::Succeeded)) => {
            return all;
        }
        (Change::Update, _) => &last.from,
        // One that did not finish goes on to where it was going.
        (Change::Rollback | Change::Install, _) => to,
    };
    let Some(before) = last.before else {
        let note = format!("Start {back_to} again; the update never reached the database.");
        all.push(writer.choice(Way::RollbackCode, Place::Server, "rollback", &note));
        return all;
    };
    let note = format!(
        "Start {back_to} on the database as it is now; only when {back_to} can work with it."
    );
    let keep = "rollback --database keep";
    all.push(writer.choice(Way::RollbackCode, Place::Server, keep, &note));
    if !settings.rollback.restore_database.is_empty() {
        let note = format!(
            "Put the database back first and start {back_to}; everything written since {} is lost.",
            utc(before)
        );
        let restore = "rollback --database restore";
        all.push(Choice {
            loses_since: Some(before),
            ..writer.choice(Way::RollbackRestore, Place::Server, restore, &note)
        });
    }
    all
}

/// A word of a command as a person would type it.
fn word(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if !text.is_empty() && !text.starts_with('-') && text.chars().all(plain) {
        text.to_owned()
    } else {
        quoted(text)
    }
}

impl Timeline {
    /// Reads the history on the server of this environment, and the deployments that were started
    /// here. It asks for the history, and with a `backup` set for the status too, a little over a
    /// minute at most for each. Nothing there is changed.
    ///
    /// # Errors
    /// When no server is set, or the files here cannot be read. A server that does not answer is a
    /// part of the result.
    pub fn read(stack: &Stack, machine: &dyn Machine) -> Result<Self, TimelineError> {
        let server = Server::for_panel(stack, machine)?;
        // The server hid its own values already; here nothing of this machine's may slip in either.
        let settings = probe::settings(stack, machine).unwrap_or_default();
        let told = Told::ask(&server, stack, &settings);
        let mut jobs = Jobs::of(stack).summaries(&mut Summaries::default())?;
        jobs.reverse();
        Ok(Self::of(told, &jobs, stack, machine.now()))
    }

    /// Puts together what the server told and what is known here, `jobs` with the oldest first.
    fn of(told: Told, jobs: &[Job], stack: &Stack, now: u64) -> Self {
        let jobs: Vec<&Job> = jobs.iter().filter(|job| job.is_deployment()).collect();
        let deploying = jobs.iter().any(|job| job.running && begun(job));
        let nothing = |server, reason: Option<String>| Self {
            observed: now,
            server,
            reason: reason.map(ProgramText::from),
            entries: entries(&History::default(), Lock::Unknown, &jobs),
            recovery: None,
        };
        let (history, unread, lock, backed_up, unsaid) = match told {
            Told::History {
                history,
                unread,
                lock,
                backed_up,
                unsaid,
            } => (history, unread, lock, backed_up, unsaid),
            Told::Absent => return nothing(Source::Absent, None),
            Told::Unreachable(why) => return nothing(Source::Unreachable, Some(why)),
            Told::TooOld(why) => return nothing(Source::TooOld, Some(why)),
        };
        let newer = (unread > 0).then(|| {
            let entries = if unread == 1 {
                "entry of the server's history was"
            } else {
                "entries of the server's history were"
            };
            let are = if unread == 1 { "is" } else { "are" };
            format!("{unread} {entries} written by a newer Orcargo and {are} not shown")
        });
        let known = Known {
            stack,
            lock,
            backed_up,
            deploying,
        };
        Self {
            observed: now,
            server: Source::Read,
            reason: newer.or(unsaid).map(ProgramText::from),
            entries: entries(&history, lock, &jobs),
            // What could not be read may be the last change.
            recovery: (unread == 0).then(|| recovery(&history, &known)),
        }
    }

    /// The exit code of the command: 1 when a person must decide, 2 when the history of the server
    /// could not be read or not completely, else 0.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self.server {
            Source::Unreachable | Source::TooOld => 2,
            Source::Absent => 0,
            Source::Read => match &self.recovery {
                None => 2,
                Some(recovery) => u8::from(recovery.settled == Some(false)),
            },
        }
    }

    /// The timeline for a terminal of 80 columns.
    #[must_use]
    pub fn text(&self, stack: &Stack, color: bool) -> String {
        let mut text = format!(
            "{}  ·  {}  {}\n\n",
            paint("orcargo history --server", "1", color),
            stack.name,
            stack.environment
        );
        let why = self.reason.as_ref().map_or("", |reason| reason.as_str());
        match self.server {
            Source::Read if why.is_empty() => {}
            Source::Read => paragraph(&mut text, "", &format!("Not complete: {why}.")),
            Source::Absent => paragraph(
                &mut text,
                "",
                "The server has no settings file for this stack yet, so it has no history.",
            ),
            Source::Unreachable | Source::TooOld => {
                paragraph(
                    &mut text,
                    "",
                    &format!("The history on the server is not known: {why}"),
                );
                paragraph(
                    &mut text,
                    "",
                    "Below is only what this machine saw. The server may have gone on.",
                );
            }
        }
        if !text.ends_with("\n\n") {
            text.push('\n');
        }
        for entry in self.entries.iter().take(SHOWN) {
            entry.write(&mut text, color);
        }
        let more = self.entries.len().saturating_sub(SHOWN);
        if more > 0 {
            let entries = if more == 1 {
                "entry is not shown; --json has it too"
            } else {
                "entries are not shown; --json has them all"
            };
            paragraph(&mut text, "  ", &format!("{more} older {entries}."));
        }
        if self.entries.is_empty() {
            text.push_str("  No deployment is written down.\n");
        }
        if let Some(recovery) = &self.recovery {
            recovery.write(&mut text, color);
        }
        text
    }
}

/// Adds a text in lines that fit, each after the same indent. A word that is longer than a line keeps
/// its length.
fn paragraph(text: &mut String, indent: &str, words: &str) {
    let mut line = String::new();
    for word in words.split_whitespace() {
        let used = indent.chars().count() + line.chars().count() + 1 + word.chars().count();
        if !line.is_empty() && used > WIDTH {
            let _ = writeln!(text, "{indent}{line}");
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        // Writing to a String cannot fail.
        let _ = writeln!(text, "{indent}{line}");
    }
}

const fn words(database: Database) -> &'static str {
    match database {
        Database::Unchanged => "not changed",
        Database::MayHaveChanged => "may have changed",
        Database::Unknown => "not known whether it changed",
    }
}

fn marked(outcome: Outcome, color: bool) -> String {
    let style = match outcome {
        Outcome::Ok => "32",
        Outcome::Unknown => "2",
        Outcome::Warn => "33",
        Outcome::Fail => "1;31",
    };
    paint(outcome.mark(), style, color).into_owned()
}

impl Entry {
    fn write(&self, text: &mut String, color: bool) {
        let indent = "        ";
        let (outcome, ending) = match self.ending {
            Ending::Succeeded => match self.proven {
                Some(true) => (Outcome::Ok, "succeeded, and its health was verified"),
                Some(false) => (
                    Outcome::Unknown,
                    "succeeded, but its health was not verified",
                ),
                None => (Outcome::Ok, "succeeded"),
            },
            Ending::Restored => (Outcome::Warn, "failed, and the version before runs again"),
            Ending::Failed => (Outcome::Fail, "failed"),
            Ending::Stopped => (Outcome::Warn, "stopped before the server began"),
            Ending::Running => (Outcome::Unknown, "is running"),
            Ending::Interrupted => (Outcome::Warn, "was interrupted"),
            Ending::Unknown => (Outcome::Unknown, "has no known end"),
        };
        let version = |version: &Option<String>| version.clone().unwrap_or_default();
        let (from, to) = (version(&self.from), version(&self.to));
        let what = match self.kind {
            Kind::Update => format!("update {from} to {to}"),
            Kind::Rollback => format!("back from {from} to {to}"),
            Kind::Install => format!("first start of {to}"),
            Kind::Deploy => format!("deployment of {to}"),
            Kind::Backup => "backup".to_owned(),
            Kind::Restore => "data put back to a backup".to_owned(),
            Kind::Drill => "restore drill".to_owned(),
        };
        let _ = writeln!(
            text,
            "  {}  {}  {}",
            marked(outcome, color),
            utc(self.started),
            what.trim()
        );
        let mut about = match self.origin {
            Origin::Panel => "From the panel here".to_owned(),
            Origin::Terminal => "From a terminal here".to_owned(),
            Origin::Server => "On the server".to_owned(),
        };
        if let Some(job) = self.job {
            let _ = write!(about, ", deployment {job}");
        }
        if let Some(by) = &self.by {
            let name = probe::clean(&Settings::default(), by.shown());
            let _ = write!(about, ", by {name}");
        }
        let mut ended = format!("It {ending}.");
        if !matches!(self.kind, Kind::Backup | Kind::Drill) {
            let _ = write!(ended, " Database: {}.", words(self.database));
        }
        paragraph(text, indent, &ended);
        paragraph(text, indent, &format!("{about}."));
        if let Some(passed) = &self.let_through {
            paragraph(text, indent, &format!("It was {}.", passed.sentence()));
        }
        if let Some(message) = &self.message {
            paragraph(text, indent, &probe::clean(&Settings::default(), message));
        }
    }
}

impl Recovery {
    fn write(&self, text: &mut String, color: bool) {
        let _ = writeln!(text, "\n{}\n", paint("Recovery", "1", color));
        let made = |last: Option<u64>, succeeded: Option<bool>| {
            last.map(|last| {
                let how = match succeeded {
                    Some(true) => "succeeded",
                    Some(false) => "failed",
                    None => "has no known end",
                };
                format!("{}, {how}", utc(last))
            })
        };
        let not_known = || "not known".to_owned();
        let backup = made(self.backup.last, self.backup.succeeded)
            .unwrap_or_else(|| "none is known".to_owned());
        let rows = [
            ("Version", self.active.clone().unwrap_or_else(not_known)),
            (
                "Decided",
                match self.settled {
                    Some(true) => "yes, nobody has to decide anything".to_owned(),
                    Some(false) => "no, a person must choose how to go on".to_owned(),
                    None => not_known(),
                },
            ),
            ("Database", words(self.database).to_owned()),
            (
                "Restore to",
                self.restore_point
                    .map_or_else(|| "no moment to go back to".to_owned(), utc),
            ),
            (
                "Backup",
                if self.backup.configured == Some(true) {
                    backup
                } else {
                    format!("{backup}; no `backup` is set")
                },
            ),
            (
                "Drill",
                made(self.drill.last, self.drill.succeeded)
                    .unwrap_or_else(|| "no record; one may be older than such records".to_owned()),
            ),
        ];
        for (label, value) in rows {
            let _ = writeln!(text, "  {label:<10}  {value}");
        }
        for option in &self.options {
            let _ = writeln!(text, "\n  {}", option.command);
            let folder = option.folder.as_deref().unwrap_or_default();
            let place = match (option.runs_on, option.address.as_deref()) {
                (Place::Laptop, _) => format!("On this machine, in {folder}."),
                (Place::Server, Some(address)) => format!("On {address}, in {folder}."),
                (Place::Server, None) => format!("On the server, in {folder}."),
            };
            paragraph(text, "      ", &place);
            paragraph(text, "      ", &option.note);
        }
    }
}

#[cfg(test)]
#[path = "timeline/tests.rs"]
mod tests;
