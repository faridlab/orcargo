//! `orcargo watch`: looks at the stack again and again, and tells when a problem starts and ends.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::act;
use crate::alert_webhook::NotSent;
use crate::changes::{self, Told};
use crate::compose;
use crate::config::Stack;
use crate::destinations::{DestinationError, Destinations};
use crate::follow;
use crate::gateway;
use crate::history;
use crate::job::Jobs;
use crate::lock;
use crate::log_watch::{self, LogError, LogWatch};
use crate::machine::Machine;
use crate::mail::{Mail, MailNotSent};
use crate::notice::{self, dated, AskedBy, ChangeKind, Ended, Notice, LATE};
use crate::probe;
use crate::report::{Finding, Outcome, Service};
use crate::schedule::{self, State, Times};
use crate::settings::Settings;
use crate::status;
use crate::telegram::SendError;
use crate::text::ProgramText;
use crate::time::utc;
use crate::units::Length;
use crate::why;

/// A problem is told, and is over, when this many looks in a row agree. One bad minute is no news.
const SURE: u32 = 2;
/// Backups and certificates change slowly and can cost a request elsewhere, so a good answer is kept
/// this long.
const KEEP_GOOD: u64 = 15 * 60;
/// A service that Docker restarted this often in this time is broken, also when it runs right now.
const RESTARTS: usize = 3;
const RESTART_TIME: u64 = 15 * 60;
/// Telegram takes 4,096 characters.
const LONGEST_MESSAGE: usize = 3_500;
/// The most lines that wait while nothing can be sent.
const MOST_WAITING: usize = 100;
/// How many webhook requests or emails one look sends to a destination.
const DELIVERIES: usize = 5;
/// The time between two looks at a stack whose settings file does not say it: an app made in the
/// panel. The same as the settings file gives when it leaves the time out.
pub const EVERY: Duration = Duration::from_secs(60);

/// Why watching cannot start.
#[derive(Debug, Error)]
pub enum WatchError {
    /// The settings file does not say how to watch.
    #[error("`{0}` has no `watch` part in the settings file")]
    NotSet(String),
    /// The env file cannot be read.
    #[error("{0}")]
    EnvFile(String),
    /// An alert destination cannot be used.
    #[error(transparent)]
    Destination(#[from] DestinationError),
    /// The log alert configuration, delivery or state could not be used.
    #[error("{0}")]
    Log(String),
    /// The Telegram test could not be sent.
    #[error(transparent)]
    Send(#[from] SendError),
}

impl From<LogError> for WatchError {
    fn from(error: LogError) -> Self {
        Self::Log(error.to_string())
    }
}

/// One problem that is there now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Problem {
    /// When it was first seen.
    since: u64,
    /// How many looks in a row saw it, up to `SURE`.
    seen: u32,
    /// How many looks in a row did not see it any more.
    gone: u32,
    /// What the last look that saw it said.
    #[serde(default)]
    detail: ProgramText,
    /// Whether it was told before, while `seen` counts anew for what came after.
    #[serde(default)]
    told: bool,
    #[serde(default)]
    unseen: bool,
}

impl Problem {
    /// Whether somebody was told of it, so that they also hear when it is over.
    fn is_told(&self) -> bool {
        self.told || self.seen >= SURE
    }
}

/// How often Docker restarted a container.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Restarts {
    count: u64,
    /// The moments a restart was seen, the last few only.
    times: Vec<u64>,
}

/// A line that must still be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Line {
    time: u64,
    text: String,
    #[serde(default)]
    notice: Option<Notice>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default = "chat_pending")]
    chat: bool,
    #[serde(default)]
    webhook: bool,
    #[serde(default)]
    email: bool,
}

fn chat_pending() -> bool {
    true
}

impl Line {
    fn id(&self, notice: &Notice, stack: &str, environment: &str) -> Cow<'_, str> {
        self.id.as_deref().map_or_else(
            || Cow::Owned(notice.id(stack, environment, self.time)),
            Cow::Borrowed,
        )
    }

    fn pending(&self) -> bool {
        self.chat || self.webhook || self.email
    }
}

/// What is remembered between two looks, also when the program stops in between.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    problems: BTreeMap<String, Problem>,
    restarts: BTreeMap<String, Restarts>,
    waiting: Vec<Line>,
    changes: Option<Told>,
    /// When the last whole look was; 0 before the first one.
    looked: u64,
    /// The times of the backups that are made by themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    schedule: Option<Followed>,
}

/// The schedule of backups that is followed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Followed {
    times: Times,
    /// When these times were first seen.
    since: u64,
    /// The last moment whose backup was started, so each is started once.
    #[serde(default)]
    started: u64,
}

/// Starts a backup as a program of its own. The answer is whether it was started: not while another change of
/// the stack runs.
pub type StartBackup<'a> = &'a dyn Fn() -> std::io::Result<bool>;
/// Asks the Git server of an app for a new commit, and begins to build it.
pub type FollowCommits<'a> = &'a dyn Fn() -> follow::Seen;

/// How often a stack is looked at.
fn every(stack: &Stack) -> Duration {
    stack
        .settings
        .watch
        .as_ref()
        .map_or(EVERY, |watch| watch.every.0)
}

/// Whether an app is being built that never ran: nothing of it can be there yet. What cannot be read is no reason to
/// be silent.
pub(crate) fn first_build(stack: &Stack, machine: &dyn Machine) -> bool {
    let jobs = Jobs::of(stack);
    let builds = jobs
        .last()
        .and_then(|number| jobs.read(number))
        .is_ok_and(|last| last.running && last.is_build());
    builds
        && history::History::read(stack, machine).is_ok_and(|history| history.attempts.is_empty())
}

/// What `status` says about the backups that are made by themselves; nothing when there are none.
pub(crate) fn schedule(stack: &Stack, machine: &dyn Machine) -> Option<Finding> {
    let wrong = |outcome, why: &str| Some(Finding::new(schedule::LABEL, outcome, why));
    let times = match schedule::times(stack, machine) {
        Ok(times) => times?,
        Err(why) => return wrong(Outcome::Fail, why),
    };
    // What cannot be read is told by the last update.
    let Ok(history) = history::History::read(stack, machine) else {
        return wrong(Outcome::Unknown, "the history cannot be read");
    };
    let (memory, now) = (remembered(stack, machine), machine.now());
    let quiet = LATE.max(every(stack).as_secs().saturating_mul(3));
    let busy = machine.locked(&lock::change_file(stack));
    if !busy && now.saturating_sub(memory.looked) > quiet {
        return wrong(
            Outcome::Fail,
            "nothing makes these backups now: `orcargo serve` or `orcargo watch` must run",
        );
    }
    let since = match &memory.schedule {
        Some(followed) if followed.times == times => followed.since,
        _ => {
            return wrong(
                Outcome::Warn,
                "these times are not followed yet: `orcargo serve` takes them within a minute, `orcargo watch` when it starts again",
            )
        }
    };
    Some(schedule::state(&times, since, every(stack), &history, now).finding(&times, now))
}

/// What `status` says about new commits that go live by themselves; nothing when they do not. The Git server is not
/// asked.
pub(crate) fn commits(stack: &Stack, machine: &dyn Machine) -> Option<Finding> {
    let told = |outcome, why: String| Some(Finding::new(follow::LABEL, outcome, why));
    match follow::state(stack, machine) {
        Ok(follow::Following::Off) => None,
        Ok(state) => {
            let looked = remembered(stack, machine).looked;
            let quiet = LATE.max(every(stack).as_secs().saturating_mul(3));
            let busy = machine.locked(&lock::change_file(stack));
            if !busy && machine.now().saturating_sub(looked) > quiet {
                return told(
                    Outcome::Warn,
                    "nothing asks the Git server now: `orcargo serve` must run".to_owned(),
                );
            }
            let failed = match state {
                follow::Following::On => follow::failed(stack, machine),
                _ => Ok(None),
            };
            match failed {
                Ok(Some(failed)) => Some(failed),
                Ok(None) => told(Outcome::Ok, state.sentence()),
                Err(error) => told(Outcome::Fail, error.to_string()),
            }
        }
        Err(error) => told(Outcome::Fail, error.to_string()),
    }
}

/// What the alerts of a stack see now.
#[derive(Debug, Default, Serialize)]
pub struct Alerts {
    /// When the last look was; absent before the first one.
    pub looked: Option<u64>,
    /// How many messages wait to be sent.
    pub waiting: usize,
    /// The problems that two looks in a row saw, so an alert was made for them.
    pub problems: Vec<Open>,
}

/// One problem that is there now.
#[derive(Debug, Serialize)]
pub struct Open {
    /// What is wrong: a service, or something such as the disk.
    pub label: String,
    /// When it was first seen.
    pub since: u64,
    /// What the last look that saw it said.
    pub detail: ProgramText,
}

/// What the program that watches this stack last wrote down. It changes nothing.
#[must_use]
pub fn alerts(stack: &Stack, machine: &dyn Machine) -> Alerts {
    let memory = remembered(stack, machine);
    Alerts {
        looked: (memory.looked > 0).then_some(memory.looked),
        waiting: memory.waiting.len().saturating_add(
            stack
                .settings
                .watch
                .as_ref()
                .and_then(|watch| watch.logs.as_ref())
                .map_or(0, |_| log_watch::waiting(stack, machine)),
        ),
        problems: memory
            .problems
            .into_iter()
            .filter(|(_, problem)| problem.is_told() && !problem.unseen)
            .map(|(label, problem)| Open {
                label,
                since: problem.since,
                detail: problem.detail,
            })
            .collect(),
    }
}

/// The file that the one program that watches this stack holds.
#[must_use]
pub fn lock_file(stack: &Stack) -> PathBuf {
    history::folder(stack).join("watch.lock")
}

/// Without a file, or with one that a crash left broken, watching starts afresh. At worst a problem
/// is told a second time.
fn remembered(stack: &Stack, machine: &dyn Machine) -> Memory {
    machine
        .read(&file(stack))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// How one thing looks now.
#[derive(Debug, PartialEq, Eq)]
enum Look {
    Bad(String),
    Good(String),
    /// Neither: what was known before stays.
    Between,
}

fn look_of(finding: &Finding) -> Look {
    let detail = finding.detail.clone().into_string();
    match finding.outcome {
        Outcome::Fail | Outcome::Warn => Look::Bad(detail),
        Outcome::Ok => Look::Good(detail),
        // What cannot be looked at is no news: it neither opens nor ends a problem.
        Outcome::Unknown => Look::Between,
    }
}

#[derive(Debug, Error)]
enum TestFailure {
    #[error(transparent)]
    Chat(SendError),
    #[error(transparent)]
    Webhook(NotSent),
    #[error(transparent)]
    Email(MailNotSent),
    #[error(transparent)]
    Log(LogError),
}

/// The outcome of a test message to one destination.
#[derive(Debug)]
pub struct TestDelivery(&'static str, Result<(), TestFailure>);

impl TestDelivery {
    /// Whether the test message arrived.
    #[must_use]
    pub fn sent(&self) -> bool {
        self.1.is_ok()
    }
}

impl std::fmt::Display for TestDelivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.1 {
            Ok(()) => write!(f, "{}: sent", self.0),
            Err(error) => write!(f, "{}: not sent: {error}", self.0),
        }
    }
}

/// Watches one stack.
pub struct Watcher<'a> {
    stack: &'a Stack,
    machine: &'a dyn Machine,
    to: Destinations,
    logs: Option<LogWatch<'a>>,
    memory: Memory,
    /// The last slow answers, and when they were given.
    slow: Option<(u64, Vec<Finding>)>,
    /// The data folder, for the certificates of the addresses.
    data: Option<PathBuf>,
    /// How a backup is started, by a program that may start one.
    start: Option<StartBackup<'a>>,
    /// How new commits are looked for, by a program that may build them.
    follow: Option<FollowCommits<'a>>,
    /// What the last look at the Git server gave.
    commits: Option<Finding>,
}

impl<'a> Watcher<'a> {
    /// Reads the settings and what was known before.
    ///
    /// # Errors
    /// When the settings to watch are not complete.
    pub fn new(stack: &'a Stack, machine: &'a dyn Machine) -> Result<Self, WatchError> {
        let config = stack
            .settings
            .watch
            .as_ref()
            .ok_or_else(|| WatchError::NotSet(stack.environment.clone()))?;
        let settings = probe::settings(stack, machine).map_err(WatchError::EnvFile)?;
        let logs = config
            .logs
            .as_ref()
            .map(|logs| LogWatch::new(stack, machine, logs, &settings))
            .transpose()?;
        let to = Destinations::of_stack(config, settings)?;
        let memory = remembered(stack, machine);
        Ok(Self {
            stack,
            machine,
            to,
            logs,
            memory,
            slow: None,
            data: None,
            start: None,
            follow: None,
            commits: None,
        })
    }

    /// Watches a stack whose settings file has no `watch` part: an app made in the panel. Nobody
    /// is told until [`Watcher::tell_through`] sets destinations.
    #[must_use]
    pub fn of_app(stack: &'a Stack, machine: &'a dyn Machine) -> Self {
        Self {
            stack,
            machine,
            to: Destinations::default(),
            logs: None,
            memory: remembered(stack, machine),
            slow: None,
            data: None,
            start: None,
            follow: None,
            commits: None,
        }
    }

    /// From now on these destinations are told.
    pub fn tell_through(&mut self, to: Destinations) {
        self.to = to;
    }

    /// Also looks at the certificates of the addresses that the gateway of this data folder serves.
    #[must_use]
    pub fn names_in(mut self, data: PathBuf) -> Self {
        self.data = Some(data);
        self
    }

    /// Also starts the backups that are due by the schedule, with this.
    #[must_use]
    pub fn backing_up(mut self, start: StartBackup<'a>) -> Self {
        self.start = Some(start);
        self
    }

    /// Also builds new commits, with this.
    #[must_use]
    pub fn following(mut self, follow: FollowCommits<'a>) -> Self {
        self.follow = Some(follow);
        // Nothing is known before the first look, which ends no problem from before.
        self.commits = Some(Finding::new(follow::LABEL, Outcome::Unknown, ""));
        self
    }

    /// Sends a message to see whether it arrives.
    ///
    /// # Errors
    /// Why it did not.
    pub fn test(&self) -> Result<Vec<TestDelivery>, WatchError> {
        let log_webhook = self
            .stack
            .settings
            .watch
            .as_ref()
            .and_then(|watch| watch.logs.as_ref())
            .is_some_and(|logs| logs.webhook.is_some());
        if !self.to.any() && !log_webhook {
            return Err(SendError::NoChat.into());
        }
        let mut results = Vec::new();
        let notice = Notice::Test;
        let time = self.machine.now();
        let stack = &self.stack.name;
        let environment = &self.stack.environment;
        let title = self.title();
        if let Some(chat) = &self.to.chat {
            let result = chat.send(self.machine, &format!("{title}\n{}", notice.line(None)));
            results.push(TestDelivery("chat", result.map_err(TestFailure::Chat)));
        }
        let id = notice.new_id(stack, environment, time);
        if let Some(receiver) = &self.to.webhook {
            let result = receiver.send(
                self.machine,
                &id,
                &notice.body(stack, environment, time, &id).to_string(),
            );
            results.push(TestDelivery(
                "webhook",
                result.map_err(TestFailure::Webhook),
            ));
        }
        if let Some(post) = &self.to.mail {
            let result = post.send(
                self.machine,
                &Mail {
                    title: &title,
                    lines: &[notice.plain()],
                    time,
                    id: &id,
                },
            );
            results.push(TestDelivery("email", result.map_err(TestFailure::Email)));
        }
        if let Some(logs) = self.logs.as_ref().filter(|_| log_webhook) {
            results.push(TestDelivery(
                "log webhook",
                logs.test(self.stack, self.machine)
                    .map_err(TestFailure::Log),
            ));
        }
        Ok(results)
    }

    /// Looks once, and sends what is new. The answer is what to write in the log.
    pub fn look(&mut self) -> Vec<String> {
        let before = self.memory.clone();
        let mut log = Vec::new();
        let changes = self
            .stack
            .settings
            .watch
            .as_ref()
            .is_none_or(|watch| watch.changes);
        if changes && before.changes.is_none() {
            self.begin_endings(&mut log);
        }
        if self.is_being_changed() {
            self.save(&before, &mut log);
            return log;
        }
        let now = self.machine.now();
        let (mut looks, complete) = self.looks(now);
        let (due, look) = self.schedule(now);
        looks.extend(look.map(|look| (schedule::LABEL.to_owned(), look)));
        looks.extend(
            self.commits
                .iter()
                .map(|finding| (finding.label.clone(), look_of(finding))),
        );
        if changes && before.changes.is_some() && self.find_endings(now, &mut log) {
            // A cached look at commits may describe the version before this change.
            looks.insert(follow::LABEL.to_owned(), Look::Between);
        }
        self.compare(looks, complete, now, &mut log);
        self.memory.looked = now;
        self.send(&before, now, &mut log);
        if let Some(logs) = &mut self.logs {
            logs.look(self.stack, self.machine, self.to.chat.as_ref(), &mut log);
        }
        // Last, so that everything above saw the stack before a backup may stop it.
        if let Some(moment) = due {
            self.back_up(moment, &mut log);
        } else {
            self.follow_commits(&mut log);
        }
        log
    }

    /// Asks the Git server between two looks, because somebody said that there is something new. What is being changed
    /// is left alone; the next look asks again.
    pub(crate) fn look_for_commits(&mut self) -> Vec<String> {
        let mut log = Vec::new();
        if !self.is_being_changed() {
            self.follow_commits(&mut log);
        }
        log
    }

    /// During an update the application is stopped on purpose, and somebody is looking.
    fn is_being_changed(&self) -> bool {
        self.machine.locked(&lock::change_file(self.stack)) || first_build(self.stack, self.machine)
    }

    /// What it says is told at the next look, so a Git server that is slow holds up no other alert.
    fn follow_commits(&mut self, log: &mut Vec<String>) {
        let Some(follow) = self.follow else { return };
        let seen = follow();
        self.commits = seen.finding;
        if let Some(begun) = seen.begun {
            log.push(begun);
            self.await_news(follow::LABEL, log);
        }
    }

    /// Takes one finding as everything there is to see: for the panel itself, which has no containers. Without one
    /// a problem that was there is over. The answer is what to write in the log.
    pub(crate) fn look_only_at(&mut self, finding: Option<&Finding>) -> Vec<String> {
        let before = self.memory.clone();
        let mut log = Vec::new();
        let looks = finding.map(|finding| (finding.label.clone(), look_of(finding)));
        let now = self.machine.now();
        self.compare(looks.into_iter().collect(), true, now, &mut log);
        self.send(&before, now, &mut log);
        log
    }

    /// Which moment of the schedule a backup should be started for now, and how the schedule looks. Nothing when
    /// no backup is to be made by itself.
    fn schedule(&mut self, now: u64) -> (Option<u64>, Option<Look>) {
        let times = match schedule::times(self.stack, self.machine) {
            Ok(Some(times)) => times,
            Ok(None) => {
                self.memory.schedule = None;
                return (None, None);
            }
            Err(why) => return (None, Some(Look::Bad(why.to_owned()))),
        };
        // What cannot be read is told by the last update, and nothing is started without it.
        let Ok(history) = history::History::read(self.stack, self.machine) else {
            return (None, Some(Look::Between));
        };
        let every = every(self.stack);
        // Set since the last look, so a time that came in between counts. After a long time without a look
        // nobody knows when it was set.
        let recent = now.saturating_sub(self.memory.looked) <= every.as_secs().saturating_mul(2);
        let since = if recent { self.memory.looked } else { now };
        let known = self.memory.schedule.take();
        let followed = known
            .filter(|known| known.times == times)
            .unwrap_or(Followed {
                times,
                since,
                started: 0,
            });
        let state = schedule::state(&followed.times, followed.since, every, &history, now);
        let due = match state {
            State::Due(moment) if moment != followed.started => Some(moment),
            _ => None,
        };
        let finding = state.finding(&followed.times, now);
        self.memory.schedule = Some(followed);
        // The containers of an app that is being removed are gone or going.
        let due = due.filter(|_| !act::removal_started(self.stack, self.machine));
        (due, Some(look_of(&finding)))
    }

    fn back_up(&mut self, moment: u64, log: &mut Vec<String>) {
        let Some(start) = self.start else { return };
        let result = start();
        let line = match &result {
            // Asked again at the next look.
            Ok(false) => return,
            Ok(true) => format!("backup of {} started", utc(moment)),
            Err(error) => format!("backup of {} not started: {error}", utc(moment)),
        };
        log.push(line);
        let before = self.memory.clone();
        if let Some(followed) = &mut self.memory.schedule {
            followed.started = moment;
        }
        self.save(&before, log);
    }

    fn title(&self) -> String {
        notice::title(&self.stack.name, &self.stack.environment)
    }

    /// How everything looks, and whether the services could be seen at all.
    fn looks(&mut self, now: u64) -> (BTreeMap<String, Look>, bool) {
        let read = probe::settings(self.stack, self.machine).ok();
        let empty = Settings::default();
        let settings = read.as_ref().unwrap_or(&empty);
        let seen = status::quick(self.stack, self.machine);
        let slow = self.slow(settings, now);
        let complete = seen.docker
            && !seen
                .findings
                .iter()
                .any(|finding| finding.label == status::SERVICES);
        // Asked at every look: a gateway that stopped takes every name down.
        let names = gateway::running(self.stack, self.machine, self.data.as_deref());
        let mut looks = BTreeMap::new();
        for finding in seen.findings.iter().chain(&slow).chain(&names) {
            // Status already knows if the running version supplied a health page.
            let app_off = finding.no_check && finding.label == "application";
            if app_off || self.is_off(&finding.label, read.as_ref()) {
                continue;
            }
            looks.insert(finding.label.clone(), look_of(finding));
        }
        if complete {
            self.count_restarts(&seen.services, now);
            for service in &seen.services {
                // Several containers can belong to one service; a bad one counts.
                let look = self.look_at(service);
                let known = looks.get(&service.service);
                if !matches!(known, Some(Look::Bad(_))) || matches!(look, Look::Bad(_)) {
                    looks.insert(service.service.clone(), look);
                }
            }
        }
        (looks, complete)
    }

    /// Whether the settings do not ask for this check. Then it is as one that is not there, which
    /// ends a problem it had.
    fn is_off(&self, label: &str, settings: Option<&Settings>) -> bool {
        let health = &self.stack.settings.health;
        match label {
            "backup" => self.stack.settings.backup.is_none(),
            "certificate" => {
                let https = |address: &str| address.starts_with("https://");
                match &health.certificate {
                    // An env file that cannot be read says nothing about the address.
                    Some(certificate) => settings.is_some_and(|settings| {
                        !https(settings.get(&certificate.address_setting).unwrap_or(""))
                    }),
                    None => !health.url.as_deref().is_some_and(https),
                }
            }
            _ => false,
        }
    }

    fn look_at(&self, service: &Service) -> Look {
        let often = self
            .memory
            .restarts
            .get(&service.container)
            .map_or(0, |restarts| restarts.times.len());
        if often >= RESTARTS {
            let time = Length(Duration::from_secs(RESTART_TIME));
            return self.bad_service(
                service,
                format!("restarted {often} times or more within {time}"),
            );
        }
        let detail = match (service.state.as_str(), service.health.as_str()) {
            ("running", "no check") => "runs; it has no health check".to_owned(),
            (state, "-") => state.to_owned(),
            (state, health) => format!("{state}, {health}"),
        };
        match service.outcome {
            Outcome::Fail if service.since.is_empty() => self.bad_service(service, detail),
            Outcome::Fail => self.bad_service(service, format!("{detail}: {}", service.since)),
            Outcome::Warn => Look::Between,
            Outcome::Ok | Outcome::Unknown => Look::Good(detail),
        }
    }

    fn bad_service(&self, service: &Service, mut detail: String) -> Look {
        detail.push_str("; ");
        detail.push_str(&why::reason_for(self.machine, &service.container));
        Look::Bad(detail)
    }

    fn slow(&mut self, settings: &Settings, now: u64) -> Vec<Finding> {
        if let Some((time, findings)) = &self.slow {
            let good = findings
                .iter()
                .all(|finding| matches!(finding.outcome, Outcome::Ok | Outcome::Unknown));
            if good && now.saturating_sub(*time) < KEEP_GOOD {
                return findings.clone();
            }
        }
        let mut findings = status::slow(self.stack, self.machine, settings);
        findings.extend(gateway::certificates(
            self.stack,
            self.machine,
            self.data.as_deref(),
        ));
        self.slow = Some((now, findings.clone()));
        findings
    }

    fn count_restarts(&mut self, services: &[Service], now: u64) {
        let names: Vec<&str> = services
            .iter()
            .map(|service| service.container.as_str())
            .filter(|name| !name.is_empty())
            .collect();
        let counts = compose::restarts(self.machine, &names);
        let old = std::mem::take(&mut self.memory.restarts);
        for (name, count) in counts {
            let mut restarts = old.get(&name).cloned().unwrap_or(Restarts {
                count,
                times: Vec::new(),
            });
            // A new container starts at zero again; that is not a restart.
            let more = count.saturating_sub(restarts.count);
            restarts.count = count;
            let more = usize::try_from(more).unwrap_or(RESTARTS).min(RESTARTS);
            restarts.times.extend(std::iter::repeat_n(now, more));
            restarts
                .times
                .retain(|time| now.saturating_sub(*time) < RESTART_TIME);
            let extra = restarts.times.len().saturating_sub(RESTARTS);
            restarts.times.drain(..extra);
            self.memory.restarts.insert(name, restarts);
        }
    }

    fn compare(
        &mut self,
        mut looks: BTreeMap<String, Look>,
        complete: bool,
        now: u64,
        log: &mut Vec<String>,
    ) {
        if complete {
            // What is not in the stack any more cannot be a problem.
            let gone: BTreeSet<String> = self.memory.problems.keys().cloned().collect();
            let unread = looks.contains_key(gateway::CERTIFICATES)
                || matches!(looks.get(gateway::RUNNING), Some(Look::Between));
            for name in gone {
                // Without the file of the gateway nobody knows which addresses there are.
                if unread && gateway::of_names(&name) {
                    continue;
                }
                looks
                    .entry(name)
                    .or_insert_with(|| Look::Good("no longer there".to_owned()));
            }
        }
        for (name, look) in looks {
            match look {
                Look::Between => {}
                Look::Bad(detail) => {
                    let problem = self.memory.problems.entry(name.clone()).or_insert(Problem {
                        since: now,
                        seen: 0,
                        gone: 0,
                        detail: ProgramText::default(),
                        told: false,
                        unseen: false,
                    });
                    problem.gone = 0;
                    problem.unseen = false;
                    problem.detail = detail.as_str().into();
                    if problem.seen < SURE {
                        problem.seen += 1;
                        if problem.seen == SURE {
                            let since = problem.since;
                            self.tell(
                                now,
                                Notice::ProblemStarted { label: name, since },
                                Some(&detail),
                                log,
                            );
                        }
                    }
                }
                Look::Good(detail) => {
                    let Some(problem) = self.memory.problems.get_mut(&name) else {
                        continue;
                    };
                    problem.gone += 1;
                    let (since, told) = (problem.since, problem.is_told());
                    if !told {
                        self.memory.problems.remove(&name);
                    } else if problem.gone >= SURE {
                        let unseen = problem.unseen;
                        self.memory.problems.remove(&name);
                        if !unseen {
                            self.tell(
                                now,
                                Notice::ProblemEnded {
                                    label: name,
                                    since,
                                    lasted: now.saturating_sub(since),
                                },
                                Some(&detail),
                                log,
                            );
                        }
                    }
                }
            }
        }
    }

    fn begin_endings(&mut self, log: &mut Vec<String>) {
        let job = Jobs::of(self.stack)
            .before_running()
            .unwrap_or_else(|error| {
                log.push(format!("cannot read jobs for alerts: {error}"));
                0
            });
        if let Some(history) = self.history_for_alerts(log) {
            self.memory.changes = Some(Told {
                history: u64::try_from(history.len()).unwrap_or(u64::MAX),
                job,
            });
        }
    }

    fn history_for_alerts(&self, log: &mut Vec<String>) -> Option<String> {
        match history::written(self.stack, self.machine) {
            Ok(history) => Some(history),
            Err(error) => {
                log.push(format!("cannot read change endings: {error}"));
                None
            }
        }
    }

    fn find_endings(&mut self, now: u64, log: &mut Vec<String>) -> bool {
        let Some(told) = self.memory.changes else {
            return false;
        };
        // A finished build may have written an attempt before ending, so read the history after its job.
        let jobs = Jobs::of(self.stack)
            .after(told.job, 50)
            .unwrap_or_else(|error| {
                log.push(format!("cannot read jobs for alerts: {error}"));
                Vec::new()
            });
        let Some(history) = self.history_for_alerts(log) else {
            return false;
        };
        let (ended, next) = changes::since(&history, &jobs, &told, now);
        self.memory.changes = Some(next);
        let mut commit = false;
        for change in ended {
            commit |= change.asked == Some(AskedBy::Commit);
            self.stand_in_for_problem(&change);
            self.tell(now, Notice::ChangeEnded(change), None, log);
        }
        commit
    }

    fn stand_in_for_problem(&mut self, ended: &Ended) {
        use crate::history::Ending::{Failed, Restored, Succeeded};
        let commit = ended.asked == Some(AskedBy::Commit);
        match (ended.change, ended.ending) {
            (ChangeKind::Update | ChangeKind::Rollback | ChangeKind::Install, ending) => {
                if ending == Failed {
                    self.open_as_told(status::LAST_UPDATE, ended.finished);
                } else {
                    self.memory.problems.remove(status::LAST_UPDATE);
                }
                if ending == Succeeded {
                    self.memory.problems.remove(status::LAST_RESTORE);
                    if commit {
                        self.memory.problems.remove(follow::LABEL);
                    }
                } else if commit {
                    self.open_as_told(follow::LABEL, ended.finished);
                }
            }
            (ChangeKind::Restore, Succeeded) => {
                self.memory.problems.remove(status::LAST_RESTORE);
            }
            (ChangeKind::Restore, Failed | Restored) => {
                self.open_as_told(status::LAST_RESTORE, ended.finished);
            }
            (ChangeKind::Backup, Failed) => {
                self.open_as_told(schedule::LABEL, ended.finished);
            }
            (ChangeKind::Build, Failed) if commit => {
                self.open_as_told(follow::LABEL, ended.finished);
            }
            _ => {}
        }
    }

    fn open_as_told(&mut self, label: &str, since: u64) {
        if let Some(problem) = self.memory.problems.get_mut(label) {
            if problem.is_told() && !problem.unseen {
                problem.gone = 0;
                return;
            }
        }
        self.memory.problems.insert(
            label.to_owned(),
            Problem {
                since,
                seen: SURE,
                gone: 0,
                detail: ProgramText::default(),
                told: true,
                unseen: true,
            },
        );
    }

    /// Something new is tried, so when it fails too that is told, although the problem from before never ended.
    fn await_news(&mut self, label: &str, log: &mut Vec<String>) {
        let before = self.memory.clone();
        if let Some(problem) = self.memory.problems.get_mut(label) {
            problem.told = problem.is_told();
            problem.seen = 0;
        }
        self.save(&before, log);
    }

    fn tell(&mut self, time: u64, notice: Notice, detail: Option<&str>, log: &mut Vec<String>) {
        let text = notice.line(detail);
        let text = if let Notice::ChangeEnded(ended) = &notice {
            dated(&text, ended.finished, time)
        } else {
            text
        };
        if !self.to.any() {
            log.push(format!("nobody is told: {text}"));
            return;
        }
        let line = Line {
            time,
            text,
            id: Some(notice.new_id(&self.stack.name, &self.stack.environment, time)),
            notice: Some(notice),
            chat: self.to.chat.is_some(),
            webhook: self.to.webhook.is_some(),
            email: self.to.mail.is_some(),
        };
        self.memory.waiting.push(line);
        let extra = self.memory.waiting.len().saturating_sub(MOST_WAITING);
        self.memory.waiting.drain(..extra);
    }

    fn send(&mut self, before: &Memory, now: u64, log: &mut Vec<String>) {
        self.memory.waiting.retain_mut(|line| {
            line.chat &= self.to.chat.is_some();
            line.webhook &= self.to.webhook.is_some() && line.notice.is_some();
            line.email &= self.to.mail.is_some() && line.notice.is_some();
            if !line.pending() {
                log.push(format!("nobody is told: {}", line.text));
            }
            line.pending()
        });
        // The cursors and waiting lines go to disk together before any delivery.
        self.save(before, log);
        let before = self.memory.clone();
        self.send_chat(now, log);
        self.send_webhooks(log);
        self.send_mail(log);
        self.memory.waiting.retain(Line::pending);
        self.save(&before, log);
    }

    fn send_chat(&mut self, now: u64, log: &mut Vec<String>) {
        let Some(chat) = &self.to.chat else { return };
        while self.memory.waiting.iter().any(|line| line.chat) {
            let mut text = self.title();
            let mut lines = 0;
            for line in self.memory.waiting.iter().filter(|line| line.chat) {
                let line = dated(&line.text, line.time, now);
                if lines > 0 && text.chars().count() + line.chars().count() > LONGEST_MESSAGE {
                    break;
                }
                text.push('\n');
                text.push_str(&line);
                lines += 1;
            }
            if let Err(error) = chat.send(self.machine, &text) {
                let count = self.memory.waiting.iter().filter(|line| line.chat).count();
                log.push(format!("{count} waiting, not sent: {error}"));
                return;
            }
            for line in self
                .memory
                .waiting
                .iter_mut()
                .filter(|line| line.chat)
                .take(lines)
            {
                line.chat = false;
                log.push(format!("sent: {}", line.text));
            }
        }
    }

    fn send_webhooks(&mut self, log: &mut Vec<String>) {
        let Some(receiver) = &self.to.webhook else {
            return;
        };
        let mut count = self
            .memory
            .waiting
            .iter()
            .filter(|line| line.webhook)
            .count();
        let (stack, environment) = (&self.stack.name, &self.stack.environment);
        for line in self
            .memory
            .waiting
            .iter_mut()
            .filter(|line| line.webhook)
            .take(DELIVERIES)
        {
            let Some(notice) = &line.notice else { continue };
            let id = line.id(notice, stack, environment);
            let body = notice.body(stack, environment, line.time, &id);
            if let Err(error) = receiver.send(self.machine, &id, &body.to_string()) {
                log.push(format!(
                    "{count} waiting for the webhook, not sent: {error}"
                ));
                return;
            }
            count -= 1;
            line.webhook = false;
            log.push(format!(
                "sent to the webhook: {}",
                notice.plain_at(line.time)
            ));
        }
    }

    fn send_mail(&mut self, log: &mut Vec<String>) {
        let Some(post) = &self.to.mail else { return };
        let (stack, environment) = (&self.stack.name, &self.stack.environment);
        let title = self.title();
        for _ in 0..DELIVERIES {
            let Some(start) = self.memory.waiting.iter().position(|line| line.email) else {
                return;
            };
            let Some(first) = self.memory.waiting.get(start) else {
                return;
            };
            let time = first.time;
            let count = self
                .memory
                .waiting
                .iter()
                .skip(start)
                .take_while(|line| line.time == time)
                .count();
            let Some(batch) = self.memory.waiting.get_mut(start..start + count) else {
                return;
            };
            let notices = batch
                .iter()
                .filter(|line| line.email)
                .filter_map(|line| Some((line, line.notice.as_ref()?)));
            let lines: Vec<_> = notices
                .clone()
                .map(|(_, notice)| notice.plain_at(time))
                .collect();
            let id =
                notice::mail_id(notices.map(|(line, notice)| line.id(notice, stack, environment)));
            if let Err(error) = post.send(
                self.machine,
                &Mail {
                    title: &title,
                    lines: &lines,
                    time,
                    id: &id,
                },
            ) {
                let waiting = self.memory.waiting.iter().filter(|line| line.email).count();
                log.push(format!("{waiting} waiting for email, not sent: {error}"));
                return;
            }
            for line in batch {
                line.email = false;
            }
            log.extend(
                lines
                    .into_iter()
                    .map(|line| format!("sent by email: {line}")),
            );
        }
    }

    /// Writes down what is known, when it changed. A full disk must not stop the alert about it, so a
    /// failure only goes to the log.
    fn save(&self, before: &Memory, log: &mut Vec<String>) {
        if self.memory == *before {
            return;
        }
        let path = file(self.stack);
        let result = serde_json::to_string(&self.memory)
            .map_err(std::io::Error::from)
            .and_then(|text| {
                if self.machine.exists(&path) {
                    self.machine.replace(&path, &text)
                } else {
                    self.machine.append(&path, &text)
                }
            });
        if let Err(error) = result {
            log.push(format!("cannot write {}: {error}", path.display()));
        }
    }
}

fn file(stack: &Stack) -> PathBuf {
    history::folder(stack).join("watch.json")
}
