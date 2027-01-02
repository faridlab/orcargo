//! A change that was ordered on the page. It runs as a program of its own and writes everything into one
//! file, so it goes on when the page or its program stops, and can be read again later.
//!
//! The program holds the file locked for as long as it lives. A file without an end that nobody holds
//! is therefore a change that was interrupted, also after a crash or a lost machine.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::fs::{DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, BufRead as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::act::{self, Action};
use crate::asker::Asker;
use crate::backup;
use crate::build::{self, Code};
use crate::build_source::ZipName;
use crate::code_app::Entries;
use crate::config::{self, Stack};
use crate::copies;
use crate::deploy::{Plan, Server};
use crate::follow::{self, Following};
use crate::git::Source;
use crate::history::{self, Attempt};
use crate::lock;
use crate::machine::Machine;
use crate::progress::{Artifact, ReleaseRef, Stage};
use crate::restore_points::BackupName;
use crate::rules::Reason;
use crate::text::ProgramText;
use crate::time::utc;
use crate::update::{self, Back, Database, Person, Wish};
use crate::version::Version;

/// How long a question waits. Then the answer is no, so a closed page does not hold the stack.
const PATIENCE: Duration = Duration::from_mins(10);
/// The most lines that are kept of one change.
const MOST_LINES: usize = 50_000;
/// How many changes are kept.
const KEPT: usize = 50;
const INTERRUPTED: &str = "it stopped in the middle; look at the state of the stack";

/// How the title of a deployment begins; its version follows.
const DEPLOY: &str = "Deploy ";
/// How the title of a build begins; its version follows.
const BUILD: &str = "Build ";
/// The title of setting what an app from code says about itself.
const ENTRIES: &str = "Set data folder, command and health page";
/// What is shown when an app from code said something new about itself, and when it did not.
const KEEPS_THEM: &str = "The app keeps these answers from now on.";
const HAD_THEM: &str = "The app had these answers already.";
/// The title of a backup that nobody ordered.
const SCHEDULED: &str = "Scheduled backup";

/// What a page can start. There is no free command among it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Order {
    /// Start or stop what is there.
    Act(Action),
    /// Go to another version.
    Change(ChangeOrder),
}

/// Going to another version.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChangeOrder {
    /// `orcargo backup`: the backup command of the settings file, and no other. It has no fields,
    /// and as a variant with braces it refuses any that are sent.
    Backup {},
    /// Take the final backup and remove a managed app's containers.
    RemoveApp {
        /// The name the owner typed.
        name: String,
        /// The owner said that there is no backup. Only an app without a backup command takes it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        without_backup: bool,
    },
    /// Build the zip file that was sent for this version, and start it.
    Build {
        /// Which one it becomes.
        version: Version,
        /// The newest commit of the Git server of the app is built, and not a file.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        git: bool,
        /// The display name of the zip file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<ZipName>,
    },
    /// Set what an app from code says about itself. The command in it runs in the container of the app only, where
    /// the code that the same owner sends runs anyway.
    Entries {
        /// All of it, as it is from now on.
        entries: Entries,
        /// What the page showed before. When it is something else by now, nothing is written over.
        was: Entries,
    },
    /// `orcargo update`.
    Update {
        /// To which one.
        version: Version,
    },
    /// Send a release from a workspace to its configured server.
    Deploy {
        /// The tagged version to deploy.
        version: Version,
        /// Whether to run the first installation.
        first: bool,
        /// The configured SSH address that the person reviewed.
        address: String,
        /// The configured server folder that the person reviewed.
        folder: String,
        /// The id of the review that the person agreed to.
        review: String,
        /// Why it goes on even when the rules of the environment refuse it.
        #[serde(default, rename = "override", skip_serializing_if = "Option::is_none")]
        despite: Option<Reason>,
    },
    /// `orcargo restore`: the data goes back to a backup of the version in use.
    Restore {
        /// Which backup.
        backup: BackupName,
        /// When it was made, as the page showed it.
        made: u64,
        /// The name of the stack, which the person typed.
        name: String,
        /// The person accepts that no backup is made first.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        without_backup: bool,
    },
    /// `orcargo rollback --to`: one of the last versions of an app starts again.
    BackTo {
        /// Which one.
        version: Version,
        /// What becomes of the data; nothing for an app whose data Orcargo does not know.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<DataThen>,
    },
    /// `orcargo rollback`.
    Rollback {
        /// What happens to a database that may have changed.
        database: Option<Choice>,
        /// The person accepts that no backup is made before a restore.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        without_backup: bool,
    },
}

/// What becomes of the data when an earlier version starts again.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DataThen {
    /// It stays as it is now.
    Keep,
    /// The newest backup of that version takes its place.
    Restore {
        /// When that backup was made, as the page showed it.
        made: u64,
        /// The name of the app, which the person typed.
        name: String,
        /// The person accepts that no backup is made first.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        without_backup: bool,
    },
}

/// What happens to the database when going back.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// It stays as it is now.
    Keep,
    /// It goes back too.
    Restore,
}

/// Goes back to a version of choice, as a person agreed to in the window of the page.
fn start_earlier(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
    data: Option<&DataThen>,
) -> Result<(), String> {
    let (database, made) = match data {
        None => (None, None),
        Some(DataThen::Keep) => (Some(Database::Keep), None),
        Some(DataThen::Restore {
            made,
            without_backup,
            ..
        }) => {
            let without_backup = *without_backup;
            (Some(Database::Restore { without_backup }), Some(*made))
        }
    };
    let wish = Back {
        version,
        database,
        made,
        agreed: true,
    };
    update::rollback_to(stack, machine, person, &wish).map_err(|error| error.to_string())
}

/// The title of going back to a version of choice. The activity keeps it, so it says what became of the data.
fn back_to(version: &Version, data: Option<&DataThen>) -> String {
    match data {
        None => format!("Go back to {version}"),
        Some(DataThen::Keep) => format!("Go back to {version}, keep the data"),
        Some(DataThen::Restore {
            made,
            without_backup,
            ..
        }) => {
            let without = if *without_backup {
                ", without a backup first"
            } else {
                ""
            };
            format!(
                "Go back to {version} and its data of {}{without}",
                utc(*made)
            )
        }
    }
}

impl Order {
    pub(crate) const fn is_removal(&self) -> bool {
        matches!(self, Self::Change(ChangeOrder::RemoveApp { .. }))
    }

    pub(crate) const fn is_backup(&self) -> bool {
        matches!(self, Self::Change(ChangeOrder::Backup {}))
    }

    /// Whether it puts the database back, which loses what is newer.
    pub(crate) const fn is_restore(&self) -> bool {
        matches!(
            self,
            Self::Change(
                ChangeOrder::Rollback {
                    database: Some(Choice::Restore),
                    ..
                } | ChangeOrder::BackTo {
                    data: Some(DataThen::Restore { .. }),
                    ..
                } | ChangeOrder::Restore { .. }
            )
        )
    }

    /// Whether it asks to go without the backup before it.
    pub(crate) const fn goes_without_backup(&self) -> bool {
        matches!(
            self,
            Self::Change(
                ChangeOrder::Rollback {
                    without_backup: true,
                    ..
                } | ChangeOrder::BackTo {
                    data: Some(DataThen::Restore {
                        without_backup: true,
                        ..
                    }),
                    ..
                } | ChangeOrder::Restore {
                    without_backup: true,
                    ..
                }
            )
        )
    }

    /// Whether it is a restore for which somebody typed another name than this one.
    pub(crate) fn names_another(&self, stack: &str) -> bool {
        matches!(
            self,
            Self::Change(
                ChangeOrder::Restore { name, .. }
                    | ChangeOrder::BackTo {
                        data: Some(DataThen::Restore { name, .. }),
                        ..
                    }
            ) if name != stack
        )
    }

    pub(crate) const fn is_build(&self) -> bool {
        matches!(self, Self::Change(ChangeOrder::Build { .. }))
    }

    pub(crate) const fn is_entries(&self) -> bool {
        matches!(self, Self::Change(ChangeOrder::Entries { .. }))
    }

    pub(crate) const fn is_deploy(&self) -> bool {
        matches!(self, Self::Change(ChangeOrder::Deploy { .. }))
    }

    /// What the person sees as its name.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::Act(Action::Start { name }) => format!("Start {name}"),
            Self::Act(Action::Stop { name }) => format!("Stop {name}"),
            Self::Act(Action::Restart { name }) => format!("Restart {name}"),
            Self::Act(Action::StartAll) => "Start everything".to_owned(),
            Self::Act(Action::StopAll) => "Stop everything".to_owned(),
            Self::Change(ChangeOrder::Build { version, .. }) => format!("{BUILD}{version}"),
            Self::Change(ChangeOrder::Entries { .. }) => ENTRIES.to_owned(),
            Self::Change(ChangeOrder::Update { version }) => format!("Update to {version}"),
            Self::Change(ChangeOrder::Deploy { version, .. }) => deployment(version),
            Self::Change(ChangeOrder::BackTo { version, data }) => back_to(version, data.as_ref()),
            Self::Change(ChangeOrder::Rollback {
                without_backup: false,
                ..
            }) => "Go back".to_owned(),
            Self::Change(ChangeOrder::Rollback {
                without_backup: true,
                ..
            }) => "Go back without a backup".to_owned(),
            Self::Change(ChangeOrder::Restore {
                made,
                without_backup,
                ..
            }) => {
                let without = if *without_backup {
                    " without a backup first"
                } else {
                    ""
                };
                format!("Put the data back to {}{without}", utc(*made))
            }
            Self::Change(ChangeOrder::RemoveApp {
                without_backup: false,
                ..
            }) => "Remove app".to_owned(),
            // The activity keeps this name with who asked.
            Self::Change(ChangeOrder::RemoveApp {
                without_backup: true,
                ..
            }) => "Remove app without a backup".to_owned(),
            Self::Change(ChangeOrder::Backup {}) => "Back up".to_owned(),
        }
    }

    fn carry_out(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        person: &mut dyn Person,
    ) -> Result<(), String> {
        if let Self::Change(ChangeOrder::Build { version, git, file }) = self {
            built(stack, machine, person, version, *git, file.as_ref())?;
        }
        // Not before: a build changes nothing that runs.
        let _lock = lock::change(stack).map_err(|error| error.to_string())?;
        match self {
            Self::Change(ChangeOrder::Build { version, .. }) => {
                start_built(stack, machine, person, version)
            }
            Self::Change(ChangeOrder::Entries { entries, was }) => {
                let changed = update::set_entries(stack, machine, person, entries, Some(was))
                    .map_err(|error| error.to_string())?;
                person.show(changed.map_or(HAD_THEM, |_| KEEPS_THEM));
                Ok(())
            }
            Self::Act(action) => {
                act::run(stack, machine, person, action).map_err(|error| error.to_string())
            }
            Self::Change(ChangeOrder::Update { version }) => {
                update::update(stack, machine, person, version).map_err(|error| error.to_string())
            }
            Self::Change(ChangeOrder::Deploy {
                version,
                first,
                address,
                folder,
                review,
                despite,
            }) => {
                let target = stack
                    .settings
                    .server
                    .as_ref()
                    .ok_or("the server is no longer configured")?;
                if target.address.as_deref() != Some(address.as_str()) || target.folder != *folder {
                    return Err(
                        "the server target changed. Review the current target and start again"
                            .to_owned(),
                    );
                }
                Server::for_panel(stack, machine)
                    .and_then(|server| {
                        server.deploy(
                            &Plan {
                                version,
                                first: *first,
                                program: None,
                                approved: Some(review),
                                unattended: false,
                                despite: despite.as_ref(),
                            },
                            person,
                        )
                    })
                    .map_err(|error| error.to_string())
            }
            Self::Change(ChangeOrder::BackTo { version, data }) => {
                start_earlier(stack, machine, person, version, data.as_ref())
            }
            Self::Change(ChangeOrder::Rollback {
                database,
                without_backup,
            }) => {
                let without_backup = *without_backup;
                let database = database.map(|choice| match choice {
                    Choice::Keep => Database::Keep,
                    Choice::Restore => Database::Restore { without_backup },
                });
                update::rollback(stack, machine, person, database)
                    .map_err(|error| error.to_string())
            }
            Self::Change(ChangeOrder::Restore {
                backup,
                made,
                name,
                without_backup,
            }) => {
                let wish = Wish {
                    backup,
                    made: Some(*made),
                    typed: Some(name),
                    without_backup: *without_backup,
                };
                update::restore_to(stack, machine, person, &wish).map_err(|error| error.to_string())
            }
            Self::Change(ChangeOrder::RemoveApp {
                name,
                without_backup,
            }) => act::remove(stack, machine, person, name, *without_backup)
                .map_err(|error| error.to_string()),
            Self::Change(ChangeOrder::Backup {}) => back_up(stack, machine, person),
        }
    }
}

fn back_up(stack: &Stack, machine: &dyn Machine, person: &mut dyn Person) -> Result<(), String> {
    person.show("Making a backup.");
    let made =
        backup::then_tidy(stack, machine, person.asker()).map_err(|error| error.to_string())?;
    person.show(&format!("Backup made at {}.", utc(made.time)));
    for line in &made.tidied {
        person.show(line);
    }
    Ok(())
}

/// Builds a version of an app made in the panel, from its Git server or from the file that was sent.
fn built(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
    git: bool,
    file: Option<&ZipName>,
) -> Result<(), String> {
    let source = if git {
        let source = Source::of(stack, machine).map_err(|error| error.to_string())?;
        Some(source.ok_or("this app has no Git server any more")?)
    } else {
        None
    };
    let code = source.as_ref().map_or(Code::Zip(file), Code::Git);
    // Such an app stands in the data folder of the panel.
    let data = stack.folder.parent().unwrap_or(&stack.folder);
    build::run(stack, machine, data, code, version, None, person)
        .map_err(|error| error.to_string())?;
    person.show(&format!("Version {version} is built."));
    Ok(())
}

/// Starts the version that was built, under the lock.
pub(crate) fn start_built(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
) -> Result<(), String> {
    build::still_wanted(stack, machine, version).map_err(|error| error.to_string())?;
    // Read again: what the app says about its data can have changed since the build began.
    let mut stack =
        config::load(&stack.file, Some(&stack.environment)).map_err(|error| error.to_string())?;
    if person.asker() == Some(Asker::Commit) {
        // So can the choice of a person: they switched it off, or went back to an earlier version meanwhile.
        match follow::state(&stack, machine).map_err(|error| error.to_string())? {
            Following::On => {}
            other => {
                return Err(format!(
                    "version {version} was built and not started: {}",
                    other.sentence()
                ))
            }
        }
        // Whoever let new commits go live agreed to it, and nobody is there to ask.
        stack.settings.confirm = false;
    } else {
        // Who orders the build agrees to the start. Only a version that worked before, and would not come back by
        // itself because the last change is unsettled, is worth a question.
        let history = history::History::read(&stack, machine).map_err(|error| error.to_string())?;
        stack.settings.confirm = history.attempts.iter().any(Attempt::settled)
            && history.attempts.last().is_some_and(|last| !last.settled());
    }
    build::start(&stack, machine, person, version).map_err(|error| error.to_string())
}

/// The name of a deployment of this version.
fn deployment(version: &Version) -> String {
    format!("{DEPLOY}{version}")
}

/// Where a change was ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// On a page.
    Panel,
    /// In a terminal.
    Terminal,
    /// By the times that were set for backups.
    Schedule,
    /// By a new commit on the Git server of the app.
    Commit,
}

/// One line of the file. An older Orcargo skips the lines and fields that it does not know.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    /// Written before anything is done.
    Started {
        time: u64,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Asker>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<Origin>,
    },
    Line {
        text: String,
    },
    Asked {
        number: u64,
        text: String,
    },
    Answered {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<Asker>,
    },
    /// A question that only the terminal can answer. `Answered` follows.
    AskedInTerminal {},
    /// A deployment reached this part.
    Stage(Reached),
    /// What a deployment brings.
    Release(ReleaseRef),
    /// Whether what runs is what was reviewed.
    Artifact {
        seen: Artifact,
    },
    Ended {
        time: u64,
        problem: Option<String>,
    },
}

fn write(mut file: &File, event: &Event) -> io::Result<()> {
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    file.write_all(line.as_bytes())
}

/// A question that waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Question {
    /// Which one of this change.
    pub number: u64,
    /// The question.
    pub text: ProgramText,
}

/// A part of a deployment, and when it was reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reached {
    /// Which one.
    pub stage: Stage,
    /// When, in seconds since 1970, by the clock of this machine.
    pub time: u64,
}

/// What a deployment says about itself besides its lines. Everything is absent in the file of an
/// older Orcargo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Followed {
    /// Where it was ordered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// The parts it reached, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Reached>,
    /// The release it brings. It holds the address of the server, which is for owners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseRef>,
    /// Whether what runs is what was reviewed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    /// It waits for an answer that only the terminal can give.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waiting_in_terminal: bool,
}

/// What a file says about its change.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Job {
    /// Its number; the first one is 1.
    pub id: u64,
    /// What was ordered.
    pub title: String,
    /// When, in seconds since 1970.
    pub started: u64,
    /// When it ended; nothing while it runs or when it was interrupted.
    pub finished: Option<u64>,
    /// Whether it still works.
    pub running: bool,
    /// What it waits for.
    pub question: Option<Question>,
    /// Everything it showed.
    #[serde(skip)]
    pub lines: Vec<ProgramText>,
    /// What went wrong.
    pub problem: Option<ProgramText>,
    /// Who asked for it; absent when that was not written down.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Asker>,
    /// Who answered its questions, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answered_by: Vec<Asker>,
    /// How far a deployment is.
    #[serde(flatten)]
    pub followed: Followed,
}

impl Job {
    /// Whether it deploys to a server. Only an owner sees and answers such a change, at the
    /// addresses of the workspace.
    #[must_use]
    pub fn is_deployment(&self) -> bool {
        self.title.starts_with(DEPLOY)
    }

    /// Whether it is a change of the stack on this machine, for everybody who may change that. One
    /// that does not say what it is counts as none.
    #[must_use]
    pub fn is_of_stack(&self) -> bool {
        self.id == 0 || !(self.title.is_empty() || self.is_deployment())
    }

    /// Whether it builds a version of an app.
    #[must_use]
    pub fn is_build(&self) -> bool {
        self.title.starts_with(BUILD)
    }

    /// Whether it sets what an app from code says about itself. It can lose files, so only an owner answers it.
    #[must_use]
    pub fn is_entries(&self) -> bool {
        self.title == ENTRIES
    }

    /// The version that it deploys to a server.
    #[must_use]
    pub fn deploys(&self) -> Option<Version> {
        self.title.strip_prefix(DEPLOY)?.parse().ok()
    }
    /// The version that this job builds.
    #[must_use]
    pub(crate) fn builds(&self) -> Option<Version> {
        self.title.strip_prefix(BUILD)?.parse().ok()
    }
}

/// What is counted together when old changes are forgotten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Deployment,
    ScheduledBackup,
    Change,
}

impl Sort {
    fn of(title: &str) -> Self {
        if title.starts_with(DEPLOY) {
            Self::Deployment
        } else if title == SCHEDULED {
            Self::ScheduledBackup
        } else {
            Self::Change
        }
    }
}

/// What [`Jobs::summaries`] keeps of changes that are over, by number.
pub(crate) type Summaries = BTreeMap<u64, ((u64, SystemTime), Job)>;

/// The changes of one stack.
#[derive(Debug)]
pub struct Jobs {
    folder: PathBuf,
}

impl Jobs {
    /// Those of this stack.
    #[must_use]
    pub fn of(stack: &Stack) -> Self {
        Self {
            folder: history::folder(stack).join("jobs"),
        }
    }

    fn file(&self, number: u64) -> PathBuf {
        self.folder.join(format!("{number}.jsonl"))
    }

    fn reply_file(&self, number: u64, question: u64) -> PathBuf {
        self.folder.join(format!("{number}.{question}.reply"))
    }

    /// The numbers of all files, whatever they are for.
    fn numbers(&self) -> io::Result<BTreeSet<u64>> {
        let entries = match std::fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
            Err(error) => return Err(error),
        };
        let mut numbers = BTreeSet::new();
        for entry in entries {
            let name = entry?.file_name();
            let number = name.to_str().and_then(|name| name.strip_suffix(".jsonl"));
            numbers.extend(number.and_then(|number| number.parse::<u64>().ok()));
        }
        Ok(numbers)
    }

    /// The number of the last change; 0 when there was none.
    ///
    /// # Errors
    /// When the folder cannot be read.
    pub fn last(&self) -> io::Result<u64> {
        Ok(self.numbers()?.last().copied().unwrap_or(0))
    }

    /// The last changes that are wanted, newest first.
    ///
    /// # Errors
    /// When the folder or one of the files cannot be read.
    pub fn recent(&self, count: usize, wanted: impl Fn(&Job) -> bool) -> io::Result<Vec<Job>> {
        let numbers = self.numbers()?;
        numbers
            .into_iter()
            .rev()
            .map(|number| self.read(number))
            .filter(|job| job.as_ref().map_or(true, &wanted))
            .take(count)
            .collect()
    }

    /// The last job before any job that is still running.
    ///
    /// # Errors
    /// When the directory or a job cannot be read.
    pub(crate) fn before_running(&self) -> io::Result<u64> {
        let mut before = 0;
        for number in self.numbers()? {
            match self.read(number) {
                Ok(job) if job.running => break,
                Ok(_) => before = number,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(before)
    }

    /// The newest jobs since this number, in the order they were started.
    pub(crate) fn after(&self, after: u64, count: usize) -> io::Result<Vec<Job>> {
        let mut jobs = Vec::new();
        for number in self
            .numbers()?
            .into_iter()
            .rev()
            .take_while(|number| *number > after)
            .take(count)
        {
            match self.read(number) {
                Ok(job) => jobs.push(job),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        jobs.reverse();
        Ok(jobs)
    }

    /// Every change, newest first, without what it showed. What is over is read once and kept in
    /// `read`, with the size and time of its file.
    ///
    /// # Errors
    /// When the folder or one of the files cannot be read.
    pub(crate) fn summaries(&self, read: &mut Summaries) -> io::Result<Vec<Job>> {
        let numbers = self.numbers()?;
        read.retain(|number, _| numbers.contains(number));
        numbers
            .into_iter()
            .rev()
            .map(|number| {
                let file = std::fs::metadata(self.file(number))?;
                let stamp = (file.len(), file.modified()?);
                if let Some((_, job)) = read.get(&number).filter(|(seen, _)| *seen == stamp) {
                    return Ok(job.clone());
                }
                let mut job = self.read(number)?;
                job.lines = Vec::new();
                if !job.running {
                    read.insert(number, (stamp, job.clone()));
                }
                Ok(job)
            })
            .collect()
    }

    /// One change; number 0 is the one before the first, which did nothing.
    ///
    /// # Errors
    /// When there is none with this number, or it cannot be read.
    pub fn read(&self, number: u64) -> io::Result<Job> {
        let mut job = Job {
            id: number,
            ..Job::default()
        };
        if number == 0 {
            return Ok(job);
        }
        let path = self.file(number);
        // Looked at before the text is read: once nobody holds the file, its text is complete.
        let held = match File::open(&path)?.try_lock_shared() {
            Ok(()) => false,
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Error(error)) => return Err(error),
        };
        let text = String::from_utf8_lossy(&std::fs::read(&path)?).into_owned();
        let mut ended = false;
        // The last line may still be in the making.
        for line in text
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
        {
            // A newer Orcargo may write something this one does not know.
            let Ok(event) = serde_json::from_str(line) else {
                continue;
            };
            match event {
                Event::Started {
                    time,
                    title,
                    by,
                    origin,
                } => {
                    (job.started, job.title, job.by) = (time, title, by);
                    job.followed.origin = origin;
                }
                Event::Line { text } => job.lines.push(text.into()),
                Event::Asked { number, text } => {
                    let text = text.into();
                    job.question = Some(Question { number, text });
                }
                Event::Answered { by } => {
                    job.question = None;
                    job.followed.waiting_in_terminal = false;
                    job.answered_by.extend(by);
                }
                Event::AskedInTerminal {} => job.followed.waiting_in_terminal = true,
                Event::Stage(reached) => job.followed.stages.push(reached),
                Event::Release(release) => job.followed.release = Some(release),
                Event::Artifact { seen } => job.followed.artifact = Some(seen),
                Event::Ended { time, problem } => {
                    ended = true;
                    job.finished = Some(time);
                    job.problem = problem.map(Into::into);
                }
            }
        }
        job.running = held && !ended;
        if !held && !ended {
            job.problem = Some(INTERRUPTED.into());
        }
        let running = job.running;
        job.followed.waiting_in_terminal &= running;
        job.question = job
            .question
            .filter(|open| running && !self.reply_file(number, open.number).exists());
        Ok(job)
    }

    /// Writes down that something begins, and gives the file that its program must hold.
    ///
    /// # Errors
    /// `AlreadyExists` when another page was faster, or why the file cannot be made.
    pub fn begin(
        &self,
        title: &str,
        now: u64,
        by: Option<&Asker>,
        origin: Origin,
    ) -> io::Result<(u64, File)> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.folder)?;
        let numbers = self.numbers()?;
        let number = numbers.last().map_or(1, |last| last.saturating_add(1));
        let file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(self.file(number))?;
        file.lock()?;
        write(
            &file,
            &Event::Started {
                time: now,
                title: title.to_owned(),
                by: by.cloned(),
                origin: Some(origin),
            },
        )?;
        file.sync_all()?;
        self.forget(&self.too_old(Sort::of(title), numbers)?)?;
        Ok((number, file))
    }

    /// The changes to forget before another one. Each sort is counted by itself, so many deployments or
    /// scheduled backups take no other change away.
    fn too_old(&self, sort: Sort, numbers: BTreeSet<u64>) -> io::Result<BTreeSet<u64>> {
        // Fewer files than are kept of one kind need no look.
        if numbers.len() < KEPT {
            return Ok(BTreeSet::new());
        }
        let mut same = Vec::new();
        for number in numbers {
            if self.sort(number)? == sort {
                same.push(number);
            }
        }
        let old = (same.len() + 1).saturating_sub(KEPT);
        Ok(same.into_iter().take(old).collect())
    }

    /// What the first line of a file says that it is.
    fn sort(&self, number: u64) -> io::Result<Sort> {
        let mut line = String::new();
        io::BufReader::new(File::open(self.file(number))?).read_line(&mut line)?;
        Ok(match serde_json::from_str(&line) {
            Ok(Event::Started { title, .. }) => Sort::of(&title),
            _ => Sort::Change,
        })
    }

    fn forget(&self, numbers: &BTreeSet<u64>) -> io::Result<()> {
        if numbers.is_empty() {
            return Ok(());
        }
        for entry in std::fs::read_dir(&self.folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let number = name.to_str().and_then(|name| name.split('.').next());
            if number
                .and_then(|number| number.parse().ok())
                .is_some_and(|number| numbers.contains(&number))
            {
                std::fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// Answers a question, and writes down who did. The first answer counts.
    ///
    /// # Errors
    /// `AlreadyExists` when it was answered before, or why the answer cannot be written.
    pub fn reply(
        &self,
        number: u64,
        question: u64,
        yes: bool,
        by: Option<&Asker>,
    ) -> io::Result<()> {
        // One line, so it is read whole or not at all.
        let mut line = if yes { "yes" } else { "no" }.to_owned();
        if let Some(by) = by {
            line.push(' ');
            line.push_str(&serde_json::to_string(by)?);
        }
        line.push('\n');
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.reply_file(number, question))?
            .write_all(line.as_bytes())
    }
}

/// Writes the end of a change that could not even begin.
///
/// # Errors
/// When the file cannot be written.
pub fn fail(file: &File, now: u64, problem: &str) -> io::Result<()> {
    write(
        file,
        &Event::Ended {
            time: now,
            problem: Some(problem.to_owned()),
        },
    )
}

/// Starts the program that carries out an order, in JSON, for a stack: with the number of the change and
/// the file it must hold and write. It must not wait for it.
pub type Launch = Box<dyn Fn(&Stack, u64, &str, File) -> io::Result<()> + Send + Sync>;

/// Starts a backup that nobody ordered, as a program of its own. The answer is whether it was started: not
/// while another change of the stack runs.
///
/// # Errors
/// Why it could not be started.
pub fn scheduled_backup(stack: &Stack, machine: &dyn Machine, launch: &Launch) -> io::Result<bool> {
    let order = Order::Change(ChangeOrder::Backup {});
    let by = (&Asker::Schedule, Origin::Schedule);
    by_itself(stack, machine, launch, SCHEDULED, &order, by, || Ok(()))
}

/// Starts a build of the newest commit that nobody ordered, as [`scheduled_backup`]. `note` runs once it is sure that
/// no other change goes before it.
///
/// # Errors
/// Why it could not be started.
pub(crate) fn build_of_commit(
    stack: &Stack,
    machine: &dyn Machine,
    launch: &Launch,
    version: &Version,
    note: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    let order = Order::Change(ChangeOrder::Build {
        version: version.clone(),
        git: true,
        file: None,
    });
    let by = (&Asker::Commit, Origin::Commit);
    by_itself(stack, machine, launch, &order.title(), &order, by, note)
}

fn by_itself(
    stack: &Stack,
    machine: &dyn Machine,
    launch: &Launch,
    title: &str,
    order: &Order,
    (by, origin): (&Asker, Origin),
    note: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    let jobs = Jobs::of(stack);
    if jobs.read(jobs.last()?)?.running {
        return Ok(false);
    }
    let order = serde_json::to_string(order)?;
    let begun = jobs.begin(title, machine.now(), Some(by), origin);
    let (number, file) = match begun {
        // Somebody on a page was faster.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        begun => begun?,
    };
    let ours = file.try_clone()?;
    if let Err(error) = note().and_then(|()| launch(stack, number, &order, file)) {
        fail(&ours, machine.now(), &format!("cannot start it: {error}"))?;
        return Err(error);
    }
    Ok(true)
}

/// Does what was ordered, and writes it into the file that [`Jobs::begin`] gave.
///
/// # Errors
/// When the end cannot be written; the change itself is over then.
pub fn work(
    stack: &Stack,
    machine: &dyn Machine,
    number: u64,
    order: &Order,
    file: &File,
) -> io::Result<()> {
    let jobs = Jobs::of(stack);
    // Written by whoever ordered it, before this program began.
    let by = jobs.read(number)?.by;
    let mut recorder = Recorder::new(jobs, machine, number, file, by);
    let result = order.carry_out(stack, machine, &mut recorder);
    let copy = result.is_ok() && matches!(order, Order::Change(ChangeOrder::Backup {}));
    write(
        file,
        &Event::Ended {
            time: machine.now(),
            problem: result.err(),
        },
    )?;
    if copy {
        // After the end, so that a slow line holds up no other change. How it went is in the history, and
        // `status` and the alerts tell it.
        drop(copies::after(stack, machine, recorder.asker()));
    }
    Ok(())
}

/// Deploys from a terminal, as [`in_terminal`].
///
/// # Errors
/// Those of `deploy`.
pub fn deploy_in_terminal<E: Display>(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
    deploy: impl FnOnce(Option<u64>, &mut dyn Person) -> Result<(), E>,
) -> Result<(), E> {
    in_terminal(stack, machine, person, &deployment(version), deploy)
}

/// Builds a version from a terminal, as [`in_terminal`].
///
/// # Errors
/// Those of `build`.
pub fn build_in_terminal<E: Display>(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
    build: impl FnOnce(&mut dyn Person) -> Result<(), E>,
) -> Result<(), E> {
    let title = format!("{BUILD}{version}");
    in_terminal(stack, machine, person, &title, |_, person| build(person))
}

/// Does something in a terminal, and writes it down as a change of the stack, so a page shows it too. The
/// terminal alone answers its question. A file that cannot be written is said once in the terminal and
/// stops nothing. `act` gets the number of the change, when it has one, and the person to follow.
fn in_terminal<E: Display>(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    title: &str,
    act: impl FnOnce(Option<u64>, &mut dyn Person) -> Result<(), E>,
) -> Result<(), E> {
    let jobs = Jobs::of(stack);
    let by = person.asker();
    let begun = lock::make_folder(stack)
        .map_err(|error| error.to_string())
        .and_then(|()| {
            jobs.begin(title, machine.now(), by.as_ref(), Origin::Terminal)
                .map_err(|error| error.to_string())
        });
    let (number, file) = match begun {
        Ok(begun) => begun,
        Err(error) => {
            person.show(&format!(
                "The panel will not show this change, as it cannot be written down: {error}"
            ));
            return act(None, person);
        }
    };
    let mut both = InTerminal {
        terminal: person,
        recorder: Recorder::new(jobs, machine, number, &file, by),
        told: false,
    };
    let result = act(Some(number), &mut both);
    both.record(|recorder| {
        recorder.write(&Event::Ended {
            time: machine.now(),
            problem: result.as_ref().err().map(ToString::to_string),
        });
    });
    result
}

/// The person at a terminal, whose change is written down as well.
struct InTerminal<'a> {
    terminal: &'a mut dyn Person,
    recorder: Recorder<'a>,
    /// Whether the terminal knows that the file is not complete.
    told: bool,
}

impl InTerminal<'_> {
    fn record(&mut self, write: impl FnOnce(&mut Recorder<'_>)) {
        write(&mut self.recorder);
        if self.recorder.incomplete && !self.told {
            self.told = true;
            self.terminal
                .show("The panel may show this change only in part: its file cannot be written.");
        }
    }
}

impl Person for InTerminal<'_> {
    fn asker(&self) -> Option<Asker> {
        self.terminal.asker()
    }

    fn show(&mut self, line: &str) {
        self.terminal.show(line);
        self.record(|recorder| recorder.show(line));
    }

    fn changes(&mut self) {
        self.terminal.changes();
    }

    fn stopped(&mut self) -> bool {
        self.terminal.stopped()
    }

    fn agrees(&mut self, question: &str) -> bool {
        self.record(|recorder| {
            recorder.show(question);
            recorder.write(&Event::AskedInTerminal {});
        });
        let yes = self.terminal.agrees(question);
        self.record(|recorder| {
            let by = recorder.by.clone();
            recorder.write(&Event::Answered { by });
            recorder.line(if yes { "yes" } else { "no" });
        });
        yes
    }

    fn stage(&mut self, stage: Stage) {
        self.terminal.stage(stage);
        self.record(|recorder| recorder.stage(stage));
    }

    fn release(&mut self, release: &ReleaseRef) {
        self.terminal.release(release);
        self.record(|recorder| recorder.release(release));
    }

    fn artifact(&mut self, seen: Artifact) {
        self.terminal.artifact(seen);
        self.record(|recorder| recorder.artifact(seen));
    }
}

/// The person who may look at the page.
struct Recorder<'a> {
    jobs: Jobs,
    machine: &'a dyn Machine,
    number: u64,
    file: &'a File,
    asked: u64,
    lines: usize,
    by: Option<Asker>,
    /// Whether something could not be written.
    incomplete: bool,
}

impl<'a> Recorder<'a> {
    fn new(
        jobs: Jobs,
        machine: &'a dyn Machine,
        number: u64,
        file: &'a File,
        by: Option<Asker>,
    ) -> Self {
        Self {
            jobs,
            machine,
            number,
            file,
            asked: 0,
            lines: 0,
            by,
            incomplete: false,
        }
    }

    fn write(&mut self, event: &Event) {
        // A full disk must not stop an update halfway.
        self.incomplete |= write(self.file, event).is_err();
    }

    fn line(&mut self, text: &str) {
        self.lines += 1;
        let text = match self.lines.cmp(&MOST_LINES) {
            std::cmp::Ordering::Less => text,
            std::cmp::Ordering::Equal => "(it goes on, but what it shows is no longer kept)",
            std::cmp::Ordering::Greater => return,
        };
        self.write(&Event::Line {
            text: text.to_owned(),
        });
    }

    /// The answer of the page and who gave it, once it is written completely.
    fn answer(&self) -> Option<(bool, Option<Asker>)> {
        let path = self.jobs.reply_file(self.number, self.asked);
        let text = std::fs::read_to_string(path).ok()?;
        let line = text.strip_suffix('\n')?;
        let (word, by) = line.split_once(' ').unwrap_or((line, ""));
        let yes = match word {
            "yes" => true,
            "no" => false,
            _ => return None,
        };
        Some((yes, serde_json::from_str(by).ok()))
    }
}

impl Person for Recorder<'_> {
    fn asker(&self) -> Option<Asker> {
        self.by.clone()
    }

    fn show(&mut self, line: &str) {
        for line in line.split('\n') {
            self.line(line);
        }
    }

    fn agrees(&mut self, question: &str) -> bool {
        self.asked += 1;
        self.write(&Event::Asked {
            number: self.asked,
            text: question.to_owned(),
        });
        let until = Instant::now() + PATIENCE;
        let answer = loop {
            if let Some(answer) = self.answer() {
                break Some(answer);
            }
            if Instant::now() > until {
                // Says no in the place of the person, unless the answer came just now.
                drop(self.jobs.reply(self.number, self.asked, false, None));
                break self.answer().filter(|(yes, _)| *yes);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let (answer, by) = answer.map_or((None, None), |(yes, by)| (Some(yes), by));
        self.write(&Event::Answered { by });
        let said = match answer {
            Some(true) => "yes",
            Some(false) => "no",
            None => "nobody answered, so no",
        };
        self.line(&format!("{question} {said}"));
        answer == Some(true)
    }

    fn stage(&mut self, stage: Stage) {
        let time = self.machine.now();
        self.write(&Event::Stage(Reached { stage, time }));
    }

    fn release(&mut self, release: &ReleaseRef) {
        self.write(&Event::Release(release.clone()));
    }

    fn artifact(&mut self, seen: Artifact) {
        self.write(&Event::Artifact { seen });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_build_orders_still_read_without_a_file_name() {
        for text in [
            r#"{"do":"build","version":"2"}"#,
            r#"{"do":"build","version":"2","git":true}"#,
        ] {
            let order: Order = serde_json::from_str(text).unwrap();
            assert!(matches!(
                order,
                Order::Change(ChangeOrder::Build { file: None, .. })
            ));
            assert_eq!(serde_json::to_string(&order).unwrap(), text);
        }
    }

    #[test]
    fn keeps_the_last_ones_and_knows_what_was_interrupted() {
        let folder = std::env::temp_dir().join(format!("orcargo-jobs-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&folder));
        let jobs = Jobs {
            folder: folder.clone(),
        };
        assert_eq!(jobs.last().unwrap(), 0);
        assert!(!jobs.read(0).unwrap().running);

        let (first, file) = jobs
            .begin("Stop everything", 100, None, Origin::Panel)
            .unwrap();
        // The program of the change gets the same open file, so the lock is its own too.
        let theirs = file.try_clone().unwrap();
        drop(file);
        assert!(jobs.read(first).unwrap().running);
        (&theirs).write_all(b"{\"event\":\"li").unwrap();
        assert_eq!(jobs.read(first).unwrap().lines, Vec::<ProgramText>::new());
        drop(theirs);
        // Another test may start a program now, which has a copy of every open file for an instant.
        let until = Instant::now() + Duration::from_secs(5);
        while jobs.read(first).unwrap().running && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let job = jobs.read(first).unwrap();
        assert!(!job.running);
        assert_eq!(job.problem.as_deref(), Some(INTERRUPTED));
        assert_eq!((job.title.as_str(), job.started), ("Stop everything", 100));

        jobs.reply(first, 1, true, None).unwrap();
        assert_eq!(
            jobs.reply(first, 1, false, None).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        for _ in 0..KEPT {
            let (_, file) = jobs.begin("Go back", 200, None, Origin::Panel).unwrap();
            fail(&file, 201, "no").unwrap();
        }
        assert_eq!(jobs.numbers().unwrap().len(), KEPT);
        assert!(!jobs.reply_file(first, 1).exists());
        let last = jobs.recent(1, |_| true).unwrap().remove(0);
        assert_eq!((last.id, last.finished), (51, Some(201)));
        assert_eq!(last.problem.as_deref(), Some("no"));
        // Deployments have their own count and push nothing else out.
        for _ in 0..=KEPT {
            let deploy = jobs.begin("Deploy 1.0.0", 300, None, Origin::Terminal);
            fail(&deploy.unwrap().1, 301, "no").unwrap();
        }
        assert_eq!(jobs.numbers().unwrap().len(), 2 * KEPT);
        assert_eq!(jobs.recent(200, Job::is_of_stack).unwrap().len(), KEPT);
        // Nor do the backups of a schedule, which can be many a day.
        for _ in 0..=KEPT {
            let backup = jobs.begin(SCHEDULED, 400, Some(&Asker::Schedule), Origin::Schedule);
            fail(&backup.unwrap().1, 401, "no").unwrap();
        }
        assert_eq!(jobs.numbers().unwrap().len(), 3 * KEPT);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
