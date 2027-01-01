//! Starting and stopping what a stack already has. Going to another version is the work of `update`.

mod removal;

pub(crate) use removal::Error as RemovalError;
pub(crate) use removal::{before as before_removal, removal_started, remove, removed};

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::compose;
use crate::config::Stack;
use crate::gateway::way;
use crate::history::{History, HistoryError};
use crate::machine::{Held, Machine};
use crate::probe::{self, message_of};
use crate::report::Service;
use crate::settings::Settings;
use crate::update::{Person, PAUSE, STEADY};
use crate::{status, why};

/// What to do. A name is a container of the stack, or a service that has none yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Start one.
    Start {
        /// Which one.
        name: String,
    },
    /// Stop one.
    Stop {
        /// Which one.
        name: String,
    },
    /// Stop one and start it again.
    Restart {
        /// Which one.
        name: String,
    },
    /// Bring everything to what the Compose file says.
    StartAll,
    /// Stop everything. Containers and data stay.
    StopAll,
}

/// Why it was not done.
#[derive(Debug, Error)]
pub enum ActError {
    /// An app was removed or the removal is in progress.
    #[error("this app has entered removal")]
    Removing,
    /// Which container has the data is not certain.
    #[error("{}", crate::update::MOVING)]
    Moving,
    /// The version that would start may not fit the database.
    #[error("{0}. Starting it now could run a version that does not fit the database: finish the update, or go back")]
    Unfinished(String),
    /// Not a part of this stack.
    #[error("this stack has no `{0}` to do that with")]
    Unknown(String),
    /// The history cannot be read.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// The env file cannot be read, so its values cannot be hidden.
    #[error("{0}")]
    Settings(String),
    /// Docker said no.
    #[error("Docker could not do it: {0}")]
    Docker(String),
    /// What was started did not become healthy.
    #[error("{name} is not healthy: {reason}")]
    NotHealthy {
        /// The container or service, or the whole stack.
        name: String,
        /// What Docker could tell about it.
        reason: String,
    },
    /// The person stopped the wait.
    #[error("it was stopped with Ctrl-C before {0} was seen to be healthy")]
    Stopped(String),
}

/// Has the gateway leave a network that Compose is about to make anew. Gives what to add to a
/// failure of the `up` that follows, and what keeps the gateway out until that is over.
fn make_way(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
) -> Result<(String, Option<Held>), ActError> {
    let way = way::make(stack, machine).map_err(ActError::Docker)?;
    for network in way.left {
        person.show(&format!(
            "The gateway left the network {network}, which Compose may have to make anew."
        ));
    }
    for line in way.stayed {
        person.show(&line);
    }
    let repair = if way.near {
        format!("\n{}", way::repair(stack))
    } else {
        String::new()
    };
    Ok((repair, way.hold))
}

/// Does it, and shows the command.
///
/// # Errors
/// Why it was not done.
pub fn run(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    action: &Action,
) -> Result<(), ActError> {
    if removal_started(stack, machine) {
        return Err(ActError::Removing);
    }
    let settings = probe::settings(stack, machine).map_err(ActError::Settings)?;
    if !matches!(action, Action::Stop { .. } | Action::StopAll) {
        if crate::update::moving(stack, machine) {
            return Err(ActError::Moving);
        }
        let history = History::read(stack, machine)?;
        if let Some(open) = history.attempts.last().filter(|last| !last.settled()) {
            return Err(ActError::Unfinished(open.sentence()));
        }
        person.changes();
    }
    order(stack, machine, person, action, &settings)?;
    match action {
        Action::StartAll => wait_until_healthy(stack, machine, person, None),
        Action::Restart { name } | Action::Start { name } => {
            wait_until_healthy(stack, machine, person, Some(name))
        }
        Action::Stop { .. } | Action::StopAll => Ok(()),
    }
}

fn order(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    action: &Action,
    settings: &Settings,
) -> Result<(), ActError> {
    let docker = |error: String| ActError::Docker(message_of(settings, &error));
    let (verb, name) = match action {
        Action::StartAll => {
            let (repair, _hold) = make_way(stack, machine, person)?;
            person.show("> docker compose up -d");
            return compose::up(stack, machine)
                .map_err(|error| ActError::Docker(message_of(settings, &error) + &repair));
        }
        Action::StopAll => {
            person.show("> docker compose stop");
            return compose::stop(stack, machine).map_err(docker);
        }
        Action::Start { name } => ("start", name),
        Action::Stop { name } => ("stop", name),
        Action::Restart { name } => ("restart", name),
    };
    // Only names Docker gave are passed on, so a request cannot reach a container of another stack.
    let containers = compose::containers(stack, machine).map_err(docker)?;
    if containers.iter().any(|container| container.name == *name) {
        person.show(&format!("> docker {verb} {name}"));
        return compose::control(machine, verb, name).map_err(docker);
    }
    let project = compose::project(stack, machine).map_err(docker)?;
    if verb == "start" && project.services.contains_key(name) {
        let (repair, _hold) = make_way(stack, machine, person)?;
        person.show(&format!("> docker compose up -d {name}"));
        return compose::up_one(stack, machine, name)
            .map_err(|error| ActError::Docker(message_of(settings, &error) + &repair));
    }
    Err(ActError::Unknown(name.clone()))
}

#[derive(Default)]
struct Watching {
    last_count: Option<u64>,
    restarts: u64,
    runs_since: Option<Duration>,
    ended: bool,
}

#[derive(PartialEq, Eq)]
enum Readiness {
    Done,
    Healthy,
    Steady,
    Waiting,
    NoAnswer,
    Failed,
}

impl Watching {
    fn missed(&mut self) {
        self.runs_since = None;
        self.ended = false;
    }

    fn see(&mut self, service: &Service, count: Option<u64>, now: Duration) -> Readiness {
        use Readiness::{Failed, Healthy, NoAnswer, Steady, Waiting};
        if let Some(count) = count {
            if let Some(last) = self.last_count {
                self.restarts = self.restarts.saturating_add(count.saturating_sub(last));
            }
            if self.last_count != Some(count) {
                self.runs_since = None;
            }
            self.last_count = Some(count);
        }
        let ended = matches!(service.state.as_str(), "exited" | "dead");
        let ended_twice = ended && self.ended;
        self.ended = ended;
        if service.health == "unhealthy" || ended_twice || self.restarts >= 3 {
            return Failed;
        }
        if service.state == "running" && service.health == "no check" {
            if count.is_none() {
                self.runs_since = None;
                return NoAnswer;
            }
            let since = *self.runs_since.get_or_insert(now);
            return if now.saturating_sub(since) >= STEADY {
                Steady
            } else {
                Waiting
            };
        }
        self.runs_since = None;
        match (service.state.as_str(), service.health.as_str()) {
            ("running", "healthy") => Healthy,
            ("", _) => NoAnswer,
            _ => Waiting,
        }
    }
}

fn wait_until_healthy(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    target: Option<&str>,
) -> Result<(), ActError> {
    let name = target.unwrap_or(&stack.name);
    let limit = stack.settings.health.wait;
    person.show(&format!(
        "Waiting until {name} is healthy, at most {limit}."
    ));
    let mut watching = BTreeMap::new();
    let mut waited = Duration::ZERO;
    loop {
        let begin = machine.now();
        let mut off = BTreeSet::new();
        let services = status::services_of(stack, machine, |service, profile_off| {
            if profile_off {
                off.insert(service.container.clone());
            }
        });
        let looks = match services {
            Ok(services) => readiness(machine, services, target, &off, &mut watching, || {
                waited.saturating_add(Duration::from_secs(machine.now().saturating_sub(begin)))
            }),
            Err(_) => Vec::new(),
        };
        if person.stopped() {
            return Err(ActError::Stopped(name.to_owned()));
        }
        if looks.is_empty() {
            for seen in watching.values_mut() {
                seen.missed();
            }
        }
        if let Some((service, _)) = looks.iter().find(|(_, look)| *look == Readiness::Failed) {
            return Err(not_healthy(stack, machine, person, service));
        }
        let pending = looks
            .iter()
            .find(|(_, look)| *look == Readiness::NoAnswer)
            .or_else(|| looks.iter().find(|(_, look)| *look == Readiness::Waiting));
        if pending.is_none() && !looks.is_empty() {
            for (service, look) in looks {
                let name = service_name(&service);
                match look {
                    Readiness::Steady => person.show(&format!(
                        "{name} runs. It has no health check, so nothing shows that it works."
                    )),
                    Readiness::Healthy => {
                        person.show(&format!("{name} is healthy."));
                    }
                    _ => {}
                }
            }
            return Ok(());
        }
        let asked = Duration::from_secs(machine.now().saturating_sub(begin));
        if waited.saturating_add(asked) >= limit.0 {
            return Err(match pending {
                Some((service, Readiness::Waiting)) => not_healthy(stack, machine, person, service),
                Some((service, _)) => no_answer(service_name(service)),
                None => no_answer(name),
            });
        }
        let pause = PAUSE.min(limit.0.saturating_sub(waited.saturating_add(asked)));
        machine.wait(pause);
        waited = waited.saturating_add(
            Duration::from_secs(machine.now().saturating_sub(begin))
                .max(asked.saturating_add(pause)),
        );
    }
}

fn readiness(
    machine: &dyn Machine,
    mut services: Vec<Service>,
    target: Option<&str>,
    off: &BTreeSet<String>,
    watching: &mut BTreeMap<String, Watching>,
    now: impl FnOnce() -> Duration,
) -> Vec<(Service, Readiness)> {
    services.retain(|service| {
        target.is_none_or(|name| service.container == name || service.service == name)
    });
    let done = |service: &Service| off.contains(&service.container) || service.health == "finished";
    let names: Vec<_> = services
        .iter()
        .filter(|service| {
            !done(service)
                && !service.container.is_empty()
                && !matches!(service.health.as_str(), "healthy" | "unhealthy")
        })
        .map(|service| service.container.as_str())
        .collect();
    let counts: BTreeMap<_, _> = compose::restarts(machine, &names).into_iter().collect();
    for (name, seen) in watching.iter_mut() {
        if !names.contains(&name.as_str()) {
            seen.missed();
        }
    }
    let now = now();
    services
        .into_iter()
        .map(|service| {
            let look = if done(&service) {
                Readiness::Done
            } else if service.container.is_empty() {
                Readiness::Waiting
            } else {
                let count = counts.get(&service.container).copied();
                watching
                    .entry(service.container.clone())
                    .or_default()
                    .see(&service, count, now)
            };
            (service, look)
        })
        .collect()
}

fn service_name(service: &Service) -> &str {
    if service.container.is_empty() {
        &service.service
    } else {
        &service.container
    }
}

fn no_answer(name: &str) -> ActError {
    ActError::NotHealthy {
        name: name.to_owned(),
        reason: "Docker does not answer.".to_owned(),
    }
}

fn not_healthy(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    service: &Service,
) -> ActError {
    let settings = probe::settings(stack, machine);
    let why = why::of(machine, &service.container, settings.as_ref().ok());
    for line in why.details() {
        person.show(&line);
    }
    ActError::NotHealthy {
        name: service_name(service).to_owned(),
        reason: why.reason,
    }
}
