//! `logs`: what the services of a stack write, in one order and without values of settings.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::compose::{self, Container};
use crate::config::Stack;
use crate::history::{History, HistoryError};
use crate::machine::Machine;
use crate::probe::{self, message_of};
use crate::settings::Settings;
use crate::units::Length;

/// How many lines of each service are shown when nothing else is asked.
const USUAL: u32 = 200;
/// The most that is read of one container at a time, so a busy one does not fill the memory.
const MOST: u32 = 10_000;
const PAUSE: Duration = Duration::from_secs(2);
/// Rounds without a line until [`Event::Quiet`]: who reads elsewhere and left is noticed by writing to them.
const QUIET_ROUNDS: u32 = 8;

/// Why no log is shown.
#[derive(Debug, Error)]
pub enum LogsError {
    /// The Compose file has no such service with a container.
    #[error("no container of `{name}`; there are: {known}")]
    NoService {
        /// What was asked for.
        name: String,
        /// Those that have a container.
        known: String,
    },
    /// Nothing was ever started.
    #[error("this stack has no container, so there is no log")]
    Nothing,
    /// `--since update` without an update.
    #[error("no update of this stack is written down; give a length of time, such as --since 15m")]
    NoUpdate,
    /// The history cannot be read.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// The settings or Docker could not be asked. Without the settings nothing could be hidden.
    #[error("{0}")]
    Unreadable(String),
}

/// From when on lines are wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    /// This long ago.
    Ago(Length),
    /// The begin of the last change to another version.
    Update,
}

impl std::str::FromStr for Since {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text == "update" {
            return Ok(Self::Update);
        }
        text.parse().map(Self::Ago).map_err(|_| {
            "write `update`, or a length of time such as 90s, 15m, 2h or 7d".to_owned()
        })
    }
}

/// What somebody wants to read.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    /// Only these services; all of them when empty.
    pub services: Vec<String>,
    /// The last lines of each container, or the last matches of each.
    pub lines: Option<u32>,
    /// Nothing from before.
    pub since: Option<Since>,
    /// Only lines with these words, whatever their case.
    pub find: Option<String>,
    /// So many lines before and after each match.
    pub around: u32,
}

impl Wanted {
    /// The same wish as words for the `orcargo logs` of another machine.
    #[must_use]
    pub fn arguments(&self) -> Vec<String> {
        let mut words = Vec::new();
        if let Some(lines) = self.lines {
            words.push(format!("--lines={lines}"));
        }
        match self.since {
            Some(Since::Ago(length)) => words.push(format!("--since={}s", length.0.as_secs())),
            Some(Since::Update) => words.push("--since=update".to_owned()),
            None => {}
        }
        if let Some(find) = &self.find {
            words.push(format!("--find={find}"));
        }
        if self.around > 0 {
            words.push(format!("--around={}", self.around));
        }
        words.extend(self.services.iter().cloned());
        words
    }

    fn matches(&self, text: &str) -> bool {
        self.find
            .as_ref()
            .is_none_or(|find| text.to_lowercase().contains(&find.to_lowercase()))
    }

    /// How many lines Docker is asked for. A search and a time look at all there is, up to the bound.
    fn tail(&self) -> u32 {
        if self.find.is_some() || self.since.is_some() {
            MOST
        } else {
            self.lines.unwrap_or(USUAL)
        }
    }
}

/// One line of a log, as `--json` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// Raised when a field changes its meaning or goes away.
    pub format: u32,
    /// When it was written, as Docker says it, in UTC.
    pub time: String,
    /// The service in the Compose file.
    pub service: String,
    /// Its container.
    pub container: String,
    /// The line, without values of settings.
    pub text: String,
    /// Lines before this one were left out: it begins another place around a match.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gap: bool,
}

impl Line {
    /// The line for a person; `wide` is the room for the name.
    #[must_use]
    pub fn shown(&self, name: &str, wide: usize, colour: bool) -> String {
        let time = self
            .time
            .get(..19)
            .filter(|_| self.time.ends_with('Z'))
            .map_or_else(|| self.time.clone(), |time| time.replace('T', " ") + "+00");
        let gap = if self.gap { "--\n" } else { "" };
        let (dim, end) = if colour {
            ("\x1b[2m", "\x1b[0m")
        } else {
            ("", "")
        };
        format!("{gap}{dim}{time}  {name:<wide$}{end}  {}", self.text)
    }
}

/// The lines that were asked for.
#[derive(Debug, Default)]
pub struct Read {
    /// In the order in which they were written.
    pub lines: Vec<Line>,
    /// Containers of which only the last [`MOST`] lines were read.
    pub cut: Vec<String>,
}

/// What happens while a log is followed.
#[derive(Debug)]
pub enum Event {
    /// Somebody wrote a line.
    Line(Line),
    /// Nothing for a while.
    Quiet,
    /// It cannot be read now; it is tried again.
    Trouble(String),
}

/// Reads the lines once.
///
/// # Errors
/// When there is nothing to read, or it cannot be read.
pub fn read(stack: &Stack, machine: &dyn Machine, wanted: &Wanted) -> Result<Read, LogsError> {
    let containers = containers(stack, machine, wanted)?;
    let settings = settings(stack, machine)?;
    let since = since(stack, machine, wanted)?;
    let mut read = Read::default();
    let mut groups = Vec::new();
    for container in &containers {
        let lines = lines_of(
            machine,
            &settings,
            container,
            wanted.tail(),
            since.as_deref(),
        )?;
        if lines.len() >= usize::try_from(MOST).unwrap_or(usize::MAX) {
            read.cut.push(container.name.clone());
        }
        groups.extend(groups_of(lines, wanted));
    }
    read.lines = in_order(groups);
    Ok(read)
}

/// Reads the lines and goes on until `tell` answers no. A container that an update replaces is followed by the
/// new one.
///
/// # Errors
/// When there is nothing to read at the start. Later trouble is told, and it goes on.
pub fn follow(
    stack: &Stack,
    machine: &dyn Machine,
    wanted: &Wanted,
    tell: &mut dyn FnMut(Event) -> bool,
) -> Result<(), LogsError> {
    let begin = machine.now().to_string();
    let first = containers(stack, machine, wanted)?;
    let since = since(stack, machine, wanted)?;
    let mut places: HashMap<String, Place> = first
        .iter()
        .map(|one| (key(one), Place::new(since.clone(), wanted.tail())))
        .collect();
    let mut trouble = None;
    let mut quiet = 0;
    let mut wanted = wanted.clone();
    loop {
        match round(stack, machine, &wanted, &begin, &mut places) {
            Ok(lines) => {
                // The number is for what was there before; of what comes now nothing is left out.
                wanted.lines = None;
                trouble = None;
                quiet = if lines.is_empty() { quiet + 1 } else { 0 };
                for line in lines {
                    if !tell(Event::Line(line)) {
                        return Ok(());
                    }
                }
            }
            Err(error) => {
                quiet += 1;
                let said = error.to_string();
                // Said once, not every two seconds.
                if trouble.as_ref() != Some(&said) && !tell(Event::Trouble(said.clone())) {
                    return Ok(());
                }
                trouble = Some(said);
            }
        }
        if quiet >= QUIET_ROUNDS {
            quiet = 0;
            if !tell(Event::Quiet) {
                return Ok(());
            }
        }
        machine.wait(PAUSE);
    }
}

/// How far a container was read.
struct Place {
    since: Option<String>,
    tail: u32,
    /// The time of the last line, and how many lines have exactly that time.
    last: String,
    same: usize,
}

impl Place {
    fn new(since: Option<String>, tail: u32) -> Self {
        Self {
            since,
            tail,
            last: String::new(),
            same: 0,
        }
    }

    /// Leaves out what was told before: Docker gives the lines of the asked moment again.
    fn fresh(&mut self, lines: Vec<Line>) -> Vec<Line> {
        let mut known = self.same;
        let fresh: Vec<_> = lines
            .into_iter()
            .filter(|line| {
                if line.time == self.last && known > 0 {
                    known -= 1;
                    return false;
                }
                line.time >= self.last
            })
            .collect();
        if let Some(last) = fresh.last() {
            let same = fresh.iter().filter(|line| line.time == last.time).count();
            self.same = if last.time == self.last {
                self.same + same
            } else {
                same
            };
            self.last.clone_from(&last.time);
            self.since = Some(last.time.clone());
            self.tail = MOST;
        }
        fresh
    }
}

fn key(container: &Container) -> String {
    format!("{} {}", container.id, container.name)
}

fn round(
    stack: &Stack,
    machine: &dyn Machine,
    wanted: &Wanted,
    begin: &str,
    places: &mut HashMap<String, Place>,
) -> Result<Vec<Line>, LogsError> {
    // An update can change the settings, and with them what must be hidden.
    let settings = settings(stack, machine)?;
    let mut groups = Vec::new();
    for container in containers(stack, machine, wanted)? {
        let place = places
            .entry(key(&container))
            .or_insert_with(|| Place::new(Some(begin.to_owned()), MOST));
        let lines = lines_of(
            machine,
            &settings,
            &container,
            place.tail,
            place.since.as_deref(),
        )?;
        let lines = place.fresh(lines);
        groups.extend(groups_of(lines, wanted));
    }
    Ok(in_order(groups))
}

fn containers(
    stack: &Stack,
    machine: &dyn Machine,
    wanted: &Wanted,
) -> Result<Vec<Container>, LogsError> {
    let all = compose::containers(stack, machine).map_err(|error| {
        let settings = probe::settings(stack, machine).unwrap_or_default();
        LogsError::Unreadable(message_of(&settings, &error))
    })?;
    if all.is_empty() {
        return Err(LogsError::Nothing);
    }
    let known: BTreeSet<_> = all.iter().map(|one| one.service.as_str()).collect();
    if let Some(name) = wanted
        .services
        .iter()
        .find(|name| !known.contains(name.as_str()))
    {
        return Err(LogsError::NoService {
            name: name.clone(),
            known: known.into_iter().collect::<Vec<_>>().join(", "),
        });
    }
    let mut chosen = all;
    chosen.retain(|one| wanted.services.is_empty() || wanted.services.contains(&one.service));
    Ok(chosen)
}

fn settings(stack: &Stack, machine: &dyn Machine) -> Result<Settings, LogsError> {
    probe::settings(stack, machine).map_err(LogsError::Unreadable)
}

/// The moment as Docker takes it: seconds since 1970.
fn since(
    stack: &Stack,
    machine: &dyn Machine,
    wanted: &Wanted,
) -> Result<Option<String>, LogsError> {
    let seconds = match wanted.since {
        None => return Ok(None),
        Some(Since::Ago(length)) => machine.now().saturating_sub(length.0.as_secs()),
        Some(Since::Update) => {
            History::read(stack, machine)?
                .attempts
                .last()
                .ok_or(LogsError::NoUpdate)?
                .started
        }
    };
    Ok(Some(seconds.to_string()))
}

fn lines_of(
    machine: &dyn Machine,
    settings: &Settings,
    container: &Container,
    tail: u32,
    since: Option<&str>,
) -> Result<Vec<Line>, LogsError> {
    Ok(
        clean_lines(machine, settings, &container.name, tail, since)?
            .into_iter()
            .map(|(time, text)| Line {
                format: 1,
                time,
                service: container.service.clone(),
                container: container.name.clone(),
                text,
                gap: false,
            })
            .collect(),
    )
}

/// The ordered timestamps and cleaned text of one container's lines.
pub(crate) fn clean_lines(
    machine: &dyn Machine,
    settings: &Settings,
    container: &str,
    tail: u32,
    since: Option<&str>,
) -> Result<Vec<(String, String)>, LogsError> {
    let lines = compose::logs(machine, container, tail, since).map_err(|error| {
        LogsError::Unreadable(format!("{container}: {}", message_of(settings, &error)))
    })?;
    Ok(lines
        .iter()
        .map(|line| {
            let (time, text) = line.split_once(' ').unwrap_or((line, ""));
            (time.to_owned(), probe::clean(settings, text))
        })
        .collect())
}

/// The wanted lines of one container: alone, or with their neighbours, which must stay together.
fn groups_of(lines: Vec<Line>, wanted: &Wanted) -> Vec<Vec<Line>> {
    let mut found: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(place, line)| wanted.matches(&line.text).then_some(place))
        .collect();
    if let Some(most) = wanted.lines.and_then(|most| usize::try_from(most).ok()) {
        found.drain(..found.len().saturating_sub(most));
    }
    let around = usize::try_from(wanted.around).unwrap_or(usize::MAX);
    let kept: BTreeSet<usize> = found
        .into_iter()
        .flat_map(|place| {
            place.saturating_sub(around)
                ..=place
                    .saturating_add(around)
                    .min(lines.len().saturating_sub(1))
        })
        .collect();
    let mut groups: Vec<Vec<Line>> = Vec::new();
    let mut before = None;
    for (place, line) in lines.into_iter().enumerate() {
        if !kept.contains(&place) {
            continue;
        }
        let goes_on = around > 0 && before.is_some_and(|before| before + 1 == place);
        match groups.last_mut().filter(|_| goes_on) {
            Some(group) => group.push(line),
            None => groups.push(vec![line]),
        }
        before = Some(place);
    }
    if around > 0 {
        for first in groups.iter_mut().filter_map(|group| group.first_mut()) {
            first.gap = true;
        }
    }
    groups
}

/// Docker writes all times in one length, so their text has the order of the moments.
fn in_order(mut groups: Vec<Vec<Line>>) -> Vec<Line> {
    groups.sort_by(|a, b| {
        let time = |group: &[Line]| group.first().map(|line| line.time.clone());
        time(a).cmp(&time(b))
    });
    let mut lines: Vec<_> = groups.into_iter().flatten().collect();
    if let Some(first) = lines.first_mut() {
        first.gap = false;
    }
    lines
}

/// The names in front of the lines: the service, or the container where a service has several.
#[derive(Debug, Default)]
pub struct Names {
    containers: BTreeMap<String, BTreeSet<String>>,
    wide: usize,
}

impl Names {
    /// Learns the names of these lines, so that they stand in one column.
    pub fn learn<'a>(&mut self, lines: impl IntoIterator<Item = &'a Line>) {
        for line in lines {
            self.containers
                .entry(line.service.clone())
                .or_default()
                .insert(line.container.clone());
        }
        self.wide = self
            .containers
            .iter()
            .flat_map(|(service, containers)| match containers.len() {
                0 | 1 => vec![service.chars().count()],
                _ => containers.iter().map(|one| one.chars().count()).collect(),
            })
            .max()
            .unwrap_or(0);
    }

    /// The line for a person.
    #[must_use]
    pub fn shown(&self, line: &Line, colour: bool) -> String {
        let several = self
            .containers
            .get(&line.service)
            .is_some_and(|containers| containers.len() > 1);
        let name = if several {
            &line.container
        } else {
            &line.service
        };
        line.shown(name, self.wide, colour)
    }
}
