//! New commits of an app from a Git server go live by themselves, when its owner wants that.
//!
//! `serve` asks the Git server at every look and builds what is new, once for every commit. It only goes on from a
//! version that works and that nobody went back from: who goes back to an earlier version wants that one, and the next
//! commit may bring the trouble again.

use std::io;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::act;
use crate::build;
use crate::config::Stack;
use crate::git::{Commit, GitError, Source};
use crate::history::{self, Ending, History, HistoryError, Kind};
use crate::job::{self, Jobs, Launch, Origin};
use crate::lock::{self, LockError};
use crate::machine::Machine;
use crate::report::{Finding, Outcome};
use crate::restore_points;
use crate::time::utc;
use crate::version::Version;

/// The name of what `status` and the alerts say about it.
pub(crate) const LABEL: &str = "new commits";
/// The file with the choice, beside the history of the app.
const CHOICE: &str = "follow.json";

/// Why it is not known or cannot be set.
#[derive(Debug, Error)]
pub enum FollowError {
    /// The code comes from a folder or a zip file.
    #[error("this app has no Git server. Give the address of its code first: `orcargo build <app> --git <address>`")]
    NoServer,
    /// The address cannot be read.
    #[error(transparent)]
    Git(#[from] GitError),
    /// What ran is not known.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// The folder of the app cannot be used.
    #[error(transparent)]
    Lock(#[from] LockError),
    /// The choice cannot be read or written.
    #[error("cannot use the choice about new commits: {0}")]
    Choice(#[from] io::Error),
}

/// What an owner chose. Without a file nothing goes live by itself.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Choice {
    on: bool,
    /// When. Going back to an earlier version before that does not count any more.
    since: u64,
}

/// Whether new commits go live by themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Following {
    /// Nobody asked for it, or it was switched off.
    Off,
    /// The next one does.
    On,
    /// A person starts the first version.
    NotYet,
    /// A person went back to this version, at this moment.
    Paused(Version, u64),
    /// Something else has to end first.
    Waits(String),
}

impl Following {
    /// The state in one sentence.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Off => "new commits do not go live by themselves".to_owned(),
            Self::On => "each new commit goes live by itself".to_owned(),
            Self::NotYet => {
                "each new commit goes live by itself once a first version runs".to_owned()
            }
            Self::Paused(version, since) => format!(
                "paused since somebody went back to {version}, {}. It goes on after `orcargo follow <app> on`, or when a newer version is \
                 started",
                utc(*since)
            ),
            Self::Waits(why) => format!("no new commit goes live now: {why}"),
        }
    }
}

fn judge(choice: Option<Choice>, history: &History) -> Following {
    let Some(choice) = choice.filter(|choice| choice.on) else {
        return Following::Off;
    };
    if let Some(why) = restore_points::unsettled(history) {
        return Following::Waits(why);
    }
    if let Some(hold) = history.hold() {
        return Following::Waits(hold.sentence());
    }
    let good = || {
        history
            .attempts
            .iter()
            .filter(|attempt| attempt.ending == Some(Ending::Succeeded) && !attempt.by_itself)
    };
    let Some(last) = good().next_back() else {
        return Following::NotYet;
    };
    // The names of the versions are moments, so they have an order.
    let newest = good().map(|attempt| attempt.to.to_string()).max();
    let went_back = last.kind == Kind::Rollback && last.to.to_string() < last.from.to_string();
    let older = newest.is_some_and(|newest| last.to.to_string() < newest);
    if (went_back || older) && last.started >= choice.since {
        return Following::Paused(last.to.clone(), last.started);
    }
    Following::On
}

/// Whether new commits of this app go live by themselves now. The Git server is not asked.
///
/// # Errors
/// When that cannot be read. Nothing goes live then.
pub fn state(stack: &Stack, machine: &dyn Machine) -> Result<Following, FollowError> {
    let path = history::folder(stack).join(CHOICE);
    let choice = match machine.read(&path) {
        Ok(text) => Some(serde_json::from_str(&text).map_err(io::Error::from)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Following::Off),
        Err(error) => return Err(error.into()),
    };
    Ok(judge(choice, &History::read(stack, machine)?))
}

/// Lets new commits go live by themselves from now on, or not any more.
///
/// # Errors
/// When the app has no Git server, or the choice cannot be written.
pub fn set(stack: &Stack, machine: &dyn Machine, on: bool) -> Result<(), FollowError> {
    if on && Source::of(stack, machine)?.is_none() {
        return Err(FollowError::NoServer);
    }
    lock::make_folder(stack)?;
    let path = history::folder(stack).join(CHOICE);
    let choice = Choice {
        on,
        since: machine.now(),
    };
    let text = serde_json::to_string(&choice).map_err(io::Error::from)? + "\n";
    if machine.exists(&path) {
        machine.replace(&path, &text)?;
    } else {
        machine.create_private(&path, &text)?;
    }
    Ok(())
}

/// What one look at the Git server gave.
#[derive(Debug, Default)]
pub struct Seen {
    /// What was begun, for the log.
    pub begun: Option<String>,
    /// How it stands; nothing when new commits do not go live by themselves.
    pub finding: Option<Finding>,
}

impl From<Finding> for Seen {
    fn from(finding: Finding) -> Self {
        Self {
            begun: None,
            finding: Some(finding),
        }
    }
}

fn finding(outcome: Outcome, detail: impl Into<String>) -> Finding {
    Finding::new(LABEL, outcome, detail.into())
}

/// Asks the Git server of an app for its newest commit, and begins to build it when it is new.
pub fn look(stack: &Stack, machine: &dyn Machine, launch: &Launch) -> Seen {
    look_with(stack, machine, launch, |source| {
        if source.github.is_some() {
            Err(crate::github::Error::Connection.to_string())
        } else {
            Ok(())
        }
    })
}

pub(crate) fn look_with(
    stack: &Stack,
    machine: &dyn Machine,
    launch: &Launch,
    renew: impl FnOnce(&Source) -> Result<(), String>,
) -> Seen {
    match state(stack, machine) {
        Ok(Following::Off) => return Seen::default(),
        Ok(Following::On) => {}
        // Told by the last update or restore already, and a problem from before is not over by it.
        Ok(waits @ Following::Waits(_)) => {
            return finding(Outcome::Unknown, waits.sentence()).into();
        }
        Ok(quiet) => return finding(Outcome::Ok, quiet.sentence()).into(),
        Err(error) => return finding(Outcome::Fail, error.to_string()).into(),
    }
    // The containers of an app that is being removed are gone or going.
    if act::removal_started(stack, machine) {
        return Seen::default();
    }
    newest(stack, machine, launch, renew).unwrap_or_else(|error| match error {
        // Somebody fetches, or gives another address, at this moment.
        FollowError::Git(GitError::Lock(LockError::Busy(_)) | GitError::Replaced) => {
            finding(Outcome::Unknown, "the Git server is asked at the next look").into()
        }
        error => finding(Outcome::Fail, error.to_string()).into(),
    })
}

fn newest(
    stack: &Stack,
    machine: &dyn Machine,
    launch: &Launch,
    renew: impl FnOnce(&Source) -> Result<(), String>,
) -> Result<Seen, FollowError> {
    let source = Source::of(stack, machine)?.ok_or(FollowError::NoServer)?;
    if let Err(sentence) = renew(&source) {
        return Ok(finding(Outcome::Fail, sentence).into());
    }
    let newest = source.newest(stack, machine)?;
    if Commit::last(stack, machine)?.as_ref() == Some(&newest) {
        return Ok(built(stack, &newest)?.into());
    }
    let now = machine.now();
    let version = build::version_at(now)
        .ok_or_else(|| io::Error::other("the clock of this machine gives no usable time"))?;
    // Noted before it is built, so that a commit that does not work is tried once and not every minute.
    let note = || {
        newest
            .note(stack, machine)
            .map_err(|error| io::Error::other(error.to_string()))
    };
    let begun = job::build_of_commit(stack, machine, launch, &version, note)?;
    Ok(Seen {
        begun: begun.then(|| format!("commit {} is built as version {version}", newest.short())),
        finding: Some(finding(
            Outcome::Unknown,
            format!("commit {} is about to go live", newest.short()),
        )),
    })
}

/// What went wrong with the last commit that came by itself, as `status` says it; nothing when it is live or on its way.
pub(crate) fn failed(stack: &Stack, machine: &dyn Machine) -> Result<Option<Finding>, FollowError> {
    let Some(last) = Commit::last(stack, machine)? else {
        return Ok(None);
    };
    Ok(Some(built(stack, &last)?).filter(|found| found.outcome == Outcome::Fail))
}

/// How the last build went, when it was of a commit that came by itself. A person sees how their own ends.
fn built(stack: &Stack, newest: &Commit) -> io::Result<Finding> {
    let last = Jobs::of(stack).recent(1, job::Job::is_build)?.pop();
    let last = last.filter(|last| last.followed.origin == Some(Origin::Commit));
    let commit = newest.short();
    Ok(match last {
        Some(last) if last.running => {
            finding(Outcome::Unknown, format!("commit {commit} is being built"))
        }
        Some(job::Job {
            problem: Some(problem),
            ..
        }) => finding(
            Outcome::Fail,
            format!(
                "commit {commit} did not go live: {}. The next commit is tried by itself",
                // What follows is about the commands of a person at a terminal.
                problem
                    .as_str()
                    .split("\n\n")
                    .next()
                    .unwrap_or_default()
                    .trim_end_matches('.')
                    .replace("what is above", "its output on the page of the app")
            ),
        ),
        _ => finding(
            Outcome::Ok,
            format!("nothing is newer than commit {commit}"),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asker::Asker;
    use crate::copies::tests::Host;
    use crate::git::Access;
    use crate::job::Order;
    use crate::update::Person;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    const ONE: &str = "1111111111111111111111111111111111111111";
    const TWO: &str = "2222222222222222222222222222222222222222";
    const OLD: &str = "20270115-080000";
    const NEW: &str = "20270116-080000";
    const NEXT: &str = "20270117-080000";

    /// A change that began at this moment and ended a second later.
    fn change(time: u64, kind: &str, from: &str, to: &str, ending: &str, more: &str) -> String {
        format!(
            "{{\"event\":\"started\",\"time\":{time},\"kind\":\"{kind}\",\"from\":\"{from}\",\"to\":\"{to}\",\"first\":{time},\"before\":null{more}}}\n\
             {{\"event\":\"finished\",\"time\":{},\"ending\":\"{ending}\",\"message\":\"\"}}\n",
            time + 1
        )
    }

    fn installed() -> String {
        change(10, "install", OLD, OLD, "succeeded", "")
            + &change(20, "update", OLD, NEW, "succeeded", "")
    }

    fn judged(history: &str, since: u64) -> Following {
        let choice = Choice { on: true, since };
        judge(Some(choice), &History::parse(history))
    }

    #[test]
    fn going_back_pauses_it_until_a_person_goes_on() {
        assert_eq!(judge(None, &History::default()), Following::Off);
        assert_eq!(judged("", 0), Following::NotYet);
        assert_eq!(judged(&installed(), 0), Following::On);

        let back = installed() + &change(30, "rollback", NEW, OLD, "succeeded", "");
        let paused = Following::Paused(OLD.parse().unwrap(), 30);
        assert_eq!(judged(&back, 0), paused);
        // Switched on again afterwards.
        assert_eq!(judged(&back, 31), Following::On);
        // A version that did not work changes nothing about the choice.
        let failed = change(40, "update", OLD, NEXT, "failed", "")
            + &change(
                41,
                "rollback",
                NEXT,
                OLD,
                "succeeded",
                ",\"by_itself\":true",
            );
        assert_eq!(judged(&(back.clone() + &failed), 0), paused);
        assert_eq!(judged(&(back.clone() + &failed), 31), Following::On);
        let newer = back.clone() + &change(40, "update", OLD, NEXT, "succeeded", "");
        assert_eq!(judged(&newer, 0), Following::On);
        // Forward again, to the version that was left.
        let forward = back + &change(40, "rollback", OLD, NEW, "succeeded", "");
        assert_eq!(judged(&forward, 0), Following::On);
    }

    #[test]
    fn a_version_that_failed_by_itself_is_no_choice_of_a_person() {
        let failed = installed() + &change(30, "update", NEW, NEXT, "failed", "");
        let by_itself = failed.clone()
            + &change(
                31,
                "rollback",
                NEXT,
                NEW,
                "succeeded",
                ",\"by_itself\":true",
            );
        assert_eq!(judged(&by_itself, 0), Following::On);
        let by_person = failed.clone() + &change(90, "rollback", NEXT, NEW, "succeeded", "");
        assert!(matches!(judged(&by_person, 0), Following::Paused(..)));
        assert!(matches!(judged(&failed, 0), Following::Waits(_)));
        let restored = installed() + &change(30, "update", NEW, NEXT, "restored", "");
        assert_eq!(judged(&restored, 0), Following::On);
    }

    struct World {
        folder: PathBuf,
        host: Host,
        stack: Stack,
        orders: Arc<Mutex<Vec<String>>>,
    }

    impl World {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("orcargo-follow-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let file = folder.join("orcargo.yaml");
            let text = "version: 1\nname: blog\nenvironments:\n  default:\n    compose_file: compose.yaml\n";
            std::fs::write(&file, text).unwrap();
            let host = Host::new(folder.clone());
            host.clock.set(1_800_000_000);
            let stack = crate::config::load(&file, None).unwrap();
            Self {
                folder,
                host,
                stack,
                orders: Arc::default(),
            }
        }

        fn with_server(self) -> Self {
            let address = "https://git.example.com/app.git".parse().unwrap();
            Source::keep(&self.stack, &self.host, address, None, &Access::Open).unwrap();
            set(&self.stack, &self.host, true).unwrap();
            self
        }

        fn ran(&self, history: &str) {
            let file = history::folder(&self.stack).join("history.jsonl");
            std::fs::write(file, history).unwrap();
        }

        /// Looks once while this commit is the newest. Every build ends at once with this problem.
        fn look(&self, commit: &str, problem: Option<&'static str>) -> (Option<String>, Finding) {
            *self.host.answer.borrow_mut() = Ok(format!("{commit}\tHEAD\n"));
            let orders = self.orders.clone();
            let launch: Launch = Box::new(move |_, _, order, file| {
                orders.lock().unwrap().push(order.to_owned());
                // Unlocked, as closing the file leaves it held while another test starts a program.
                problem.map_or_else(|| file.unlock(), |problem| job::fail(&file, 1, problem))
            });
            let seen = look(&self.stack, &self.host, &launch);
            (seen.begun, seen.finding.unwrap())
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.folder).unwrap();
        }
    }

    #[test]
    fn a_failed_renewal_does_not_ask_git_or_mark_a_commit() {
        let world = World::new("failed-renewal");
        let selection = serde_json::from_str(r#"{"connection":1,"repository":123}"#).unwrap();
        Source::keep_github(
            &world.stack,
            &world.host,
            "https://github.com/team/blog.git".parse().unwrap(),
            None,
            selection,
            &crate::secret::Secret::from(b"invented-token".to_vec()),
        )
        .unwrap();
        set(&world.stack, &world.host, true).unwrap();
        world.ran(&installed());
        let launch: Launch = Box::new(|_, _, _, _| unreachable!("renewal failed"));
        let sentence = crate::github::Error::Repository.to_string();
        let seen = look_with(&world.stack, &world.host, &launch, |source| {
            assert_eq!(source.github, Some(selection));
            Err(sentence.clone())
        });
        assert_eq!(seen.finding.unwrap().detail.as_str(), sentence);
        assert!(seen.begun.is_none() && world.host.ran.borrow().is_empty());
        assert!(Commit::last(&world.stack, &world.host).unwrap().is_none());
    }

    #[test]
    fn a_commit_is_tried_once_and_the_next_one_again() {
        let world = World::new("once").with_server();
        world.ran(&installed());
        let bad = Some("the build failed\n\nTry again");
        let (begun, about) = world.look(ONE, bad);
        let begun = begun.unwrap();
        assert!(begun.starts_with("commit 1111111 is built as version 20270115-"));
        assert_eq!(about.outcome, Outcome::Unknown);
        for _ in 0..3 {
            let (begun, about) = world.look(ONE, bad);
            assert_eq!((begun, about.outcome), (None, Outcome::Fail));
            assert_eq!(
                about.detail.as_str(),
                "commit 1111111 did not go live: the build failed. The next commit is tried by itself"
            );
        }
        let told = failed(&world.stack, &world.host).unwrap().unwrap();
        assert!(told.detail.as_str().contains("commit 1111111 did not"));
        assert!(world.look(TWO, None).0.is_some());
        // Its program ended without a word, which is told too.
        assert!(failed(&world.stack, &world.host).unwrap().is_some());
        let orders = world.orders.lock().unwrap();
        assert_eq!(orders.len(), 2);
        let order: Order = serde_json::from_str(&orders[0]).unwrap();
        assert!(order.is_build() && orders[0].contains("\"git\":true"));
        let job = Jobs::of(&world.stack).read(1).unwrap();
        assert_eq!(job.by, Some(Asker::Commit));
    }

    #[test]
    fn nothing_is_asked_before_a_first_version_or_after_going_back() {
        let world = World::new("quiet").with_server();
        let (begun, about) = world.look(ONE, None);
        assert_eq!((begun, about.outcome), (None, Outcome::Ok));
        world.ran(&(installed() + &change(1_800_000_001, "rollback", NEW, OLD, "succeeded", "")));
        let (begun, about) = world.look(ONE, None);
        assert_eq!((begun, about.outcome), (None, Outcome::Ok));
        assert!(about.detail.as_str().contains("went back"));
        assert!(world.host.ran.borrow().is_empty());

        world.host.clock.set(1_800_000_100);
        set(&world.stack, &world.host, true).unwrap();
        assert!(world.look(ONE, None).0.is_some());
        set(&world.stack, &world.host, false).unwrap();
        let launch: Launch = Box::new(|_, _, _, _| unreachable!("it is off"));
        assert!(look(&world.stack, &world.host, &launch).finding.is_none());
    }

    #[test]
    fn another_change_goes_first_and_the_commit_is_not_forgotten() {
        let world = World::new("busy").with_server();
        world.ran(&installed());
        let jobs = Jobs::of(&world.stack);
        let (_, held) = jobs.begin("Back up", 1, None, Origin::Panel).unwrap();
        assert_eq!(world.look(ONE, None).0, None);
        // Closing the file is not enough: a program that another test starts at this moment has it open too.
        held.unlock().unwrap();
        assert!(world.look(ONE, None).0.is_some());
    }

    #[test]
    fn it_needs_a_git_server_and_says_when_that_does_not_answer() {
        let world = World::new("server");
        let result = set(&world.stack, &world.host, true);
        assert!(matches!(result, Err(FollowError::NoServer)));
        assert_eq!(state(&world.stack, &world.host).unwrap(), Following::Off);
        let world = world.with_server();
        world.ran(&installed());
        *world.host.answer.borrow_mut() = Err("fatal: unable to access it".to_owned());
        let launch: Launch = Box::new(|_, _, _, _| unreachable!("no commit is known"));
        let about = look(&world.stack, &world.host, &launch).finding.unwrap();
        assert_eq!(about.outcome, Outcome::Fail);
        assert!(about.detail.as_str().contains("unable to access it"));
        // A choice that cannot be read starts nothing.
        std::fs::write(history::folder(&world.stack).join(CHOICE), "{").unwrap();
        let about = look(&world.stack, &world.host, &launch).finding.unwrap();
        assert_eq!(about.outcome, Outcome::Fail);
    }

    struct Nobody(RefCell<Vec<String>>);

    impl Person for Nobody {
        fn show(&mut self, line: &str) {
            self.0.borrow_mut().push(line.to_owned());
        }
        fn agrees(&mut self, question: &str) -> bool {
            unreachable!("nobody can answer {question}")
        }
        fn asker(&self) -> Option<Asker> {
            Some(Asker::Commit)
        }
    }

    #[test]
    fn what_a_person_chose_during_the_build_counts() {
        let world = World::new("during").with_server();
        world.ran(&installed());
        let start = || {
            let mut nobody = Nobody(RefCell::default());
            let version = NEXT.parse().unwrap();
            job::start_built(&world.stack, &world.host, &mut nobody, &version).unwrap_err()
        };
        // It goes on to the update, which this stack does not have.
        assert!(!start().contains("not started"), "{}", start());
        world.ran(&(installed() + &change(1_800_000_001, "rollback", NEW, OLD, "succeeded", "")));
        assert!(start().contains("was built and not started: paused"));
        set(&world.stack, &world.host, false).unwrap();
        assert!(start().contains("was built and not started: new commits do not"));
    }
}
