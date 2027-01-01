//! What Docker can tell about a service that is not well.

use std::fmt::Write as _;
use std::num::NonZeroU64;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::logs;
use crate::machine::Machine;
use crate::probe::message_of;
use crate::settings::Settings;
use crate::text::ProgramText;

const TAIL: u32 = 10;
const FORMAT: &str = r#"{"State":{{json .State}},"RestartCount":{{json .RestartCount}}}"#;

/// The reason and the details Docker could provide.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Why {
    /// A sentence made by Orcargo.
    pub reason: String,
    /// The exit code of a container that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// Docker says the container ran out of memory.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub out_of_memory: bool,
    /// How many times Docker started it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restarts: Option<NonZeroU64>,
    /// What the last failed health check wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<ProgramText>,
    /// The last lines of the container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<ProgramText>,
}

impl Why {
    /// The text of programs as lines. What the check said is marked, as it is no line of the service.
    pub(crate) fn details(&self) -> impl Iterator<Item = String> + '_ {
        let check = self
            .check
            .iter()
            .map(|said| format!("The health check said: {said}"));
        let lines = self.lines.iter().flat_map(|text| text.lines());
        check.chain(lines.map(ToOwned::to_owned))
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Facts {
    #[serde(default)]
    state: State,
    #[serde(default)]
    restart_count: u64,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    #[serde(default)]
    status: String,
    exit_code: Option<i64>,
    #[serde(rename = "OOMKilled", default)]
    out_of_memory: bool,
    health: Option<Health>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Health {
    #[serde(default)]
    status: String,
    #[serde(default)]
    log: Option<Vec<Check>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Check {
    exit_code: Option<i64>,
    output: Option<String>,
}

impl State {
    fn ended_with(&self) -> Option<i64> {
        matches!(self.status.as_str(), "exited" | "dead" | "restarting")
            .then_some(self.exit_code)
            .flatten()
    }
}

fn reason(facts: &Facts) -> String {
    let state = &facts.state;
    let health = state.health.as_ref().map(|health| health.status.as_str());
    let sentence = match (state.status.as_str(), health, state.ended_with()) {
        _ if state.out_of_memory => "It ran out of memory and was ended.",
        ("running", Some("unhealthy"), _) => "It runs, but its health check fails.",
        ("running", Some("starting"), _) => "It runs, and its health check has not succeeded yet.",
        // What it ended with before is gone once Docker started it again.
        ("running", _, _) => "It runs now.",
        ("paused", _, _) => "It is paused.",
        ("created", _, _) => "It was made and never started.",
        (_, _, Some(0)) => "It ended by itself without an error (exit code 0).",
        (_, _, Some(126)) => "Its command cannot be run (exit code 126).",
        (_, _, Some(127)) => "Its command was not found (exit code 127).",
        (_, _, Some(137)) => "It was ended by force (exit code 137).",
        (_, _, Some(139)) => "It crashed (exit code 139).",
        (_, _, Some(143)) => "It was asked to stop (exit code 143).",
        (_, _, Some(code)) => {
            return with_restarts(
                format!("It ended with an error (exit code {code})."),
                facts.restart_count,
            )
        }
        _ => "Docker does not say why.",
    };
    with_restarts(sentence.to_owned(), facts.restart_count)
}

fn with_restarts(mut reason: String, count: u64) -> String {
    match count {
        0 => {}
        1 => reason.push_str(" Docker started it again once."),
        _ => {
            // Writing to a String cannot fail.
            let _ = write!(reason, " Docker started it again {count} times.");
        }
    }
    reason
}

/// Gives only Orcargo's sentence, without reading logs.
pub(crate) fn reason_for(machine: &dyn Machine, container: &str) -> String {
    reason(&inspect(machine, container))
}

fn inspect(machine: &dyn Machine, container: &str) -> Facts {
    if container.is_empty() {
        return Facts::default();
    }
    let args = [
        "inspect",
        "--type",
        "container",
        "--format",
        FORMAT,
        "--",
        container,
    ];
    match machine.run("docker", &args, Duration::from_secs(30)) {
        Ok(output) if output.success => {
            // A container can disappear or change between the list and the inspection.
            serde_json::from_str(&output.stdout).unwrap_or_else(|_| Facts::default())
        }
        Ok(_) | Err(_) => Facts::default(),
    }
}

/// Gives what Docker says now, and reads program text only when its settings can be hidden.
pub(crate) fn of(machine: &dyn Machine, container: &str, settings: Option<&Settings>) -> Why {
    let facts = inspect(machine, container);
    let settings = settings.filter(|_| !container.is_empty());
    let check = settings.and_then(|settings| last_failed_check(&facts.state, settings));
    let lines = settings.and_then(|settings| tail(machine, container, settings));
    Why {
        reason: reason(&facts),
        exit_code: facts.state.ended_with(),
        out_of_memory: facts.state.out_of_memory,
        restarts: NonZeroU64::new(facts.restart_count),
        check,
        lines,
    }
}

fn last_failed_check(state: &State, settings: &Settings) -> Option<ProgramText> {
    let failed = state
        .health
        .as_ref()?
        .log
        .as_ref()?
        .iter()
        .rev()
        .find(|check| check.exit_code.is_some_and(|code| code != 0))?;
    let text = message_of(settings, failed.output.as_deref()?);
    (!text.is_empty()).then(|| text.into())
}

fn tail(machine: &dyn Machine, container: &str, settings: &Settings) -> Option<ProgramText> {
    let Ok(lines) = logs::clean_lines(machine, settings, container, TAIL, None) else {
        return None;
    };
    let skip = lines.len().saturating_sub(TAIL as usize);
    let text = lines
        .into_iter()
        .skip(skip)
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n");
    (!text.trim().is_empty()).then(|| text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Case = (
        &'static str,
        &'static str,
        Option<i64>,
        bool,
        u64,
        &'static str,
    );

    const CASES: [Case; 14] = [
        (
            "running",
            "unhealthy",
            Some(137),
            true,
            0,
            "It ran out of memory and was ended.",
        ),
        (
            "running",
            "unhealthy",
            Some(0),
            false,
            1,
            "It runs, but its health check fails. Docker started it again once.",
        ),
        (
            "running",
            "starting",
            Some(0),
            false,
            0,
            "It runs, and its health check has not succeeded yet.",
        ),
        ("paused", "", Some(0), false, 0, "It is paused."),
        (
            "created",
            "",
            Some(0),
            false,
            0,
            "It was made and never started.",
        ),
        (
            "exited",
            "",
            Some(0),
            false,
            0,
            "It ended by itself without an error (exit code 0).",
        ),
        (
            "exited",
            "",
            Some(126),
            false,
            0,
            "Its command cannot be run (exit code 126).",
        ),
        (
            "exited",
            "",
            Some(127),
            false,
            0,
            "Its command was not found (exit code 127).",
        ),
        (
            "exited",
            "",
            Some(137),
            false,
            0,
            "It was ended by force (exit code 137).",
        ),
        (
            "restarting",
            "",
            Some(139),
            false,
            2,
            "It crashed (exit code 139). Docker started it again 2 times.",
        ),
        (
            "dead",
            "",
            Some(143),
            false,
            0,
            "It was asked to stop (exit code 143).",
        ),
        (
            "exited",
            "",
            Some(2),
            false,
            0,
            "It ended with an error (exit code 2).",
        ),
        ("exited", "", None, false, 0, "Docker does not say why."),
        (
            "running",
            "",
            Some(0),
            false,
            44,
            "It runs now. Docker started it again 44 times.",
        ),
    ];

    #[test]
    fn every_reason_comes_from_the_state_and_counts() {
        for (status, health, exit_code, out_of_memory, restart_count, expected) in CASES {
            let facts = Facts {
                state: State {
                    status: status.to_owned(),
                    exit_code,
                    out_of_memory,
                    health: Some(Health {
                        status: health.to_owned(),
                        log: None,
                    }),
                },
                restart_count,
            };
            assert_eq!(reason(&facts), expected);
        }
    }
}
