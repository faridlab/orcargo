//! `orcargo install`, `update`, `rollback` and `restore`: the commands that change the version or the data of a
//! stack.
//!
//! One rule decides everything after a failure: while the database cannot have changed, the old
//! version starts again by itself; once it may have changed, only a person decides, unless the settings of the
//! stack say that it goes back with its backup.

use std::time::Duration;

use thiserror::Error;

use crate::asker::Asker;
use crate::backup;
use crate::code_app::{EntryError, HealthPage};
use crate::compose::{self, Container, Project};
use crate::config::{self, Stack, UpdateConfig};
use crate::files;
use crate::gateway::way;
use crate::history::{self, Attempt, DeploymentId, Ending, Event, History, HistoryError, Kind};
use crate::machine::{Held, Machine};
use crate::probe::{self, message_of};
use crate::progress::{Artifact, ReleaseRef, Stage};
use crate::report::{Outcome, Report};
use crate::restore_points::{self, BackupName, NameError};
use crate::retention::{self, New};
use crate::rules::{self, InForce, LetThrough, Reason};
use crate::settings::Settings;
use crate::time::utc;
use crate::version::{self, Version, VersionError};
use crate::{check, status, versions, why};

mod entries;
mod to_backup;
mod to_version;

pub(crate) use entries::{code_for_version, moving, moving_to, KEEPS_ITS_FOLDER};
pub use entries::{entries, set_entries};
pub use to_backup::{restore_to, Wish};
pub use to_version::{rollback_to, Back};

/// A new version must stay good this long, so one that starts and then crashes does not pass.
pub(crate) const STEADY: Duration = Duration::from_secs(10);
pub(crate) const PAUSE: Duration = Duration::from_secs(2);
/// How long an earlier version that runs may take to answer that it works, where running is enough.
const ANSWERS: Duration = Duration::from_secs(30);
/// How often, and how far apart, a failed step has this program ask again whether Ctrl-C ended it: one second together.
const LATE_ASKS: u32 = 20;
const LATE_PAUSE: Duration = Duration::from_millis(50);

/// Why a change did not start, or how it failed.
#[derive(Debug, Error)]
pub enum UpdateError {
    /// Only the removal can continue once the final backup has been made.
    #[error("this app has entered removal")]
    Removing,
    /// The data is half on its way into a volume, so which container has it is not certain.
    #[error("{MOVING}")]
    Moving,
    /// The settings file has no update steps.
    #[error("no `update` steps are set for this environment")]
    NotSet,
    /// The settings file has no steps for a first start.
    #[error("no `install` steps are set for this environment")]
    NoInstall,
    /// A first start would run on a stack that exists.
    #[error(
        "this stack exists already ({0}); a first start could harm its data. Use `orcargo update`"
    )]
    Exists(String),
    /// An update needs something that runs.
    #[error("nothing was ever started here under this project name. If the stack ran from another folder, give it the name it had there (COMPOSE_PROJECT_NAME in the env file); a first start would open it empty. Only for a new stack: `orcargo install`, or `orcargo deploy --first`")]
    Nothing,
    /// The version cannot be used or found.
    #[error(transparent)]
    Version(#[from] VersionError),
    /// The history cannot be used.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// The env file cannot be read.
    #[error("{0}")]
    Settings(String),
    /// The gateway is in a network that Compose would have to make anew.
    #[error("{0}; nothing was changed")]
    Gateway(String),
    /// The env file cannot be written.
    #[error("cannot change the env file: {0}")]
    Write(std::io::Error),
    /// A variable of the shell wins over the env file, so changing the file would do nothing.
    #[error("`{0}` is set in this shell and would win over the env file; run `unset {0}` first")]
    Shell(String),
    /// The version asked for is the one in use.
    #[error("{0} is already the version in use")]
    Same(Version),
    /// There is nothing to go back to.
    #[error("{0}")]
    NothingBefore(String),
    /// Releases are held, or this environment does not take this version.
    #[error("{0}. Nothing was changed. In an emergency, let it through in a terminal with --override \"<why>\"")]
    Held(String),
    /// The machine is not ready.
    #[error("the check found something to fix; nothing was changed")]
    NotReady,
    /// The person said no.
    #[error("nothing was changed")]
    Refused,
    /// The database stays as it is, because what it holds now could not be kept first.
    #[error("there is no backup of the database as it is now: {0}. The database was not put back and the version is the same. \
             Fix the backup, or accept with `--without-backup` that everything newer is lost for good")]
    NoBackup(String),
    /// The backup cannot be put back.
    #[error("{0}. Nothing was changed")]
    NotRestored(String),
    /// Nothing could show that the new version works, and this change needs that.
    #[error("nothing could show that the application works: {UNPROVEN}. To go without, set `health.required: false`")]
    Unproven,
    /// It failed, and the old version runs again.
    #[error("{reason}\n\nThe database was not changed. Version {version} runs again.")]
    Restored {
        /// What went wrong.
        reason: String,
        /// The version that runs.
        version: Version,
    },
    /// It failed after the database could change, and the old version runs again, as the settings ask.
    #[error("{reason}\n\n{data} Version {version} runs again.")]
    TakenBack {
        /// What went wrong.
        reason: String,
        /// What became of the data, in a sentence.
        data: String,
        /// The version that runs.
        version: Version,
    },
    /// What an app from code says about itself cannot be used or changed.
    #[error(transparent)]
    Entries(#[from] EntryError),
    /// The image does not give readable answers for this version.
    #[error("version {0} cannot start: its image is not on this machine, or what its code says about itself cannot be read. Build it again with `orcargo build`")]
    CodeLabel(Version),
    /// It failed, and a person must decide.
    #[error("{0}")]
    Failed(String),
}

/// What a stack without any proof of health can do.
pub(crate) const UNPROVEN: &str = concat!(
    "set `health.url` or `health.command`, ",
    "or give a service that runs the version a `healthcheck` in the Compose file",
);

/// Why nothing starts after a data folder was set and that was cut off.
pub(crate) const MOVING: &str = "the data of this app was on its way into a volume when that was cut off. Finish it first, with the same command, \
     orcargo build <app> --data <folder>, or on the page of the app.";

/// Why no backup can be made before a restore.
const NO_COMMAND: &str = "no `backup.command` is set";

/// What to do with the database when going back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Database {
    /// Start the old version on the database as it is now.
    Keep,
    /// Put the database back first. Everything written since then is lost, so a backup is made before.
    Restore {
        /// The person accepts that no backup is made, as when the database is too broken for one.
        without_backup: bool,
    },
}

/// The digest that the image of one service must have, from the review of a deployment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expected {
    service: String,
    digest: String,
}

/// Why a text is no [`Expected`].
#[derive(Debug, Error)]
#[error("write <service>=sha256:<64 hexadecimal digits>")]
pub struct ExpectedError;

impl std::str::FromStr for Expected {
    type Err = ExpectedError;

    fn from_str(text: &str) -> Result<Self, ExpectedError> {
        let (service, digest) = text.split_once('=').ok_or(ExpectedError)?;
        let digest = compose::digest(digest).ok_or(ExpectedError)?;
        if service.is_empty() || service.starts_with('-') {
            return Err(ExpectedError);
        }
        Ok(Self {
            service: service.to_owned(),
            digest,
        })
    }
}

/// The person at the keyboard.
pub trait Person {
    /// Shows a line.
    fn show(&mut self, line: &str);
    /// Shows what a check found, before a change.
    fn report(&mut self, report: &Report) {
        self.show(report.text().trim_end());
    }
    /// Asks to go on.
    fn agrees(&mut self, question: &str) -> bool;
    /// Asks to go on with something that loses data, by typing the name of the stack.
    fn types(&mut self, question: &str, _name: &str) -> bool {
        self.agrees(question)
    }
    /// Who asks for the change, to be written into the history; nothing when that is not known.
    fn asker(&self) -> Option<Asker> {
        None
    }
    /// The stack changes from here on, so being stopped must not leave it without a word.
    fn changes(&mut self) {}
    /// Whether the person asked to stop since this was asked the last time.
    fn stopped(&mut self) -> bool {
        false
    }
    /// A deployment reached this part.
    fn stage(&mut self, _stage: Stage) {}
    /// Which release a deployment brings.
    fn release(&mut self, _release: &ReleaseRef) {}
    /// Whether what runs after a deployment is what was reviewed.
    fn artifact(&mut self, _seen: Artifact) {}
}

struct Change<'a> {
    stack: &'a Stack,
    machine: &'a dyn Machine,
    person: &'a mut dyn Person,
    settings: Settings,
    setting: &'a str,
    /// When the first attempt began that is not finished or taken back yet.
    first: u64,
    /// The moment before the database could change; absent while it cannot have changed.
    before: Option<u64>,
    /// Whether the gateway was in a network of the stack at some point of this change.
    near: bool,
    /// Under which number the files of the version to go back to are kept, when a deployment replaced them.
    files: Option<DeploymentId>,
    /// Whether a version that only runs is not enough.
    must_prove: bool,
    /// The backup that the steps put back, in a restore to one of them.
    backup: Option<&'a BackupName>,
    /// Whether a version that runs is enough, also when its health address or command says no.
    running_is_enough: bool,
}

/// What a look at the stack says about one version.
struct Seen {
    /// The first thing that is not good yet.
    problem: Option<HealthProblem>,
    /// What shows that the version works.
    proof: Option<String>,
    /// The version runs and no service is in trouble, whatever the application itself answers.
    runs: bool,
    /// How often Docker started the containers again; empty when that is not known. A version that crashes and is
    /// started again looks as if it runs.
    restarts: Vec<(String, u64)>,
}

enum HealthProblem {
    Service { name: String, container: String },
    Other(String),
}

/// What is asked of a change beyond the version. Most of it comes with a deployment from another machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct Release<'a> {
    /// These images and no others.
    pub expected: &'a [Expected],
    /// The number of the files that were just put in their places.
    pub files: Option<&'a DeploymentId>,
    /// The rules of the settings file from before those files.
    pub before: Option<&'a InForce>,
    /// Why this version goes on even when the rules refuse it.
    pub despite: Option<&'a Reason>,
    /// Nobody watches it at a terminal, so a version that only runs is not enough.
    pub unwatched: bool,
}

impl<'a> Change<'a> {
    fn new(
        stack: &'a Stack,
        machine: &'a dyn Machine,
        person: &'a mut dyn Person,
    ) -> Result<Self, UpdateError> {
        if entries::moving(stack, machine) {
            return Err(UpdateError::Moving);
        }
        Self::while_moving(stack, machine, person)
    }

    /// The same for the move of a data folder itself.
    fn while_moving(
        stack: &'a Stack,
        machine: &'a dyn Machine,
        person: &'a mut dyn Person,
    ) -> Result<Self, UpdateError> {
        if crate::act::removal_started(stack, machine) {
            return Err(UpdateError::Removing);
        }
        let Some(setting) = &stack.settings.version_setting else {
            return Err(UpdateError::NotSet);
        };
        if machine.has_variable(setting) {
            return Err(UpdateError::Shell(setting.clone()));
        }
        let settings = probe::settings(stack, machine).map_err(UpdateError::Settings)?;
        Ok(Self {
            stack,
            machine,
            person,
            settings,
            setting,
            first: machine.now(),
            before: None,
            near: false,
            files: None,
            must_prove: false,
            backup: None,
            running_is_enough: false,
        })
    }

    /// The change is in the history, so the files of the release stay. What cannot be tidied up is told, and
    /// stops nothing: the next change does it.
    fn settle(&mut self) {
        let Some(id) = &self.files else { return };
        if let Err(error) = files::settle(self.stack, id) {
            self.person
                .show(&format!("Some files stay behind: {error}"));
        }
    }

    /// Starts an earlier version with the files it had, when a deployment replaced them.
    fn go_back(&mut self, version: &Version) -> Result<bool, String> {
        // An old version that only runs is better than none.
        self.must_prove = false;
        // Who stopped the new version still gets the old one back; asking again stops this too.
        self.person.stopped();
        let Some(id) = &self.files else {
            return self
                .set_version(version)
                .map_err(|error| error.to_string())
                .and_then(|()| self.start(version));
        };
        // The earlier files do not know what only the newer ones have, so it is listed before.
        let newer = compose::project(self.stack, self.machine)
            .and_then(|now| Ok((now, compose::containers(self.stack, self.machine)?)));
        files::put_back(self.stack, id).map_err(|error| error.to_string())?;
        self.person
            .show(&format!("The files of {version} are back."));
        // From here on its own settings count: how it starts, and what is healthy.
        let stack = config::load(&self.stack.file, Some(&self.stack.environment))
            .map_err(|error| error.to_string())?;
        let mut earlier = Change::new(&stack, self.machine, &mut *self.person)
            .map_err(|error| error.to_string())?;
        earlier.first = self.first;
        earlier.before = self.before;
        earlier.near = self.near;
        earlier.running_is_enough = self.running_is_enough;
        let removed = newer.and_then(|(now, containers)| earlier.leave_out(&now, &containers));
        if let Err(message) = removed {
            let message = message_of(&earlier.settings, &message);
            earlier.person.show(&format!(
                "Services that only the newer version has may still run; look with `docker compose ps -a`: {message}"
            ));
        }
        earlier.go_back(version)
    }

    /// Removes the containers of services that the newer files had and these do not: they would go on with the
    /// newer version on the same data, or hold a port that this one needs.
    fn leave_out(&mut self, newer: &Project, containers: &[Container]) -> Result<(), String> {
        let own = compose::project(self.stack, self.machine)?;
        for container in containers {
            let service = &container.service;
            if newer.services.contains_key(service) && !own.services.contains_key(service) {
                self.person.show(&format!(
                    "Removing {service}, which this version does not have."
                ));
                compose::remove_container(self.machine, &container.name)?;
            }
        }
        Ok(())
    }

    /// Has the gateway leave a network that Compose is about to make anew: with it there, `up`
    /// would stop the app and then fail. A step can change the Compose file, so this is asked
    /// again before each one. It stays out for as long as the answer is kept.
    fn make_way(&mut self) -> Result<Option<Held>, String> {
        let way = way::make(self.stack, self.machine)?;
        self.near |= way.near;
        for network in way.left {
            self.person.show(&format!(
                "The gateway left the network {network}, which Compose may have to make anew."
            ));
        }
        for line in way.stayed {
            self.person.show(&line);
        }
        Ok(way.hold)
    }

    /// A failure of a step or of `up`, with the way out when the gateway can have caused it.
    fn with_repair(&self, failure: String) -> String {
        if self.near {
            format!("{failure}\n{}", way::repair(self.stack))
        } else {
            failure
        }
    }

    fn write(&self, event: &Event) -> Result<(), HistoryError> {
        history::write(self.stack, self.machine, event)
    }

    fn finish(&self, ending: Ending, message: &str) -> Result<(), HistoryError> {
        self.write(&Event::Finished {
            time: self.machine.now(),
            ending,
            message: message.to_owned(),
            proven: None,
        })
    }

    /// The version runs. Whether something showed that it also works is written down with it.
    fn succeed(&self, proven: bool) -> Result<(), HistoryError> {
        self.write(&Event::Finished {
            time: self.machine.now(),
            ending: Ending::Succeeded,
            message: String::new(),
            proven: Some(proven),
        })
    }

    /// Stops before anything is changed when this change needs a proof that nothing can give.
    fn need_proof(
        &mut self,
        release: &Release<'_>,
        page: Option<&HealthPage>,
    ) -> Result<(), UpdateError> {
        let health = &self.stack.settings.health;
        self.must_prove = health
            .required
            .unwrap_or(release.files.is_some() || release.unwatched);
        if !self.must_prove || page.is_some() || health.url.is_some() || health.command.is_some() {
            return Ok(());
        }
        // The env file still names the version before, so that is the one the images have now.
        let now = version::current(&self.settings, self.setting)?.to_string();
        let project = compose::project(self.stack, self.machine)
            .map_err(|error| UpdateError::Failed(message_of(&self.settings, &error)))?;
        let checked = project.services.values().any(|service| {
            let image = service.image.as_deref().unwrap_or_default();
            service.has_healthcheck() && version::is_in(&now, image)
        });
        checked.then_some(()).ok_or(UpdateError::Unproven)
    }

    /// Whether the version may change the stack now. What is let through is given back to be written down.
    fn allowed(
        &self,
        version: &Version,
        release: &Release<'_>,
    ) -> Result<Option<LetThrough>, UpdateError> {
        // Read again at every question: somebody can hold releases while another question waits.
        let history = History::read(self.stack, self.machine)?;
        let own = self.stack.settings.release.as_ref();
        let refusals = rules::refusals(version, Some(&history), release.before, own);
        match release.despite {
            _ if refusals.is_empty() => Ok(None),
            None => Err(UpdateError::Held(rules::joined(&refusals))),
            Some(reason) => Ok(Some(LetThrough {
                reason: reason.to_string().into(),
                refusals,
            })),
        }
    }

    /// The same before the question, and says what is about to be let through.
    fn tell_allowed(
        &mut self,
        version: &Version,
        release: &Release<'_>,
    ) -> Result<(), UpdateError> {
        let passed = self.allowed(version, release)?;
        match (passed, release.despite) {
            (Some(passed), _) => self.person.show(&format!(
                "\nWARNING: this version is {}. This is written into the history.",
                passed.sentence()
            )),
            (None, Some(_)) => self.person.show(
                "\nNothing speaks against this version, so the reason of --override is not used.",
            ),
            (None, None) => {}
        }
        Ok(())
    }

    /// Everything that can refuse a version before the person is asked.
    fn may_begin(
        &mut self,
        version: &Version,
        release: &Release<'_>,
        page: Option<&HealthPage>,
    ) -> Result<(), UpdateError> {
        self.tell_allowed(version, release)?;
        ready(&check::run(self.stack, self.machine), self.person)?;
        self.need_proof(release, page)
    }

    /// Writes that a change starts. Where the gateway cannot get out of the way, nothing starts.
    fn begin(&mut self, event: &Event) -> Result<(), UpdateError> {
        self.person.changes();
        drop(self.make_way().map_err(UpdateError::Gateway)?);
        Ok(self.write(event)?)
    }

    /// Writes the version in the env file.
    fn set_version(&self, version: &Version) -> Result<(), UpdateError> {
        let Some(path) = &self.stack.settings.env_file else {
            return Err(UpdateError::NotSet);
        };
        let path = self.stack.path(path);
        let text = self.machine.read(&path).map_err(UpdateError::Write)?;
        let new = version::with(&text, self.setting, version)?;
        self.machine
            .replace(&path, &new)
            .map_err(UpdateError::Write)
    }

    /// An error when the person asked to stop.
    fn go_on(&mut self) -> Result<(), String> {
        if self.person.stopped() {
            return Err("it was stopped with Ctrl-C".to_owned());
        }
        Ok(())
    }

    /// Whether the person asked to stop during a step. A step that failed may have ended by the same signal
    /// before this program took it down, so the word of it gets a moment to arrive.
    fn was_stopped(&mut self, worked: bool) -> bool {
        let mut left = if worked { 0 } else { LATE_ASKS };
        loop {
            if self.person.stopped() {
                return true;
            }
            if left == 0 {
                return false;
            }
            left -= 1;
            self.machine.wait(LATE_PAUSE);
        }
    }

    /// Runs the steps and stops at the first failure.
    fn steps(&mut self, lines: &[String], version: &Version) -> Result<(), String> {
        let version = version.to_string();
        // A restore to a backup belongs to no update, so a script that asks for its number must not find one.
        let update = self
            .backup
            .map_or_else(|| self.first.to_string(), |_| String::new());
        let backup = self.backup.map_or("", BackupName::as_str);
        let before = self.before.map(utc).unwrap_or_default();
        for line in lines {
            self.go_on()?;
            let _hold = self.make_way()?;
            let shown = self.settings.hide(line);
            self.person.show(&format!("\n> {shown}"));
            let mut last = Vec::new();
            let (settings, person) = (&self.settings, &mut *self.person);
            let result = self.machine.step(
                line,
                &[
                    ("ORCARGO_VERSION", &version),
                    ("ORCARGO_UPDATE", &update),
                    ("ORCARGO_BEFORE", &before),
                    ("ORCARGO_BACKUP", backup),
                ],
                &mut |text| {
                    let text = probe::clean(settings, text);
                    person.show(&format!("  {text}"));
                    // Programs often end their message with empty lines.
                    if text.trim().is_empty() {
                        return;
                    }
                    if last.len() == 3 {
                        last.remove(0);
                    }
                    last.push(text);
                },
            );
            // The step got the signal too, and may call that a success or a failure of its own.
            if self.was_stopped(matches!(result, Ok(true))) {
                let reason = format!("`{shown}` was stopped with Ctrl-C");
                return Err(self.with_repair(reason));
            }
            match result {
                Ok(true) => {}
                Ok(false) => {
                    let said = message_of(&self.settings, &last.join("\n"));
                    return Err(self.with_repair(format!("`{shown}` failed: {said}")));
                }
                Err(error) => return Err(self.with_repair(format!("`{shown}` failed: {error}"))),
            }
        }
        Ok(())
    }

    /// Starts a version whose number is in the env file already, and waits until it is healthy.
    fn start(&mut self, version: &Version) -> Result<bool, String> {
        let lines = &self.stack.settings.rollback.start;
        if lines.is_empty() {
            let _hold = self.make_way()?;
            self.person.show("\n> docker compose up -d");
            compose::up(self.stack, self.machine).map_err(|error| {
                let error = message_of(&self.settings, &error);
                self.with_repair(format!("starting failed: {error}"))
            })?;
        } else {
            self.steps(lines, version)?;
        }
        self.wait_until_healthy(version)
    }

    /// Waits until everything that can be asked is good, and answers whether something showed that the version works.
    fn wait_until_healthy(&mut self, version: &Version) -> Result<bool, String> {
        let limit = self.stack.settings.health.wait.0;
        self.person.show(&format!(
            "\nWaiting until {version} is healthy, at most {}.",
            self.stack.settings.health.wait
        ));
        let mut waited = Duration::ZERO;
        let mut good_since: Option<Duration> = None;
        let mut runs_since: Option<Duration> = None;
        let mut last_restarts = Vec::new();
        loop {
            let begin = self.machine.now();
            let Seen {
                mut problem,
                proof,
                runs,
                restarts,
            } = self.seen(version);
            if crashed(&last_restarts, &restarts) {
                problem = problem.or_else(|| {
                    Some(HealthProblem::Other(
                        "it crashed, and Docker started it again".to_owned(),
                    ))
                });
                runs_since = None;
            }
            last_restarts.clone_from(&restarts);
            // What was asked while the signal came says nothing.
            self.go_on()
                .map_err(|stopped| format!("{stopped} before {version} was seen to be healthy"))?;
            match (&problem, good_since) {
                (None, Some(since)) if waited.saturating_sub(since) >= STEADY => {
                    self.person.show(&match &proof {
                        Some(proof) => format!("\nVerified that {version} works: {proof}."),
                        None => format!(
                            "\nNOT verified that {version} works, only that it runs: {UNPROVEN}."
                        ),
                    });
                    return Ok(proof.is_some());
                }
                (None, None) => good_since = Some(waited),
                (None, Some(_)) => {}
                (Some(_), _) => good_since = None,
            }
            // Something good at the limit may finish its steady time; something bad may not.
            runs_since = (runs && !restarts.is_empty()).then(|| runs_since.unwrap_or(waited));
            let enough = self.running_is_enough
                && runs_since.is_some_and(|since| waited.saturating_sub(since) >= STEADY);
            let limit = if enough { limit.min(ANSWERS) } else { limit };
            if let (Some(problem), true) = (problem, waited >= limit) {
                let problem = self.explain_health(problem);
                if enough {
                    self.person.show(&format!(
                        "\nNOT verified that {version} works, only that it runs: {problem}."
                    ));
                    return Ok(false);
                }
                return Err(format!("{version} did not become healthy: {problem}"));
            }
            self.machine.wait(PAUSE);
            // The questions themselves take time too.
            waited += Duration::from_secs(self.machine.now().saturating_sub(begin)).max(PAUSE);
        }
    }

    fn explain_health(&mut self, problem: HealthProblem) -> String {
        match problem {
            HealthProblem::Other(text) => text,
            HealthProblem::Service { name, container } => {
                let settings = probe::settings(self.stack, self.machine);
                let why = why::of(self.machine, &container, settings.as_ref().ok());
                for line in why.details() {
                    self.person.show(&line);
                }
                format!("{name} is not well: {}", why.reason)
            }
        }
    }

    /// Looks at the stack. What cannot be checked holds up only a change that needs a proof.
    fn seen(&self, version: &Version) -> Seen {
        let (services, findings) = status::running(self.stack, self.machine, &self.settings);
        let finding = findings
            .iter()
            .find(|finding| finding.outcome > Outcome::Unknown)
            .map(|finding| format!("{}: {}", finding.label, finding.detail));
        let version = version.to_string();
        let runs = services.iter().any(|service| {
            service.state == "running" && version::is_in(&version, &service.version)
        });
        let proof = status::proof(&services, &findings, &version);
        let names: Vec<&str> = services
            .iter()
            .map(|service| service.container.as_str())
            .filter(|name| !name.is_empty())
            .collect();
        let restarts = compose::restarts(self.machine, &names);
        let service = services
            .into_iter()
            .find(|service| service.outcome > Outcome::Unknown);
        let good = runs && service.is_none();
        let problem = service
            .map(|service| HealthProblem::Service {
                name: service.service,
                container: service.container,
            })
            .or_else(|| {
                finding
                    .or_else(|| (!runs).then(|| format!("no service runs version {version}")))
                    .or_else(|| {
                        (self.must_prove && proof.is_none())
                            .then(|| "it runs, and nothing shows that it works".to_owned())
                    })
                    .map(HealthProblem::Other)
            });
        Seen {
            problem,
            proof,
            runs: good,
            restarts,
        }
    }

    /// Removes older archives after a finished update, where an owner chose how many stay, and the images of
    /// older versions that were built here.
    fn tidy(&mut self, version: &Version) {
        let new = New::OfUpdate { first: self.first };
        let mut lines = retention::after(self.stack, self.machine, new).lines();
        lines.extend(versions::remove_old(self.stack, self.machine, version));
        for line in lines {
            self.person.show(&line);
        }
    }

    /// The images on this machine must be the reviewed ones. One that is not is fetched once more, as no
    /// step has to fetch every image; then what is here decides. An image without a digest of a registry,
    /// such as one that was built here, is not the reviewed one either.
    fn expect(&mut self, expected: &[Expected]) -> Result<(), String> {
        if expected.is_empty() {
            return Ok(());
        }
        let hidden = |change: &Self, error: &str| message_of(&change.settings, error);
        let project = compose::project(self.stack, self.machine)
            .map_err(|error| hidden(self, &format!("cannot compare the images: {error}")))?;
        for Expected { service, digest } in expected {
            let image = project
                .services
                .get(service)
                .and_then(|service| service.image.as_deref())
                .ok_or_else(|| {
                    format!("the review names an image for {service}, and the stack has none")
                })?;
            let has = || compose::digests(self.machine, image).contains(digest);
            if has() {
                continue;
            }
            self.person.show(&format!(
                "\nThe reviewed image of {service} is not here yet. Fetching it."
            ));
            let fetched = compose::pull(self.stack, self.machine, service);
            if !has() {
                let why = fetched.err().map_or_else(
                    || "its name gives another image now".to_owned(),
                    |error| hidden(self, &error),
                );
                return Err(format!(
                    "the image of {service} is not the reviewed one: {why}"
                ));
            }
        }
        self.person.show("\nThe images here are the reviewed ones.");
        Ok(())
    }

    /// There must be a backup made during this update. When an update is tried again after a failed
    /// migration, that is the first backup: a new one would hold the changed database.
    fn fresh_backup(&mut self) -> Result<(), String> {
        let Some(backup) = &self.stack.settings.backup else {
            return Ok(());
        };
        let made = status::backup_time(backup, self.machine, &self.settings)?;
        if made < self.first {
            return Err(format!(
                "the steps before the migration made no new backup; the last one is from {}",
                utc(made)
            ));
        }
        self.person
            .show(&format!("\nBackup made at {}.", utc(made)));
        Ok(())
    }
}

/// Whether Docker started one of the containers again between two looks.
fn crashed(before: &[(String, u64)], now: &[(String, u64)]) -> bool {
    now.iter().any(|(name, count)| {
        before
            .iter()
            .any(|(other, earlier)| other == name && count > earlier)
    })
}

/// Brings the stack to another version.
///
/// # Errors
/// Why nothing was changed, or what failed and what runs now.
pub fn update(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    to: &Version,
) -> Result<(), UpdateError> {
    update_to(stack, machine, person, to, Release::default())
}

/// Brings the stack to another version as a deployment asks. The images are compared after the steps before
/// the migration, while the old version can still start again by itself.
///
/// # Errors
/// As [`update`].
pub fn update_to(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    to: &Version,
    release: Release<'_>,
) -> Result<(), UpdateError> {
    let steps: &UpdateConfig = stack.settings.update.as_ref().ok_or(UpdateError::NotSet)?;
    let (mut change, from) = prepare_update(stack, machine, person, to, &release)?;
    let code = code_for_version(stack, machine, Some(to))?;
    let page = code
        .as_ref()
        .and_then(|(_, runtime)| runtime.health.as_ref());
    let version_steps = code.as_ref().map(|(owner, runtime)| owner.steps(runtime));
    let steps = version_steps.as_ref().map_or(steps, |steps| &steps.update);
    change.may_begin(to, &release, page)?;
    change.person.show(&format!(
        "\n{}, {}: from {from} to {to}.",
        stack.name, stack.environment
    ));
    if stack.settings.backup.is_none() && !steps.migrate.is_empty() {
        change
            .person
            .show("No `backup` is set, so Orcargo cannot check that a backup is made before the migration.");
    }
    // The backup of this change holds what the old version left only when no earlier attempt got this far: after
    // one, people can have used the stack, and going back would lose that without a question.
    let by_itself = stack.settings.rollback.automatic && change.before.is_none();
    if change.before.is_some() {
        change.person.show(
            "An earlier attempt may have changed the database, so the old version will not start by itself after a failure.",
        );
    }
    if stack.settings.confirm
        && !change
            .person
            .agrees("The stack may stop during the update. Go on?")
    {
        return Err(UpdateError::Refused);
    }

    let started = machine.now();
    // The backup of an earlier attempt counts only while that attempt may have changed the database;
    // otherwise the old version ran on, and a new backup holds more.
    if change.before.is_none() {
        change.first = started;
    }
    change.begin(&Event::Started {
        time: started,
        kind: Kind::Update,
        from: from.clone(),
        to: to.clone(),
        first: change.first,
        before: change.before,
        by: change.person.asker(),
        deployment: DeploymentId::of(machine),
        files: change.files.clone(),
        let_through: change.allowed(to, &release)?,
        backup: None,
        by_itself: false,
    })?;
    change.settle();

    let prepared = change
        .set_version(to)
        .map_err(|error| error.to_string())
        .and_then(|()| change.steps(&steps.before_migrate, to))
        .and_then(|()| change.fresh_backup())
        .and_then(|()| change.expect(release.expected))
        .and_then(|()| change.go_on());
    if let Err(reason) = prepared {
        if change.before.is_some() {
            return Err(stuck(&change, &from, &reason)?);
        }
        return Err(restore(&mut change, &from, reason)?);
    }

    let now = machine.now();
    change.write(&Event::DatabaseTouched { time: now })?;
    change.before = change.before.or(Some(now));
    let result = change
        .steps(&steps.migrate, to)
        .and_then(|()| change.steps(&steps.after_migrate, to))
        .and_then(|()| change.wait_until_healthy(to));
    let proven = match result {
        Ok(proven) => proven,
        Err(reason) if by_itself => return Err(take_back(&mut change, &from, to, reason)?),
        Err(reason) => return Err(stuck(&change, &from, &reason)?),
    };
    change.succeed(proven)?;
    change.person.show(&format!("\n{to} runs."));
    // Only now, with the new version running: the backup of this update was made and verified
    // above, and it is the one that going back puts back, so it stays whatever was chosen.
    change.tidy(to);
    Ok(())
}

fn prepare_update<'a>(
    stack: &'a Stack,
    machine: &'a dyn Machine,
    person: &'a mut dyn Person,
    to: &Version,
    release: &Release<'_>,
) -> Result<(Change<'a>, Version), UpdateError> {
    let mut change = Change::new(stack, machine, person)?;
    let written = version::current(&change.settings, change.setting)?;
    let history = History::read(stack, machine)?;
    let started = match history.attempts.last() {
        Some(last) => last.kind != Kind::Install || last.settled(),
        // Docker that does not answer is a finding of the check below.
        None => compose::containers(stack, machine).map_or(true, |found| !found.is_empty()),
    };
    if !started {
        return Err(UpdateError::Nothing);
    }
    // After a failure the env file can name a version that never worked. The last one that did, and
    // what is known about the database, come from the unfinished attempt.
    let open = history.attempts.last().filter(|last| !last.settled());
    let from = match open {
        Some(last) => {
            change.before = last.before;
            change.first = last.first;
            change.files.clone_from(&last.files);
            let good = match last.kind {
                Kind::Update => &last.from,
                Kind::Rollback | Kind::Install => &last.to,
            };
            good.clone()
        }
        None => written,
    };
    // New files kept those of an unfinished change as well, so they lead back to the same version.
    change.files = release.files.cloned().or(change.files);
    if open.is_none() && from == *to {
        return Err(UpdateError::Same(from));
    }

    Ok((change, from))
}

/// Starts a stack for the first time.
///
/// # Errors
/// Why nothing was started, or what failed.
pub fn install(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
) -> Result<(), UpdateError> {
    install_of(stack, machine, person, version, Release::default())
}

/// Starts a stack for the first time as a deployment asks. The images are fetched and compared before the
/// first step, as any of the steps can fill the database.
///
/// # Errors
/// As [`install`].
pub fn install_of(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
    release: Release<'_>,
) -> Result<(), UpdateError> {
    let steps = &stack.settings.install;
    if steps.is_empty() {
        return Err(UpdateError::NoInstall);
    }
    let mut change = Change::new(stack, machine, person)?;
    let history = History::read(stack, machine)?;
    // Only a first start that did not finish may be tried again on what it left behind.
    match history.attempts.last() {
        Some(last) if last.kind == Kind::Install && !last.settled() => {}
        Some(last) => return Err(UpdateError::Exists(last.sentence())),
        None => {
            let found = existing(stack, machine).map_err(|error| {
                let error = message_of(&change.settings, &error);
                UpdateError::Failed(format!("cannot see whether the stack exists: {error}"))
            })?;
            if let Some(found) = found {
                return Err(UpdateError::Exists(found));
            }
        }
    }
    let code = code_for_version(stack, machine, Some(version))?;
    let page = code
        .as_ref()
        .and_then(|(_, runtime)| runtime.health.as_ref());
    let version_steps = code.as_ref().map(|(owner, runtime)| owner.steps(runtime));
    let steps = version_steps.as_ref().map_or(steps, |steps| &steps.install);
    change.may_begin(version, &release, page)?;
    change.person.show(&format!(
        "\n{}, {}: first start of {version}.",
        stack.name, stack.environment
    ));
    if stack.settings.confirm && !change.person.agrees("Go on?") {
        return Err(UpdateError::Refused);
    }
    let let_through = change.allowed(version, &release)?;
    let now = machine.now();
    change.files = release.files.cloned();
    change.begin(&Event::Started {
        time: now,
        kind: Kind::Install,
        from: version.clone(),
        to: version.clone(),
        first: now,
        before: None,
        by: change.person.asker(),
        deployment: DeploymentId::of(machine),
        files: change.files.clone(),
        let_through,
        backup: None,
        by_itself: false,
    })?;
    change.settle();
    let result = change
        .set_version(version)
        .map_err(|error| error.to_string())
        .and_then(|()| change.expect(release.expected))
        .and_then(|()| change.steps(steps, version))
        .and_then(|()| change.wait_until_healthy(version));
    let proven = match result {
        Ok(proven) => proven,
        Err(reason) => {
            change.finish(Ending::Failed, &reason)?;
            return Err(UpdateError::Failed(format!(
                "{reason}\n\nThe first start did not finish. Fix the cause and run it again."
            )));
        }
    };
    change.succeed(proven)?;
    change.person.show(&format!("\n{version} runs."));
    Ok(())
}

/// A container or a volume that a stack left on this machine.
fn existing(stack: &Stack, machine: &dyn Machine) -> Result<Option<String>, String> {
    if let Some(container) = compose::containers(stack, machine)?.first() {
        return Ok(Some(format!("container {}", container.name)));
    }
    let project = compose::project(stack, machine)?;
    let volumes = compose::volumes(machine, &project.name)?;
    Ok(volumes.first().map(|name| format!("volume {name}")))
}

fn ready(report: &Report, person: &mut dyn Person) -> Result<(), UpdateError> {
    person.report(report);
    if report.outcome == Outcome::Fail {
        return Err(UpdateError::NotReady);
    }
    Ok(())
}

/// Starts the old version again. Only for a failure before the database could change.
fn restore(
    change: &mut Change,
    from: &Version,
    reason: String,
) -> Result<UpdateError, HistoryError> {
    change.person.show(&format!(
        "\n{reason}\n\nThe database was not changed. Starting {from} again."
    ));
    match change.go_back(from) {
        Ok(_) => {
            change.finish(Ending::Restored, &reason)?;
            Ok(UpdateError::Restored {
                reason,
                version: from.clone(),
            })
        }
        Err(second) => {
            let message = format!("{reason}; then {from} did not start again: {second}");
            change.finish(Ending::Failed, &message)?;
            Ok(UpdateError::Failed(format!(
                "{message}\n\nThe database was not changed. Fix the cause, then run `orcargo rollback` to start {from}."
            )))
        }
    }
}

/// Goes back after a failure from the migration on, where the settings say that nobody has to be asked: with the
/// data of the backup that this update made, when there are steps for that. The history holds it as a change of its
/// own, written before it begins, so one that is interrupted can be finished with `rollback`.
fn take_back(
    change: &mut Change,
    from: &Version,
    to: &Version,
    reason: String,
) -> Result<UpdateError, HistoryError> {
    change.finish(Ending::Failed, &reason)?;
    // Who stopped the new version still gets the old one back; asking again stops this too.
    change.person.stopped();
    change.person.show(&format!(
        "\n{reason}\n\nIt goes back by itself. Starting {from} again."
    ));
    change.write(&Event::Started {
        time: change.machine.now(),
        kind: Kind::Rollback,
        from: to.clone(),
        to: from.clone(),
        first: change.first,
        before: change.before,
        by: change.person.asker(),
        deployment: None,
        files: change.files.clone(),
        let_through: None,
        backup: None,
        by_itself: true,
    })?;
    // It ran before this change, and there is no other version to turn to.
    change.running_is_enough = true;
    let steps = &change.stack.settings.rollback.restore_database;
    let result = change
        .set_version(from)
        .map_err(|error| error.to_string())
        .and_then(|()| change.steps(steps, from))
        .and_then(|()| change.go_back(from));
    let (data, choice) = if steps.is_empty() {
        (
            "The data was not put back, as this stack has no steps for that.".to_owned(),
            "keep",
        )
    } else {
        let moment = change.before.map(utc).unwrap_or_default();
        (format!("The data is as it was at {moment}."), "restore")
    };
    match result {
        Ok(proven) => {
            change.succeed(proven)?;
            Ok(UpdateError::TakenBack {
                reason,
                data,
                version: from.clone(),
            })
        }
        Err(second) => {
            change.finish(Ending::Failed, &second)?;
            Ok(UpdateError::Failed(format!(
                "{reason}\n\nGoing back to {from} did not finish either: {second}\n\n\
                 Fix the cause, then run `orcargo rollback --database {choice}`."
            )))
        }
    }
}

/// Records the failure and explains the choices. It changes nothing more.
fn stuck(change: &Change, from: &Version, reason: &str) -> Result<UpdateError, HistoryError> {
    change.finish(Ending::Failed, reason)?;
    let moment = change.before.map(utc).unwrap_or_default();
    // A choice that this stack has no steps for is not offered.
    let restore = if change.stack.settings.rollback.restore_database.is_empty() {
        format!(
            "No `rollback.restore_database` steps are set, so Orcargo cannot put the data back.\n  \
             Where {from} needs the data of {moment}, put that back yourself first."
        )
    } else {
        format!(
            "3. orcargo rollback --database restore   After a backup, the database goes back to {moment};\n     \
             everything written since then is lost."
        )
    };
    Ok(UpdateError::Failed(format!(
        "{reason}\n\n\
         The database may have changed, so Orcargo does not go back by itself. Choose:\n  \
         1. Fix the cause and run the update again, to this version or a newer one.\n  \
         2. orcargo rollback --database keep      {from} starts on the database as it is now.\n  \
         {restore}"
    )))
}

/// The choices about the database when going back, as far as the stack has steps for them.
fn choices(stack: &Stack, to: &Version, moment: &str) -> String {
    if stack.settings.rollback.restore_database.is_empty() {
        return format!(
            "The update may have changed the database, and going back changes the code, not the data. \
             No `rollback.restore_database` steps are set, so Orcargo cannot put the data back.\n  \
             orcargo rollback --database keep      {to} starts on the database as it is now.\n                                         \
             Only when {to} can work with it, or after you put the database back to {moment} yourself."
        );
    }
    format!(
        "The update may have changed the database, and going back changes the code, not the data. Choose:\n  \
         orcargo rollback --database keep      {to} starts on the database as it is now.\n                                         \
         Only when {to} can work with it, or after you put the database back yourself.\n  \
         orcargo rollback --database restore   After a backup, the database goes back to {moment};\n                                         \
         everything written since then is lost."
    )
}

/// Going back needs the files that the version had, when a deployment replaced them.
fn still_kept(change: &Change, to: &Version) -> Result<(), UpdateError> {
    let Some(id) = &change.files else {
        return Ok(());
    };
    files::check(change.stack, id).map_err(|error| {
        UpdateError::Failed(format!(
            "the files of {to} are not kept here any more: {error}. Nothing was changed. Deploy {to} again from the machine with its git tag"
        ))
    })
}

/// The backup that a person chose together with the version. When that change did not finish, the same one goes on.
fn chosen_backup(last: &Attempt) -> Result<Option<BackupName>, UpdateError> {
    last.backup
        .as_ref()
        .map(|name| name.to_string().parse())
        .transpose()
        .map_err(|error: NameError| UpdateError::NotRestored(error.to_string()))
}

/// The version that going back begins from, and the one it leads to.
fn way_back(last: &Attempt) -> Result<(Version, Version), UpdateError> {
    let nothing = |text: &str| Err(UpdateError::NothingBefore(text.to_owned()));
    match (last.kind, last.ending) {
        (Kind::Update | Kind::Rollback, Some(Ending::Restored)) => {
            nothing(&format!(
                "the last change was taken back already; {} runs",
                last.from
            ))
        }
        (Kind::Rollback, Some(Ending::Succeeded)) => {
            nothing(&format!(
                "the last change already went back to {}; use `orcargo update <version>` for another one",
                last.to
            ))
        }
        (Kind::Install, _) => {
            nothing(
                "only the first start happened here, so there is no version to go back to",
            )
        }
        (Kind::Update, _) => Ok((last.to.clone(), last.from.clone())),
        // An unfinished rollback goes on to where it was going.
        (Kind::Rollback, _) => Ok((last.from.clone(), last.to.clone())),
    }
}

/// What the person has to agree to before going back.
fn question(stack: &Stack, database: Database, moment: &str) -> Result<String, UpdateError> {
    let Database::Restore { without_backup } = database else {
        return Ok("The stack may stop for a moment. Go on?".to_owned());
    };
    if stack.settings.rollback.restore_database.is_empty() {
        return Err(UpdateError::NothingBefore(format!(
            "no `rollback.restore_database` steps are set; put the database back to {moment} by hand, \
             then run `orcargo rollback --database keep`"
        )));
    }
    if !without_backup && backup::command(stack).is_none() {
        return Err(UpdateError::NoBackup(NO_COMMAND.to_owned()));
    }
    Ok(back_up_question(moment, without_backup))
}

/// What is lost when the data goes back to a moment.
fn back_up_question(moment: &str, without_backup: bool) -> String {
    let lost = format!("verything written to the database since {moment} will be LOST");
    if without_backup {
        format!("E{lost}, and NO backup of it is made. Go on?")
    } else {
        format!("A backup is made first. Then e{lost}. Go on?")
    }
}

/// Keeps what a restore is about to throw away. Also when an earlier try made a backup already: people may
/// have used the stack since then. Answers with the moment of that backup.
fn back_up_first(change: &mut Change) -> Result<u64, UpdateError> {
    change
        .person
        .show("\nMaking a backup of the database as it is now.");
    change.person.changes();
    let by = change.person.asker();
    let made = backup::under_lock(change.stack, change.machine, by, false)
        .map_err(|error| UpdateError::NoBackup(error.to_string()))?;
    change
        .person
        .show(&format!("Backup made at {}.", utc(made)));
    change
        .go_on()
        .map_err(|stopped| UpdateError::Failed(format!("{stopped}. Nothing was changed.")))?;
    Ok(made)
}

/// Brings the stack back to the version before the last update.
///
/// # Errors
/// Why nothing was changed, or what failed.
pub fn rollback(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    database: Option<Database>,
) -> Result<(), UpdateError> {
    if stack.settings.update.is_none() {
        return Err(UpdateError::NotSet);
    }
    let mut change = Change::new(stack, machine, person)?;
    let history = History::read(stack, machine)?;
    let nothing = |text: &str| UpdateError::NothingBefore(text.to_owned());
    let last = history
        .attempts
        .last()
        .ok_or_else(|| nothing("nothing was updated yet, so there is no version to go back to"))?;
    let (from, to) = way_back(last)?;
    change.first = last.first;
    change.before = last.before;
    // As when it goes back by itself: the page that is asked for can be one that only the newer version has.
    change.running_is_enough = stack.settings.rollback.automatic;
    change.files.clone_from(&last.files);
    code_for_version(stack, machine, Some(&to))?;
    let named = chosen_backup(last)?;
    still_kept(&change, &to)?;
    let moment = last.before.map(utc).unwrap_or_default();

    change.person.show(&format!(
        "\n{}, {}: back from {from} to {to}.",
        stack.name, stack.environment
    ));
    let database = match (last.before.is_some(), database) {
        (false, Some(Database::Restore { .. })) => {
            return Err(nothing(
                "the update never reached the database, so there is nothing to put back; run `orcargo rollback`",
            ));
        }
        (false, _) => Database::Keep,
        (true, Some(database)) => database,
        (true, None) => return Err(UpdateError::Failed(choices(stack, &to, &moment))),
    };
    let restore = if named.is_some() {
        restore_points::steps(stack).unwrap_or_default()
    } else {
        stack.settings.rollback.restore_database.clone()
    };
    change.backup = named.as_ref();
    let question = question(stack, database, &moment)?;
    // Losing data is always asked, also where other changes are not.
    let ask = stack.settings.confirm || matches!(database, Database::Restore { .. });
    if ask && !change.person.agrees(&question) {
        return Err(UpdateError::Refused);
    }
    if matches!(
        database,
        Database::Restore {
            without_backup: false
        }
    ) {
        back_up_first(&mut change)?;
    }

    change.begin(&Event::Started {
        time: machine.now(),
        kind: Kind::Rollback,
        from,
        to: to.clone(),
        first: change.first,
        before: change.before,
        by: change.person.asker(),
        deployment: None,
        files: change.files.clone(),
        let_through: None,
        backup: named.clone(),
        by_itself: false,
    })?;
    let steps: &[String] = if matches!(database, Database::Restore { .. }) {
        &restore
    } else {
        &[]
    };
    let result = change
        .set_version(&to)
        .map_err(|error| error.to_string())
        // The steps that made the backup know how to put it back, so the files change only after them.
        .and_then(|()| change.steps(steps, &to))
        .and_then(|()| change.go_back(&to));
    let proven = match result {
        Ok(proven) => proven,
        Err(reason) => {
            change.finish(Ending::Failed, &reason)?;
            return Err(UpdateError::Failed(format!(
                "{reason}\n\nGoing back did not finish. Fix the cause and run `orcargo rollback` again."
            )));
        }
    };
    change.succeed(proven)?;
    change.person.show(&format!("\n{to} runs."));
    Ok(())
}
