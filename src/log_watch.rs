//! Read bounded Docker log windows, and deliver structured incidents to the chosen sinks.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use thiserror::Error;

use crate::alert_webhook::allowed_url;
use crate::config::{LogWatchConfig, LogWebhookConfig, Stack};
use crate::machine::Machine;
use crate::settings::Settings;
use crate::telegram::{self, Chat};
use crate::{compose, history, probe, time};

const TAIL: &str = "501";
const SCAN_LIMIT: usize = 501;
const QUEUE_LIMIT: usize = 100;
const DELIVERIES: usize = 5;

#[derive(Debug, Error)]
pub(crate) enum LogError {
    #[error("the log webhook needs a valid HTTPS URL or a loopback HTTP URL in `{0}`")]
    Url(String),
    #[error("the log webhook needs a bearer token in `{0}`")]
    Token(String),
    #[error("cannot read or write the log alert state")]
    State(#[from] io::Error),
    #[error("the log alert state has an invalid format")]
    Format(#[from] serde_json::Error),
    #[error("the log webhook did not acknowledge the event")]
    Delivery,
}

struct Webhook {
    url: String,
    token: String,
}

impl Webhook {
    fn new(config: &LogWebhookConfig, settings: &Settings) -> Result<Self, LogError> {
        let url = settings
            .get(&config.url_setting)
            .filter(|url| allowed_url(url))
            .ok_or_else(|| LogError::Url(config.url_setting.clone()))?;
        let token = settings
            .get(&config.token_setting)
            .filter(|token| !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic()))
            .ok_or_else(|| LogError::Token(config.token_setting.clone()))?;
        Ok(Self {
            url: url.to_owned(),
            token: token.to_owned(),
        })
    }

    fn send(&self, machine: &dyn Machine, event: &Event) -> Result<(), LogError> {
        let json = serde_json::to_string(event)?;
        // curl reads the token, URL and JSON on standard input, away from the process list.
        let request = format!(
            "url = {}\nheader = {}\nheader = {}\ndata-binary = {}\n",
            telegram::quoted(&self.url),
            telegram::quoted(&format!("Authorization: Bearer {}", self.token)),
            telegram::quoted("Content-Type: application/json"),
            telegram::quoted(&json),
        );
        let args = [
            "--disable",
            "--silent",
            "--max-time",
            "15",
            "--proto",
            "=https,http",
            "--noproxy",
            "127.0.0.1",
            "--globoff",
            "--output",
            "/dev/null",
            "--write-out",
            "%{http_code}",
            "--config",
            "-",
        ];
        let output = machine
            .feed("curl", &args, &request, Duration::from_secs(20))
            .map_err(|_| LogError::Delivery)?;
        if output.success
            && output
                .stdout
                .trim()
                .parse::<u16>()
                .is_ok_and(|status| (200..300).contains(&status))
        {
            Ok(())
        } else {
            Err(LogError::Delivery)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Level {
    Error,
    Critical,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
struct Event {
    format: u8,
    kind: String,
    id: String,
    stack: String,
    environment: String,
    service: String,
    level: Level,
    first_seen: String,
    count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    excerpt: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
struct Pending {
    event: Event,
    telegram: bool,
    webhook: bool,
}

#[derive(Clone, Deserialize, Serialize)]
struct State {
    /// A newly discovered container starts from the previous successful listing.
    listed_at: u64,
    cursors: BTreeMap<String, u64>,
    pending: VecDeque<Pending>,
}

pub(crate) struct LogWatch<'a> {
    config: &'a LogWatchConfig,
    webhook: Option<Webhook>,
    state: State,
    file: PathBuf,
}

impl<'a> LogWatch<'a> {
    pub(crate) fn new(
        stack: &Stack,
        machine: &dyn Machine,
        config: &'a LogWatchConfig,
        settings: &Settings,
    ) -> Result<Self, LogError> {
        let webhook = config
            .webhook
            .as_ref()
            .map(|config| Webhook::new(config, settings))
            .transpose()?;
        let file = history::folder(stack).join("log-watch.json");
        let state = match machine.read(&file) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => State {
                listed_at: machine.now(),
                cursors: BTreeMap::new(),
                pending: VecDeque::new(),
            },
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            config,
            webhook,
            state,
            file,
        })
    }

    pub(crate) fn test(&self, stack: &Stack, machine: &dyn Machine) -> Result<(), LogError> {
        if let Some(webhook) = &self.webhook {
            let time = machine.now();
            webhook.send(
                machine,
                &Event {
                    format: 1,
                    kind: "test".into(),
                    id: event_id(stack, "test", time, time, Level::Error),
                    stack: stack.name.clone(),
                    environment: stack.environment.clone(),
                    service: String::new(),
                    level: Level::Error,
                    first_seen: time::utc(time),
                    count: 0,
                    excerpt: None,
                },
            )?;
        }
        Ok(())
    }

    pub(crate) fn look(
        &mut self,
        stack: &Stack,
        machine: &dyn Machine,
        chat: Option<&Chat>,
        log: &mut Vec<String>,
    ) {
        let mut next = self.state.clone();
        for delivery in &mut next.pending {
            delivery.telegram &= chat.is_some();
            delivery.webhook &= self.webhook.is_some();
            if !self.config.include_excerpt {
                delivery.event.excerpt = None;
            }
        }
        next.pending
            .retain(|delivery| delivery.telegram || delivery.webhook);
        let now = machine.now();
        self.scan(stack, machine, chat.is_some(), &mut next, now, log);
        // Save before a send. A process that dies during delivery can repeat the same event ID.
        if let Err(error) = self.save(machine, &next) {
            log.push(error.to_string());
            return;
        }
        self.state = next;
        self.deliver(machine, chat, log);
    }

    fn scan(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        telegram: bool,
        state: &mut State,
        now: u64,
        log: &mut Vec<String>,
    ) {
        let (Ok(owned), Ok(containers)) = (
            compose::owned_container_ids(stack, machine),
            compose::log_containers(stack, machine),
        ) else {
            log.push("could not identify the containers for log alerts".into());
            return;
        };
        let known = state.listed_at;
        let settings = if self.config.include_excerpt {
            if let Ok(settings) = probe::settings(stack, machine) {
                Some(settings)
            } else {
                log.push("could not read settings for log redaction; sending metadata only".into());
                None
            }
        } else {
            None
        };
        for container in containers
            .iter()
            .filter(|container| self.config.services.contains(&container.service))
        {
            if !owned.contains(&container.id) {
                log.push("could not verify a container for log alerts".into());
                continue;
            }
            let start = state.cursors.entry(container.id.clone()).or_insert(known);
            if *start >= now || state.pending.len() >= QUEUE_LIMIT {
                continue;
            }
            let Ok(output) = compose::log_window(
                machine,
                &container.id,
                &start.saturating_sub(1).to_string(),
                &now.to_string(),
                TAIL,
            ) else {
                log.push(format!(
                    "could not read logs for service {}",
                    container.service
                ));
                continue;
            };
            let (events, capped) = group(stack, container, *start, now, &output, settings.as_ref());
            if state.pending.len().saturating_add(events.len()) > QUEUE_LIMIT {
                continue;
            }
            if capped {
                log.push(format!(
                    "log window for {} reached its scan limit; earlier records may be missing",
                    container.service
                ));
            }
            state
                .pending
                .extend(events.into_iter().map(|event| Pending {
                    event,
                    telegram,
                    webhook: self.webhook.is_some(),
                }));
            *start = now;
        }
        state.cursors.retain(|id, _| owned.contains(id));
        state.listed_at = now;
    }

    fn save(&self, machine: &dyn Machine, state: &State) -> Result<(), LogError> {
        let text = serde_json::to_string(state)?;
        if machine.exists(&self.file) {
            machine.replace(&self.file, &text)?;
        } else {
            machine.create_private(&self.file, &text)?;
        }
        Ok(())
    }

    fn deliver(&mut self, machine: &dyn Machine, chat: Option<&Chat>, log: &mut Vec<String>) {
        let mut next = self.state.clone();
        if let Some(chat) = chat {
            for delivery in next
                .pending
                .iter_mut()
                .filter(|delivery| delivery.telegram)
                .take(DELIVERIES)
            {
                if chat.send(machine, &message(&delivery.event)).is_err() {
                    log.push("Telegram log alert waits for delivery".into());
                    break;
                }
                delivery.telegram = false;
            }
        }
        if let Some(sink) = &self.webhook {
            for delivery in next
                .pending
                .iter_mut()
                .filter(|delivery| delivery.webhook)
                .take(DELIVERIES)
            {
                if sink.send(machine, &delivery.event).is_err() {
                    log.push("webhook log alert waits for delivery".into());
                    break;
                }
                delivery.webhook = false;
            }
        }
        next.pending
            .retain(|delivery| delivery.telegram || delivery.webhook);
        if next.pending == self.state.pending {
            return;
        }
        if let Err(error) = self.save(machine, &next) {
            log.push(error.to_string());
        } else {
            self.state = next;
        }
    }
}

pub(crate) fn waiting(stack: &Stack, machine: &dyn Machine) -> usize {
    let Ok(text) = machine.read(&history::folder(stack).join("log-watch.json")) else {
        return 0;
    };
    serde_json::from_str::<State>(&text).map_or(0, |state| state.pending.len())
}

fn group(
    stack: &Stack,
    container: &compose::Container,
    from: u64,
    to: u64,
    output: &crate::machine::Output,
    settings: Option<&Settings>,
) -> (Vec<Event>, bool) {
    let at = |time| time::utc(time).replace(' ', "T");
    let from_stamp = at(from);
    let to_stamp = at(to);
    let mut lines = 0;
    let mut events: BTreeMap<Level, Event> = BTreeMap::new();
    for line in output.stdout.lines().chain(output.stderr.lines()) {
        lines += 1;
        let Some((stamp, content)) = line.split_once(' ') else {
            continue;
        };
        let Some(second) = stamp.get(..19).filter(|_| stamp.ends_with('Z')) else {
            continue;
        };
        if Some(second) < from_stamp.get(..19) || Some(second) >= to_stamp.get(..19) {
            continue;
        }
        let Some((level, excerpt)) = classify(content) else {
            continue;
        };
        let event = events.entry(level).or_insert_with(|| Event {
            format: 1,
            kind: "log_error".into(),
            id: event_id(stack, &container.id, from, to, level),
            stack: stack.name.clone(),
            environment: stack.environment.clone(),
            service: container.service.clone(),
            level,
            first_seen: stamp.to_owned(),
            count: 0,
            excerpt: settings.map(|settings| {
                probe::message_of(settings, &excerpt)
                    .chars()
                    .take(240)
                    .collect()
            }),
        });
        if stamp < event.first_seen.as_str() {
            stamp.clone_into(&mut event.first_seen);
        }
        event.count = event.count.saturating_add(1);
    }
    (events.into_values().collect(), lines >= SCAN_LIMIT)
}

fn event_id(stack: &Stack, container: &str, from: u64, to: u64, level: Level) -> String {
    let key = format!(
        "{}\n{}\n{container}\n{from}\n{to}\n{}",
        stack.name,
        stack.environment,
        level.name()
    );
    HEXLOWER.encode(&Sha256::digest(key.as_bytes()))
}

fn message(event: &Event) -> String {
    let mut text = format!(
        "{} {}\n{} {} log event(s) in {}\nFirst seen {}\nID {}",
        event.stack,
        event.environment,
        event.count,
        event.level.name(),
        event.service,
        event.first_seen,
        event.id
    );
    if let Some(excerpt) = &event.excerpt {
        text.push('\n');
        text.push_str(excerpt);
    }
    text
}

fn classify(line: &str) -> Option<(Level, String)> {
    fn level(token: &str) -> Option<Level> {
        match token.to_ascii_lowercase().as_str() {
            "error" | "err" => Some(Level::Error),
            "critical" | "crit" | "fatal" | "panic" | "alert" | "emergency" | "emerg" => {
                Some(Level::Critical)
            }
            _ => None,
        }
    }
    let line = line.trim_start();
    if line.starts_with('{') {
        let json = serde_json::from_str::<serde_json::Value>(line).ok()?;
        let marker = json
            .get("level_name")
            .or_else(|| json.get("level"))
            .or_else(|| json.get("severity"))?;
        let severity = marker
            .as_str()
            .and_then(level)
            .or_else(|| match marker.as_u64()? {
                50 | 400 => Some(Level::Error),
                60 | 500 | 550 | 600 => Some(Level::Critical),
                _ => None,
            })?;
        let message = json
            .get("message")
            .or_else(|| json.get("msg"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        return Some((severity, message.to_owned()));
    }
    // Handle explicit prefixes, including the timestamp and channel used by Monolog.
    let line = line
        .strip_prefix('[')
        .and_then(|rest| rest.split_once("] "))
        .filter(|(prefix, _)| prefix.starts_with(|c: char| c.is_ascii_digit()))
        .map_or(line, |(_, remaining)| remaining);
    let split = line
        .find(|character: char| character.is_whitespace() || character == ':')
        .unwrap_or(line.len());
    let (marker, tail) = line.split_at_checked(split)?;
    let marker = marker.trim_matches(['[', ']']).rsplit('.').next()?;
    Some((
        level(marker)?,
        tail.trim_start_matches(':').trim().to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_level_markers_without_matching_incidental_words() {
        let level = |line| classify(line).map(|(level, _)| level);
        assert_eq!(
            level(r#"{"level_name":"CRITICAL","message":"sample"}"#),
            Some(Level::Critical)
        );
        assert_eq!(
            level("[2026-01-01] production.ERROR: sample"),
            Some(Level::Error)
        );
        assert_eq!(level("[ERROR] sample"), Some(Level::Error));
        assert_eq!(level("warning: error counter changed"), None);
        assert_eq!(level(r#"{"level":"info","msg":"error budget"}"#), None);
    }

    #[test]
    fn groups_both_streams_in_the_window_without_sending_raw_logs() -> Result<(), serde_json::Error>
    {
        let stack = Stack {
            name: "sample".into(),
            environment: "testing".into(),
            file: "orcargo.yaml".into(),
            folder: ".".into(),
            settings: crate::config::Environment::of("compose.yaml".into(), None),
        };
        let container: compose::Container = serde_json::from_str(
            r#"{"ID":"example-id","Name":"sample-app-1","Service":"app","State":"running"}"#,
        )?;
        let from = 1_800_000_000;
        let to = from + 2;
        let at = |second| {
            format!(
                "{}.000000000Z",
                time::utc(second).trim_end_matches("+00").replace(' ', "T")
            )
        };
        let output = crate::machine::Output {
            success: true,
            stdout: format!(
                "{} ERROR earlier\n{} ERROR message-one\n",
                at(from - 1),
                at(from)
            ),
            stderr: format!(
                "{} ERROR message-two\n{} ERROR later\n",
                at(from + 1),
                at(to)
            ),
        };
        let (events, capped) = group(&stack, &container, from, to, &output, None);
        assert!(!capped);
        let [event] = events.as_slice() else {
            panic!("one grouped alert expected");
        };
        assert_eq!(event.count, 2);
        assert_eq!(event.first_seen, at(from));
        let json = serde_json::to_string(event)?;
        assert!(!json.contains("message-") && !json.contains("excerpt"));
        Ok(())
    }
}
