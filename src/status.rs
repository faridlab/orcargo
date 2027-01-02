//! `orcargo status`: how is the stack now? It changes nothing.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use crate::compose::{self, Container};
use crate::config::{BackupConfig, Stack};
use crate::gateway;
use crate::history::{Drill, History};
use crate::machine::Machine;
use crate::probe::{self, message_of};
use crate::report::{Finding, Outcome, Report, Service};
use crate::settings::Settings;
use crate::units::Length;
use crate::update::code_for_version;
use crate::version;
use crate::{watch, why};

/// The label of a finding about all services together: they could not be read, or there are none.
pub const SERVICES: &str = "services";

/// What a quick look saw.
#[derive(Debug)]
pub struct Seen {
    /// Whether Docker answered; without it there are no services here.
    pub docker: bool,
    /// The services.
    pub services: Vec<Service>,
    /// The disk, the application and the last update.
    pub findings: Vec<Finding>,
}

/// Looks at the services, the disk, the application, the last backup and the last update.
#[must_use]
pub fn run(stack: &Stack, machine: &dyn Machine) -> Report {
    run_with_names(stack, machine, None)
}

/// The same, with the certificates of the addresses that the gateway of this data folder serves.
#[must_use]
pub fn run_with_names(stack: &Stack, machine: &dyn Machine, data: Option<&Path>) -> Report {
    let mut seen = quick_with(stack, machine, |service, profile_off, settings| {
        if !profile_off
            && !service.container.is_empty()
            && (service.outcome == Outcome::Fail
                || (service.state == "running"
                    && matches!(service.health.as_str(), "starting" | "unhealthy")))
        {
            service.why = Some(why::of(machine, &service.container, settings));
        }
    });
    let settings = probe::settings(stack, machine).unwrap_or_default();
    seen.findings.extend(slow(stack, machine, &settings));
    seen.findings
        .extend(gateway::certificates(stack, machine, data));
    seen.findings.extend(watch::schedule(stack, machine));
    seen.findings.extend(watch::commits(stack, machine));
    seen.findings.extend(on_record(stack, machine));
    Report::new(
        "status",
        &stack.name,
        &stack.environment,
        seen.services,
        seen.findings,
    )
}

/// What can change from one minute to the next.
#[must_use]
pub fn quick(stack: &Stack, machine: &dyn Machine) -> Seen {
    quick_with(stack, machine, |_, _, _| {})
}

fn quick_with(
    stack: &Stack,
    machine: &dyn Machine,
    mut visit: impl FnMut(&mut Service, bool, Option<&Settings>),
) -> Seen {
    let mut findings = Vec::new();
    let read = probe::settings(stack, machine);
    let empty;
    // An unreadable env file is reported once.
    let settings = match &read {
        Ok(settings) => settings,
        Err(error) => {
            findings.push(Finding::new("settings", Outcome::Fail, error.as_str()));
            empty = Settings::default();
            &empty
        }
    };
    let engine = match probe::engine(machine) {
        Ok(engine) => Some(engine),
        Err(error) => {
            findings.push(Finding::new(
                "docker",
                Outcome::Fail,
                message_of(settings, &error),
            ));
            None
        }
    };
    let least = stack.settings.check.min_free_disk;
    findings.push(probe::disk(stack, machine, engine.as_ref(), least));
    // Without Docker there is one problem, not one for every question.
    let services = if engine.is_some() {
        let (services, found) = running_with(stack, machine, settings, |service, profile_off| {
            visit(service, profile_off, read.as_ref().ok());
        });
        findings.extend(found);
        services
    } else {
        Vec::new()
    };
    findings.extend(last_update(stack, machine));
    findings.extend(broken_restore(stack, machine));
    Seen {
        docker: engine.is_some(),
        services,
        findings,
    }
}

/// What changes slowly: the last backup, the archives a catalogue app keeps, and the certificate.
#[must_use]
pub fn slow(stack: &Stack, machine: &dyn Machine, settings: &Settings) -> Vec<Finding> {
    let mut findings = vec![match &stack.settings.backup {
        Some(backup) => last_backup(backup, machine, settings),
        None => Finding::no_check("backup", "no backup command is set"),
    }];
    findings.extend(crate::retention::finding(stack, machine));
    findings.extend(crate::copies::finding(stack, machine));
    let health = &stack.settings.health;
    let url = health
        .url
        .as_deref()
        .filter(|url| url.starts_with("https://"));
    match &health.certificate {
        Some(certificate) => {
            let address = settings.get(&certificate.address_setting).unwrap_or("");
            findings.push(probe::certificate(machine, address));
        }
        None => findings.extend(url.map(|url| probe::certificate(machine, url))),
    }
    findings
}

/// The services and the application: what must be good before a new version counts as started.
#[must_use]
pub fn running(
    stack: &Stack,
    machine: &dyn Machine,
    settings: &Settings,
) -> (Vec<Service>, Vec<Finding>) {
    running_with(stack, machine, settings, |_, _| {})
}

fn running_with(
    stack: &Stack,
    machine: &dyn Machine,
    settings: &Settings,
    visit: impl FnMut(&mut Service, bool),
) -> (Vec<Service>, Vec<Finding>) {
    let mut findings = Vec::new();
    let services = services_of(stack, machine, visit).unwrap_or_else(|error| {
        findings.push(Finding::new(
            SERVICES,
            Outcome::Fail,
            message_of(settings, &error),
        ));
        Vec::new()
    });
    if services.is_empty() && findings.is_empty() {
        findings.push(Finding::new(SERVICES, Outcome::Fail, "none"));
    }
    let health = &stack.settings.health;
    if let Some(url) = &health.url {
        findings.push(probe::address(machine, settings, url));
    }
    findings.extend(application(stack, machine, settings));
    (services, findings)
}

fn application(stack: &Stack, machine: &dyn Machine, settings: &Settings) -> Option<Finding> {
    const APP: &str = "application";
    let health = &stack.settings.health;
    match code_for_version(stack, machine, None) {
        Ok(Some((_, code))) if code.health.is_some() => code
            .health
            .map(|page| probe::command(machine, settings, APP, &page.line())),
        Err(error) => Some(Finding::new(APP, Outcome::Unknown, error.to_string())),
        Ok(_) => match &health.command {
            Some(line) => Some(probe::command(machine, settings, APP, line)),
            None if health.url.is_none() => Some(Finding::no_check(
                APP,
                "no health address or command is set",
            )),
            None => None,
        },
    }
}

/// What shows that this version of the application works, and not only runs: its own address or command, or the
/// check of a service that runs the version. A database that is healthy says nothing about it.
pub(crate) fn proof(services: &[Service], findings: &[Finding], version: &str) -> Option<String> {
    let good = |label: &str| {
        findings
            .iter()
            .any(|finding| finding.label == label && finding.outcome == Outcome::Ok)
    };
    if good("address") {
        return Some("the health address answers".to_owned());
    }
    if good("application") {
        return Some("the health command succeeded".to_owned());
    }
    services
        .iter()
        .find(|service| {
            service.state == "running"
                && service.health == "healthy"
                && version::is_in(version, &service.version)
        })
        .map(|service| format!("the check of {} says so", service.service))
}

/// The status label for the last version change.
pub(crate) const LAST_UPDATE: &str = "last update";
/// The status label for an unresolved restore.
pub(crate) const LAST_RESTORE: &str = "last restore";

/// An update that did not end well is a problem until it is finished or taken back.
fn last_update(stack: &Stack, machine: &dyn Machine) -> Option<Finding> {
    let history = match History::read(stack, machine) {
        Ok(history) => history,
        Err(error) => {
            return Some(Finding::new(
                LAST_UPDATE,
                Outcome::Unknown,
                error.to_string(),
            ))
        }
    };
    let last = history.attempts.last()?;
    let sentence = last.sentence();
    Some(if !last.settled() {
        Finding::new(LAST_UPDATE, Outcome::Fail, sentence)
    } else if last.proven == Some(false) {
        Finding::no_check(LAST_UPDATE, sentence)
    } else {
        Finding::new(LAST_UPDATE, Outcome::Ok, sentence)
    })
}

/// A restore that did not finish is a problem until one succeeds, or a version does.
fn broken_restore(stack: &Stack, machine: &dyn Machine) -> Option<Finding> {
    // A history that cannot be read is told by the last update.
    let history = History::read(stack, machine).ok()?;
    let open = history.restore_open()?;
    let detail = format!(
        "{}; the data may be only partly there. Run `orcargo restore` again",
        open.sentence()
    );
    Some(Finding::new(LAST_RESTORE, Outcome::Fail, detail))
}

/// What people decided or tried, from the history: a hold on releases, and the last restore drill. `watch` does not
/// ask for these, as nobody has to be woken up for them.
fn on_record(stack: &Stack, machine: &dyn Machine) -> Vec<Finding> {
    // A history that cannot be read is told by the last update.
    let Ok(history) = History::read(stack, machine) else {
        return Vec::new();
    };
    let mut findings = Vec::new();
    if let Some(hold) = history.hold() {
        findings.push(Finding {
            time: Some(hold.started),
            ..Finding::new("hold", Outcome::Ok, hold.sentence())
        });
    }
    // Without one nothing is said: a drill can have been done before they were written down.
    if let Some(drill) = history.drills.last() {
        let at = drill.finished.unwrap_or(drill.started);
        let age = Length(Duration::from_secs(machine.now().saturating_sub(at)));
        let (outcome, detail) = match drill.succeeded {
            Some(true) => (
                Outcome::Ok,
                format!("a backup was put back and worked, {age} ago"),
            ),
            Some(false) => (
                Outcome::Warn,
                format!(
                    "the last one failed, {age} ago: the backup may not be usable; {}",
                    last_proven(&history.drills, machine.now())
                ),
            ),
            None => (
                Outcome::Unknown,
                format!("it began {age} ago and has no known end"),
            ),
        };
        findings.push(Finding {
            time: Some(at),
            ..Finding::new("restore drill", outcome, detail)
        });
    }
    findings
}

/// When a backup was last put back with success, for a stack whose newest drill failed.
fn last_proven(drills: &[Drill], now: u64) -> String {
    let proven = drills
        .iter()
        .rev()
        .find(|drill| drill.succeeded == Some(true));
    proven.map_or_else(
        || "no drill on record worked".to_owned(),
        |drill| {
            let at = drill.finished.unwrap_or(drill.started);
            let age = Length(Duration::from_secs(now.saturating_sub(at)));
            format!("the last that worked was {age} ago")
        },
    )
}

/// Only Compose services, without the stack health address or command.
pub(crate) fn services_of(
    stack: &Stack,
    machine: &dyn Machine,
    mut visit: impl FnMut(&mut Service, bool),
) -> Result<Vec<Service>, String> {
    let project = compose::project(stack, machine)?;
    let containers = compose::containers(stack, machine)?;
    let mut finishing = project.finishing();
    finishing.extend(stack.settings.finishes.iter().map(String::as_str));

    let mut services: Vec<_> = containers
        .iter()
        .map(|container| {
            let profile_off = !project.services.contains_key(&container.service);
            let mut service = describe(container, profile_off, &finishing);
            visit(&mut service, profile_off);
            service
        })
        .collect();
    for name in project.services.keys() {
        if !containers
            .iter()
            .any(|container| container.service == *name)
        {
            let mut service = Service {
                service: name.clone(),
                container: String::new(),
                version: "-".to_owned(),
                state: "not started".to_owned(),
                health: "-".to_owned(),
                since: String::new(),
                ports: Vec::new(),
                outcome: Outcome::Fail,
                why: None,
            };
            visit(&mut service, false);
            services.push(service);
        }
    }
    services.sort_by(|a, b| (&a.service, &a.container).cmp(&(&b.service, &b.container)));
    Ok(services)
}

/// `optional` is a service of a profile that is off, so Compose does not expect it to run.
fn describe(container: &Container, optional: bool, finishing: &BTreeSet<&str>) -> Service {
    let off = optional && container.state == "exited";
    let finished = container.state == "exited"
        && container.exit_code == 0
        && finishing.contains(container.service.as_str());
    let outcome = match (container.state.as_str(), container.health.as_str()) {
        _ if finished || (off && container.exit_code == 0) => Outcome::Ok,
        _ if off => Outcome::Warn,
        ("running", "healthy") => Outcome::Ok,
        ("running", "") => Outcome::Unknown,
        ("running", "starting") => Outcome::Warn,
        _ => Outcome::Fail,
    };
    let health = match container.health.as_str() {
        _ if finished => "finished",
        _ if off => "optional",
        _ if container.state != "running" => "-",
        "" => "no check",
        health => health,
    };
    Service {
        service: container.service.clone(),
        container: container.name.clone(),
        version: container.version().to_owned(),
        state: container.state.clone(),
        health: health.to_owned(),
        since: container.status.clone(),
        ports: container.ports().into_iter().collect(),
        outcome,
        why: None,
    }
}

fn last_backup(backup: &BackupConfig, machine: &dyn Machine, settings: &Settings) -> Finding {
    const LABEL: &str = "backup";
    let made = match backup_time(backup, machine, settings) {
        Ok(made) => made,
        Err(error) => return Finding::new(LABEL, Outcome::Fail, error),
    };
    let Some(age) = machine.now().checked_sub(made) else {
        return Finding::new(
            LABEL,
            Outcome::Fail,
            "the last backup has a time in the future",
        );
    };
    let age = Length(Duration::from_secs(age));
    let finding = if age > backup.max_age {
        let detail = format!("{age} ago; it may be at most {} old", backup.max_age);
        Finding::new(LABEL, Outcome::Fail, detail)
    } else {
        Finding::new(LABEL, Outcome::Ok, format!("{age} ago"))
    };
    Finding {
        time: Some(made),
        ..finding
    }
}

/// When the last backup was made, in seconds since 1970.
///
/// # Errors
/// Why the time is not known.
pub fn backup_time(
    backup: &BackupConfig,
    machine: &dyn Machine,
    settings: &Settings,
) -> Result<u64, String> {
    let output = machine
        .run(
            "sh",
            &["-c", &backup.last_backup_command],
            Duration::from_mins(1),
        )
        .map_err(|error| error.to_string())?;
    if !output.success {
        return Err(format!(
            "the backup command failed: {}",
            message_of(settings, &output.stderr)
        ));
    }
    output
        .stdout
        .trim()
        .parse()
        .map_err(|_| "the backup command must print a time in seconds since 1970".to_owned())
}
