//! The versions that an app made in the panel can go back to, and removing the images of older ones.
//!
//! Listing only reads; going back itself is in [`crate::update`]. It is offered for an app from code and one from an
//! image. The data of a catalogue app is often of no use to an earlier version of its database, and what an own stack
//! needs for an earlier version only its owner knows.

use std::fmt::Write as _;
use std::time::Duration;

use serde::Serialize;
use thiserror::Error;

use crate::build;
use crate::build_source::{self, Source as BuildSource};
use crate::config::Stack;
use crate::history::{Ending, History, HistoryError, Kind};
use crate::image_app;
use crate::machine::Machine;
use crate::probe::{self, message_of};
use crate::report::table;
use crate::restore_points::{self, PointsError, RestorePoint};
use crate::settings::Settings;
use crate::time::utc;
use crate::version::{self, Version};

/// How many versions before the one in use can be gone back to.
pub const EARLIER: usize = 5;
const QUICK: Duration = Duration::from_secs(30);
const REMOVING: Duration = Duration::from_mins(1);

/// Why the versions cannot be listed.
#[derive(Debug, Error)]
pub enum VersionsError {
    /// It is another kind of stack.
    #[error("only an app that was made in the panel from code or from an image goes back to a version you choose; for any other stack, `orcargo rollback` goes back to the version before the last update")]
    NotOffered,
    /// The env file cannot be used.
    #[error("{0}")]
    Settings(String),
    /// Docker does not say which images are here.
    #[error("cannot see which images are here: {0}")]
    Images(String),
    /// What happened before is not known.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// The backups are not known.
    #[error(transparent)]
    Backups(#[from] PointsError),
}

/// A version that ran before the one in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Earlier {
    /// The version.
    pub version: Version,
    /// What the image was built from, when known.
    pub source: Option<BuildSource>,
    /// When it was last started, in seconds since 1970; nothing when that is not written down.
    pub started: Option<u64>,
    /// When the newest backup with its data was made; nothing when there is none.
    pub backup: Option<u64>,
    /// Why nobody can go back to it now; nothing when that can be done.
    pub refused: Option<String>,
}

/// The versions of one app.
#[derive(Debug, Serialize)]
pub struct Versions {
    /// The version of this form.
    pub format: u32,
    /// The version in use, by the env file.
    pub version: Version,
    /// What the version in use was built from, when known.
    pub source: Option<BuildSource>,
    /// Whether Orcargo makes backups of the data, so there is a choice about it.
    pub data: bool,
    /// Why nobody can go back now, whatever the version; nothing when that can be done.
    pub blocked: Option<String>,
    /// The versions before, the last one that ran first.
    pub earlier: Vec<Earlier>,
    /// The newest backup with the data of each of them.
    #[serde(skip)]
    pub(crate) backups: Vec<RestorePoint>,
}

/// What ran, the last started first and without `current`. A version that failed is not among them.
fn ran(history: &History, current: &Version) -> Vec<(Version, Option<u64>)> {
    let mut all: Vec<(Version, Option<u64>)> = Vec::new();
    for attempt in &history.attempts {
        // An update began from a version that worked, also when the history does not reach back to its start.
        if attempt.kind == Kind::Update && !all.iter().any(|(version, _)| *version == attempt.from)
        {
            all.push((attempt.from.clone(), None));
        }
        let runs = match attempt.ending {
            Some(Ending::Succeeded) => &attempt.to,
            Some(Ending::Restored) => &attempt.from,
            Some(Ending::Failed) | None => continue,
        };
        all.retain(|(version, _)| version != runs);
        all.push((runs.clone(), attempt.finished));
    }
    all.retain(|(version, _)| version != current);
    all.reverse();
    all
}

/// The versions of the images with this name on this machine.
fn images(
    machine: &dyn Machine,
    settings: &Settings,
    name: &str,
) -> Result<Vec<Version>, VersionsError> {
    let args = ["image", "ls", "--format", "{{.Tag}}", name];
    let said = machine
        .run("docker", &args, QUICK)
        .map_err(|error| VersionsError::Images(error.to_string()))?;
    if !said.success {
        return Err(VersionsError::Images(message_of(settings, &said.stderr)));
    }
    // An image without a tag is `<none>`, which is no version.
    Ok(said
        .stdout
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect())
}

/// Whether it is an app that can go back to a version of choice. Nothing is asked of Docker.
pub(crate) fn offered(stack: &Stack, settings: &Settings) -> bool {
    stack.settings.version_setting.is_some()
        && (build::image_of(settings).is_some() || image_app::made(stack))
}

/// Lists the versions that the app can go back to.
///
/// # Errors
/// Why they are not known, or this stack has none.
pub fn list(stack: &Stack, machine: &dyn Machine) -> Result<Versions, VersionsError> {
    let settings = probe::settings(stack, machine).map_err(VersionsError::Settings)?;
    let name = build::image_of(&settings);
    let setting = stack
        .settings
        .version_setting
        .as_ref()
        .filter(|_| offered(stack, &settings))
        .ok_or(VersionsError::NotOffered)?;
    let current = version::current(&settings, setting)
        .map_err(|error| VersionsError::Settings(error.to_string()))?;
    let history = History::read(stack, machine)?;
    let here = name
        .map(|name| images(machine, &settings, name))
        .transpose()?;
    let data = restore_points::steps(stack).is_some();
    let points = if data {
        restore_points::list(stack, machine)?.backups
    } else {
        Vec::new()
    };
    let mut backups = Vec::new();
    let earlier = ran(&history, &current)
        .into_iter()
        .take(EARLIER)
        .map(|(version, started)| {
            // The newest is the first.
            let backup = points
                .iter()
                .find(|point| point.version.as_ref() == Some(&version));
            backups.extend(backup.cloned());
            let gone = here.as_ref().is_some_and(|here| !here.contains(&version));
            Earlier {
                source: None,
                started,
                backup: backup.map(|point| point.time),
                refused: gone.then(|| {
                    "its image is not on this machine any more, so the code has to be built again"
                        .to_owned()
                }),
                version,
            }
        })
        .collect();
    let mut list = Versions {
        format: 1,
        version: current,
        source: None,
        data,
        blocked: restore_points::unsettled(&history),
        earlier,
        backups,
    };
    if let Some((name, here)) = name.zip(here) {
        read_sources(machine, name, &here, &mut list);
    }
    Ok(list)
}

fn read_sources(machine: &dyn Machine, name: &str, here: &[Version], list: &mut Versions) {
    let found: Vec<_> = std::iter::once((&list.version, &mut list.source))
        .chain(
            list.earlier
                .iter_mut()
                .map(|one| (&one.version, &mut one.source)),
        )
        .filter(|(version, _)| here.contains(version))
        .collect();
    if found.is_empty() {
        return;
    }
    let tags: Vec<_> = found
        .iter()
        .map(|(version, _)| format!("{name}:{version}"))
        .collect();
    // Docker prints one JSON value per argument, including when a label is absent.
    let template = format!(
        r#"{{{{json (index .Config.Labels "{}")}}}}"#,
        build_source::LABEL
    );
    let mut args = vec!["image", "inspect", "--format", &template];
    args.extend(tags.iter().map(String::as_str));
    let Ok(said) = machine.run("docker", &args, QUICK) else {
        return;
    };
    if !said.success || said.stdout.lines().count() != found.len() {
        return;
    }
    for ((_, source), line) in found.into_iter().zip(said.stdout.lines()) {
        if let Ok(label) = serde_json::from_str::<String>(line) {
            *source = BuildSource::from_label(&label);
        }
    }
}

fn made_from(source: Option<&BuildSource>) -> String {
    source.map_or_else(|| "-".to_owned(), BuildSource::text)
}

impl Versions {
    /// The list for a terminal.
    #[must_use]
    pub fn text(&self, color: bool) -> String {
        let mut text = format!("{} is in use.\n", self.version);
        let _: std::fmt::Result = writeln!(text, "Made from: {}", made_from(self.source.as_ref()));
        if self.earlier.is_empty() {
            text.push_str("No other version ran here yet.\n");
            return text;
        }
        let rows: Vec<[String; 4]> = self
            .earlier
            .iter()
            .map(|one| {
                let unknown = || "-".to_owned();
                [
                    one.version.to_string(),
                    one.started.map_or_else(unknown, utc),
                    one.backup.map_or_else(unknown, utc),
                    made_from(one.source.as_ref()),
                ]
            })
            .collect();
        let mut shown = vec![vec![
            "Earlier",
            "Last started",
            "Its data, from a backup",
            "Made from",
        ]];
        shown.extend(
            rows.iter()
                .map(|row| row.iter().map(String::as_str).collect()),
        );
        text.push('\n');
        text.push_str(&table(&shown, color, None));
        text.push('\n');
        if let Some(why) = &self.blocked {
            let _: std::fmt::Result = writeln!(text, "Nobody can go back now: {why}.");
            return text;
        }
        for one in &self.earlier {
            if let Some(why) = &one.refused {
                let _: std::fmt::Result = writeln!(text, "{}: {why}.", one.version);
            }
        }
        if self.earlier.iter().any(|one| one.refused.is_none()) {
            text.push_str(
                "Go back with `orcargo rollback --to <version>`. Nothing is built again.\n",
            );
        }
        text
    }
}

/// Whether a version is the moment of a build, so that a later one sorts after it.
fn is_moment(version: &str) -> bool {
    version.len() == 15
        && version.bytes().enumerate().all(|(at, byte)| {
            if at == 8 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}

/// Which of the images that are here go. The version in use stays, and the ones before it that can be gone back to. While
/// there are fewer of those than [`EARLIER`], everything stays. A version that never ran goes only when it was built
/// before all that stay: a later one can be waiting to be started.
fn surplus(history: &History, current: &Version, here: Vec<Version>) -> Vec<Version> {
    let ran: Vec<String> = ran(history, current)
        .iter()
        .map(|(version, _)| version.to_string())
        .collect();
    let Some((kept, gone)) = ran.split_at_checked(EARLIER) else {
        return Vec::new();
    };
    let current = current.to_string();
    let first = kept.iter().chain([&current]).min();
    let all_moments = is_moment(&current) && kept.iter().all(|one| is_moment(one));
    here.into_iter()
        .filter(|version| {
            let version = version.to_string();
            let older = all_moments && is_moment(&version) && first.is_some_and(|it| version < *it);
            version != current && !kept.contains(&version) && (gone.contains(&version) || older)
        })
        .collect()
}

/// Removes the images of older versions of an app from code, after an update that ended well under the change lock of
/// the stack. Only images that Orcargo built for this very app go, by name; Docker itself refuses one that a container
/// uses. Answers with what a person is told: what cannot be removed changes nothing about the update.
pub(crate) fn remove_old(stack: &Stack, machine: &dyn Machine, current: &Version) -> Vec<String> {
    let Ok(settings) = probe::settings(stack, machine) else {
        return vec!["No older image was removed: the env file cannot be read.".to_owned()];
    };
    let Some(name) = build::image_of(&settings).filter(|name| build::is_own_name(name)) else {
        return Vec::new();
    };
    let found = History::read(stack, machine)
        .map_err(VersionsError::from)
        .and_then(|history| {
            images(machine, &settings, name).map(|here| surplus(&history, current, here))
        });
    let old = match found {
        Ok(old) => old,
        Err(error) => return vec![format!("No older image was removed: {error}.")],
    };
    let mut lines = Vec::new();
    let mut removed: usize = 0;
    for version in old {
        let image = format!("{name}:{version}");
        let why = match machine.run("docker", &["image", "rm", &image], REMOVING) {
            Ok(said) if said.success => {
                removed = removed.saturating_add(1);
                continue;
            }
            Ok(said) => message_of(&settings, &said.stderr),
            Err(error) => error.to_string(),
        };
        lines.push(format!(
            "The image of the older version {version} could not be removed: {why}"
        ));
    }
    if removed > 0 {
        let images = if removed == 1 { "image" } else { "images" };
        lines.insert(
            0,
            format!(
                "Removed {removed} older {images} of this app: {current} and the {EARLIER} versions before it stay."
            ),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(day: u8) -> Version {
        format!("202612{day:02}-100000").parse().unwrap()
    }

    /// One change after another: what it was, where it led, and how it ended.
    fn history(changes: &[(&str, u8, u8, &str)]) -> History {
        let mut lines = Vec::new();
        for (at, (kind, from, to, ending)) in changes.iter().enumerate() {
            let time = at * 10;
            lines.push(format!(
                r#"{{"event":"started","time":{time},"kind":"{kind}","from":"{}","to":"{}","first":{time},"before":null}}"#,
                moment(*from), moment(*to)
            ));
            lines.push(format!(
                r#"{{"event":"finished","time":{},"ending":"{ending}","message":""}}"#,
                time + 5
            ));
        }
        History::parse(&lines.join("\n"))
    }

    fn days(versions: &[Version]) -> Vec<String> {
        versions
            .iter()
            .map(|version| version.to_string()[6..8].to_owned())
            .collect()
    }

    fn good(last: u8) -> Vec<(&'static str, u8, u8, &'static str)> {
        let mut all = vec![("install", 1, 1, "succeeded")];
        all.extend((2..=last).map(|day| ("update", day - 1, day, "succeeded")));
        all
    }

    #[test]
    fn the_terminal_shows_what_the_versions_were_made_from() {
        let commit = serde_json::json!({"commit": "a".repeat(40), "title": "Add a page"});
        let list = Versions {
            format: 1,
            version: moment(3),
            source: BuildSource::from_label(&commit.to_string()),
            data: false,
            blocked: None,
            earlier: [
                (2, BuildSource::from_label(r#"{"file":"blog.zip"}"#)),
                (1, None),
            ]
            .into_iter()
            .map(|(day, source)| Earlier {
                version: moment(day),
                source,
                started: None,
                backup: None,
                refused: None,
            })
            .collect(),
            backups: Vec::new(),
        };
        let text = list.text(false);
        assert!(text.contains("Made from: aaaaaaa Add a page\n"), "{text}");
        assert!(
            text.lines()
                .any(|line| line.trim_end().ends_with("blog.zip")),
            "{text}"
        );
        let unknown = text
            .lines()
            .find(|line| line.contains("20261201-100000"))
            .unwrap();
        assert!(unknown.trim_end().ends_with('-'), "{text}");
    }

    fn ran_days(history: &History, current: u8) -> Vec<String> {
        let all: Vec<_> = ran(history, &moment(current))
            .into_iter()
            .map(|(version, _)| version)
            .collect();
        days(&all)
    }

    #[test]
    fn what_ran_is_listed_by_its_last_start_without_what_failed() {
        let mut changes = good(3);
        // It never worked, and the version before came back.
        changes.push(("update", 3, 4, "failed"));
        changes.push(("rollback", 4, 3, "succeeded"));
        changes.push(("update", 3, 5, "restored"));
        assert_eq!(ran_days(&history(&changes), 3), ["02", "01"]);
        changes.push(("rollback", 3, 1, "succeeded"));
        assert_eq!(ran_days(&history(&changes), 1), ["03", "02"]);
        // A way back that failed leaves the version that it began from.
        changes.push(("rollback", 1, 2, "restored"));
        assert_eq!(ran_days(&history(&changes), 1), ["03", "02"]);
    }

    #[test]
    fn a_version_from_before_the_history_can_be_gone_back_to() {
        let history = history(&[("update", 1, 2, "succeeded")]);
        assert_eq!(ran(&history, &moment(2)), [(moment(1), None)]);
    }

    #[test]
    fn five_versions_before_the_one_in_use_keep_their_images() {
        let here = |days: std::ops::RangeInclusive<u8>| days.map(moment).collect::<Vec<_>>();
        let old =
            |changes: &[_], current, all| days(&surplus(&history(changes), &moment(current), all));
        assert_eq!(old(&good(6), 6, here(1..=6)), Vec::<String>::new());
        assert_eq!(old(&good(8), 8, here(1..=9)), ["01", "02"]);
        // Fewer than five ran, so also what never worked stays.
        let few = [
            ("install", 3, 3, "succeeded"),
            ("update", 3, 4, "succeeded"),
        ];
        assert_eq!(old(&few, 4, here(1..=4)), Vec::<String>::new());
        // The first version is in use again: what ran later and is not among the last five goes, and nothing by its age.
        let mut back = good(8);
        back.push(("rollback", 8, 1, "succeeded"));
        assert_eq!(old(&back, 1, here(1..=9)), ["02", "03"]);
        // One that never worked goes when all that stay are later, and one that waits for its start stays.
        let mut failed = good(2);
        failed.push(("update", 2, 3, "failed"));
        failed.push(("rollback", 3, 2, "succeeded"));
        failed.push(("update", 2, 4, "succeeded"));
        failed.extend((5..=9).map(|day| ("update", day - 1, day, "succeeded")));
        assert_eq!(old(&failed, 9, here(1..=10)), ["01", "02", "03"]);
    }

    #[test]
    fn only_the_moment_of_a_build_has_an_age() {
        assert!(is_moment("20261230-143012"));
        for other in [
            "2026-12-30",
            "20261230.143012",
            "20261230-14301x",
            "1.0",
            "",
        ] {
            assert!(!is_moment(other), "{other}");
        }
    }
}
