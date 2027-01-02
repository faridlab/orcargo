//! Alert news and its words for each destination.

use std::time::Duration;

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

use crate::asker::Asker;
use crate::history::{self, Ending, Kind};
use crate::units::Length;
use crate::version::Version;

/// What a watcher can tell its destinations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Notice {
    /// A problem was seen.
    ProblemStarted {
        /// What is wrong.
        label: String,
        /// When it was first seen.
        since: u64,
    },
    /// A problem is over.
    ProblemEnded {
        /// What was wrong.
        label: String,
        /// When it was first seen.
        since: u64,
        /// How many seconds it lasted.
        lasted: u64,
    },
    /// A change finished.
    ChangeEnded(Ended),
    /// A test of delivery.
    Test,
}

/// The facts of a finished change that may be sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Ended {
    /// What was done.
    pub(crate) change: ChangeKind,
    /// How it ended.
    pub(crate) ending: Ending,
    /// The version known to work before the change, if recorded.
    pub(crate) from: Option<Version>,
    /// The version requested, if recorded.
    pub(crate) to: Option<Version>,
    /// Whether the health was verified, if recorded.
    pub(crate) proven: Option<bool>,
    /// The kind of asker, if recorded.
    pub(crate) asked: Option<AskedBy>,
    /// Whether a rollback ran by itself after a failed update.
    pub(crate) by_itself: bool,
    /// When it began.
    pub(crate) started: u64,
    /// When it ended.
    pub(crate) finished: u64,
}

/// The kinds of changes that can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChangeKind {
    /// A version update.
    Update,
    /// A return to an earlier version.
    Rollback,
    /// A first start.
    Install,
    /// A restore from a backup.
    Restore,
    /// A standalone backup.
    Backup,
    /// A build.
    Build,
}

impl ChangeKind {
    fn word(self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Rollback => "rollback",
            Self::Install => "install",
            Self::Restore => "restore",
            Self::Backup => "backup",
            Self::Build => "build",
        }
    }

    fn is_attempt(self) -> bool {
        matches!(self, Self::Update | Self::Rollback | Self::Install)
    }
}

/// Who asked, with no name or account number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AskedBy {
    /// A signed-in person.
    Person,
    /// An API key.
    Key,
    /// A terminal user.
    Terminal,
    /// The key of the web page.
    WebKey,
    /// The backup schedule.
    Schedule,
    /// A new commit.
    Commit,
}

impl AskedBy {
    /// Keeps only the kind of asker.
    #[must_use]
    pub(crate) fn of(asker: &Asker) -> Self {
        match asker {
            Asker::Person { .. } => Self::Person,
            Asker::Key { .. } => Self::Key,
            Asker::Terminal { .. } => Self::Terminal,
            Asker::WebKey => Self::WebKey,
            Asker::Schedule => Self::Schedule,
            Asker::Commit => Self::Commit,
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Person => " (asked by a person)",
            Self::Key | Self::WebKey => " (by a key)",
            Self::Terminal => " (in a terminal)",
            Self::Schedule => " (by the schedule)",
            Self::Commit => " (by a new commit)",
        }
    }
}

/// The first line of a message about this environment.
#[must_use]
pub(crate) fn title(stack: &str, environment: &str) -> String {
    format!("{stack} {environment}")
}

/// Keeps visible ASCII and spaces, replacing every other character with a question mark.
pub(crate) fn printable(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().map(|c| {
        if c == ' ' || c.is_ascii_graphic() {
            c
        } else {
            '?'
        }
    })
}

/// A message this old says when it was written.
pub(crate) const LATE: u64 = 5 * 60;

/// Appends the UTC time once a line is late.
pub(crate) fn dated(text: &str, time: u64, now: u64) -> String {
    if now.saturating_sub(time) > LATE {
        format!("{text} ({})", crate::time::utc(time))
    } else {
        text.to_owned()
    }
}

/// A stable identifier for a mail made from these notice identifiers in order.
pub(crate) fn mail_id(ids: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut hash = Sha256::new();
    for id in ids {
        hash.update(id.as_ref().as_bytes());
        hash.update([0]);
    }
    short_hash(hash)
}

fn short_hash(hash: Sha256) -> String {
    let mut hex = HEXLOWER.encode(&hash.finalize());
    hex.truncate(32);
    hex
}

impl Notice {
    /// The chat line, including the detail for a problem.
    #[must_use]
    pub(crate) fn line(&self, detail: Option<&str>) -> String {
        let detail = detail.unwrap_or_default();
        match self {
            Self::ProblemStarted { label, .. } => format!("🔴 {label}: {detail}"),
            Self::ProblemEnded { label, lasted, .. } => {
                let time = Length(Duration::from_secs(*lasted));
                format!("🟢 {label}: over after {time}; {detail}")
            }
            Self::ChangeEnded(ended) => {
                let mark = match ended.ending {
                    Ending::Succeeded => "✅",
                    Ending::Restored => "⚠️",
                    Ending::Failed => "❌",
                };
                format!("{mark} {}", ended.words())
            }
            Self::Test => "This is a test. Alerts arrive here.".to_owned(),
        }
    }

    /// The printable ASCII line for email and webhooks.
    #[must_use]
    pub(crate) fn plain(&self) -> String {
        let words = match self {
            Self::ProblemStarted { label, .. } => format!("Problem: {label}"),
            Self::ProblemEnded { label, lasted, .. } => {
                let time = Length(Duration::from_secs(*lasted));
                format!("Over after {time}: {label}")
            }
            Self::ChangeEnded(ended) => {
                let mark = match ended.ending {
                    Ending::Succeeded => "OK:",
                    Ending::Restored => "WARNING:",
                    Ending::Failed => "FAILED:",
                };
                format!("{mark} {}", ended.words())
            }
            Self::Test => self.line(None),
        };
        printable(&words).collect()
    }

    /// The plain line with the finish time when it predates the look by more than five minutes.
    #[must_use]
    pub(crate) fn plain_at(&self, time: u64) -> String {
        let plain = self.plain();
        if let Self::ChangeEnded(ended) = self {
            dated(&plain, ended.finished, time)
        } else {
            plain
        }
    }

    fn key(&self) -> (&'static str, &str) {
        match self {
            Self::ProblemStarted { label, .. } => ("problem_started", label),
            Self::ProblemEnded { label, .. } => ("problem_ended", label),
            Self::ChangeEnded(ended) => ("change_ended", ended.change.word()),
            Self::Test => ("test", ""),
        }
    }

    /// A fresh delivery identifier, with a fallback if the system cannot supply random bytes.
    #[must_use]
    pub(crate) fn new_id(&self, stack: &str, environment: &str, time: u64) -> String {
        let mut random = [0; 16];
        match getrandom::fill(&mut random) {
            Ok(()) => HEXLOWER.encode(&random),
            Err(_) => self.id(stack, environment, time),
        }
    }

    /// The fallback identifier and the identifier for older queued notices.
    #[must_use]
    pub(crate) fn id(&self, stack: &str, environment: &str, time: u64) -> String {
        let (kind, subject) = self.key();
        let mut hash = Sha256::new();
        for part in [stack, environment, kind, subject] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        hash.update(time.to_string().as_bytes());
        if let Self::ChangeEnded(ended) = self {
            for time in [ended.started, ended.finished] {
                hash.update([0]);
                hash.update(time.to_string().as_bytes());
            }
        }
        short_hash(hash)
    }

    /// The versioned JSON body for a webhook.
    #[must_use]
    pub(crate) fn body(&self, stack: &str, environment: &str, time: u64, id: &str) -> Value {
        let mut fields = Map::from_iter([
            ("format".to_owned(), json!(1)),
            ("kind".to_owned(), json!(self.key().0)),
            ("id".to_owned(), json!(id)),
            ("time".to_owned(), json!(time)),
            ("stack".to_owned(), json!(stack)),
            ("environment".to_owned(), json!(environment)),
            (
                "text".to_owned(),
                json!(format!(
                    "{}: {}",
                    title(stack, environment),
                    self.plain_at(time)
                )),
            ),
        ]);
        match self {
            Self::ProblemStarted { label, since } | Self::ProblemEnded { label, since, .. } => {
                fields.insert("label".to_owned(), json!(label));
                fields.insert("since".to_owned(), json!(since));
                if let Self::ProblemEnded { lasted, .. } = self {
                    fields.insert("lasted".to_owned(), json!(lasted));
                }
            }
            Self::ChangeEnded(ended) => ended.add_fields(&mut fields),
            Self::Test => {}
        }
        Value::Object(fields)
    }
}

impl Ended {
    fn words(&self) -> String {
        let mut words = match self.change {
            ChangeKind::Update => self.attempt_words(Kind::Update),
            ChangeKind::Rollback => self.attempt_words(Kind::Rollback),
            ChangeKind::Install => self.attempt_words(Kind::Install),
            ChangeKind::Restore if self.ending == Ending::Succeeded => {
                "the data was put back to a backup".to_owned()
            }
            ChangeKind::Restore => {
                "putting the data back failed: orcargo status says how things stand".to_owned()
            }
            ChangeKind::Backup if self.ending == Ending::Succeeded => "backup made".to_owned(),
            ChangeKind::Backup => "backup failed".to_owned(),
            ChangeKind::Build => {
                let version = self
                    .to
                    .as_ref()
                    .map_or_else(|| "an unknown version".to_owned(), ToString::to_string);
                format!("build of {version} failed; what ran before still runs")
            }
        };
        if let Some(asked) = self.asked {
            words.push_str(asked.suffix());
        }
        words
    }

    fn attempt_words(&self, kind: Kind) -> String {
        let what = history::change_words(kind, self.from.as_ref(), self.to.as_ref());
        let itself = if self.by_itself { " by itself" } else { "" };
        match self.ending {
            Ending::Succeeded => {
                let health = match self.proven {
                    Some(true) => "; its health was verified",
                    Some(false) => "; its health was not verified",
                    None => "",
                };
                format!("{what}{itself}{health}")
            }
            Ending::Restored => {
                let restored = self
                    .from
                    .as_ref()
                    .map_or_else(|| "the old version".to_owned(), ToString::to_string);
                format!("{what} failed{itself}; {restored} runs again")
            }
            Ending::Failed => format!(
                "{what} failed{itself}; a person must decide: orcargo status says how things stand"
            ),
        }
    }

    fn add_fields(&self, fields: &mut Map<String, Value>) {
        fields.extend([
            ("change".to_owned(), json!(self.change)),
            ("ending".to_owned(), json!(self.ending)),
            ("started".to_owned(), json!(self.started)),
            ("finished".to_owned(), json!(self.finished)),
        ]);
        if self.change.is_attempt() {
            fields.insert("by_itself".to_owned(), json!(self.by_itself));
        }
        if self.change.is_attempt() || self.proven.is_some() {
            fields.insert("proven".to_owned(), json!(self.proven));
        }
        if let Some(from) = &self.from {
            fields.insert("from".to_owned(), json!(from));
        }
        if let Some(to) = &self.to {
            fields.insert("to".to_owned(), json!(to));
        }
        if let Some(asked) = self.asked {
            fields.insert("asked".to_owned(), json!(asked));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(input: &str, time: u64, line: &str, plain: &str, body: &str) {
        let notice: Notice = serde_json::from_str(input).unwrap();
        assert_eq!(notice.line(Some("detail from the program")), line);
        assert_eq!(notice.plain(), plain);
        assert_eq!(
            notice.body(
                "shop",
                "production",
                time,
                &notice.id("shop", "production", time)
            ),
            serde_json::from_str::<Value>(body).unwrap(),
        );
        assert_eq!(
            serde_json::to_value(&notice).unwrap(),
            serde_json::from_str::<Value>(input).unwrap(),
        );
    }

    const CASES: &[(&str, u64, &str, &str, &str)] = &[
        (
            r#"{"problem_started":{"label":"app","since":1800000000}}"#,
            1_800_000_000,
            "🔴 app: detail from the program",
            "Problem: app",
            r#"{"format":1,"kind":"problem_started","id":"2453207e5752d972dd658db4739984c2","time":1800000000,"stack":"shop","environment":"production","label":"app","since":1800000000,"text":"shop production: Problem: app"}"#,
        ),
        (
            r#"{"problem_ended":{"label":"app","since":1800000000,"lasted":600}}"#,
            1_800_000_600,
            "🟢 app: over after 10 minutes; detail from the program",
            "Over after 10 minutes: app",
            r#"{"format":1,"kind":"problem_ended","id":"43c4397c2ed59740389893d85b001804","time":1800000600,"stack":"shop","environment":"production","label":"app","since":1800000000,"lasted":600,"text":"shop production: Over after 10 minutes: app"}"#,
        ),
        (
            r#""test""#,
            1_800_000_000,
            "This is a test. Alerts arrive here.",
            "This is a test. Alerts arrive here.",
            r#"{"format":1,"kind":"test","id":"5672519fe369182d64e18b9488b4de77","time":1800000000,"stack":"shop","environment":"production","text":"shop production: This is a test. Alerts arrive here."}"#,
        ),
        (
            r#"{"change_ended":{"change":"update","ending":"succeeded","from":"1.4.0","to":"1.5.0","proven":true,"asked":"commit","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "✅ update from 1.4.0 to 1.5.0; its health was verified (by a new commit)",
            "OK: update from 1.4.0 to 1.5.0; its health was verified (by a new commit)",
            r#"{"format":1,"kind":"change_ended","id":"845bd377f090b52cb869d00e70b03208","time":1800000060,"stack":"shop","environment":"production","change":"update","ending":"succeeded","from":"1.4.0","to":"1.5.0","proven":true,"asked":"commit","started":1800000000,"finished":1800000055,"by_itself":false,"text":"shop production: OK: update from 1.4.0 to 1.5.0; its health was verified (by a new commit)"}"#,
        ),
        (
            r#"{"change_ended":{"change":"update","ending":"restored","from":"1.4.0","to":"1.5.0","proven":null,"asked":"web_key","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "⚠️ update from 1.4.0 to 1.5.0 failed; 1.4.0 runs again (by a key)",
            "WARNING: update from 1.4.0 to 1.5.0 failed; 1.4.0 runs again (by a key)",
            r#"{"format":1,"kind":"change_ended","id":"845bd377f090b52cb869d00e70b03208","time":1800000060,"stack":"shop","environment":"production","change":"update","ending":"restored","from":"1.4.0","to":"1.5.0","asked":"web_key","started":1800000000,"finished":1800000055,"proven":null,"by_itself":false,"text":"shop production: WARNING: update from 1.4.0 to 1.5.0 failed; 1.4.0 runs again (by a key)"}"#,
        ),
        (
            r#"{"change_ended":{"change":"update","ending":"failed","from":"1.4.0","to":"1.5.0","proven":null,"asked":"person","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "❌ update from 1.4.0 to 1.5.0 failed; a person must decide: orcargo status says how things stand (asked by a person)",
            "FAILED: update from 1.4.0 to 1.5.0 failed; a person must decide: orcargo status says how things stand (asked by a person)",
            r#"{"format":1,"kind":"change_ended","id":"845bd377f090b52cb869d00e70b03208","time":1800000060,"stack":"shop","environment":"production","change":"update","ending":"failed","from":"1.4.0","to":"1.5.0","asked":"person","started":1800000000,"finished":1800000055,"proven":null,"by_itself":false,"text":"shop production: FAILED: update from 1.4.0 to 1.5.0 failed; a person must decide: orcargo status says how things stand (asked by a person)"}"#,
        ),
        (
            r#"{"change_ended":{"change":"rollback","ending":"succeeded","from":"1.5.0","to":"1.4.0","proven":false,"asked":null,"by_itself":true,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "✅ back from 1.5.0 to 1.4.0 by itself; its health was not verified",
            "OK: back from 1.5.0 to 1.4.0 by itself; its health was not verified",
            r#"{"format":1,"kind":"change_ended","id":"290e5330c19362ce3b186ed0c55d3a9e","time":1800000060,"stack":"shop","environment":"production","change":"rollback","ending":"succeeded","from":"1.5.0","to":"1.4.0","proven":false,"started":1800000000,"finished":1800000055,"by_itself":true,"text":"shop production: OK: back from 1.5.0 to 1.4.0 by itself; its health was not verified"}"#,
        ),
        (
            r#"{"change_ended":{"change":"rollback","ending":"restored","from":"1.5.0","to":"1.4.0","proven":null,"asked":null,"by_itself":true,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "⚠️ back from 1.5.0 to 1.4.0 failed by itself; 1.5.0 runs again",
            "WARNING: back from 1.5.0 to 1.4.0 failed by itself; 1.5.0 runs again",
            r#"{"format":1,"kind":"change_ended","id":"290e5330c19362ce3b186ed0c55d3a9e","time":1800000060,"stack":"shop","environment":"production","change":"rollback","ending":"restored","from":"1.5.0","to":"1.4.0","started":1800000000,"finished":1800000055,"proven":null,"by_itself":true,"text":"shop production: WARNING: back from 1.5.0 to 1.4.0 failed by itself; 1.5.0 runs again"}"#,
        ),
        (
            r#"{"change_ended":{"change":"rollback","ending":"failed","from":"1.5.0","to":"1.4.0","proven":null,"asked":"key","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "❌ back from 1.5.0 to 1.4.0 failed; a person must decide: orcargo status says how things stand (by a key)",
            "FAILED: back from 1.5.0 to 1.4.0 failed; a person must decide: orcargo status says how things stand (by a key)",
            r#"{"format":1,"kind":"change_ended","id":"290e5330c19362ce3b186ed0c55d3a9e","time":1800000060,"stack":"shop","environment":"production","change":"rollback","ending":"failed","from":"1.5.0","to":"1.4.0","asked":"key","started":1800000000,"finished":1800000055,"proven":null,"by_itself":false,"text":"shop production: FAILED: back from 1.5.0 to 1.4.0 failed; a person must decide: orcargo status says how things stand (by a key)"}"#,
        ),
        (
            r#"{"change_ended":{"change":"install","ending":"succeeded","from":null,"to":"1.5.0","proven":null,"asked":"terminal","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "✅ first start of 1.5.0 (in a terminal)",
            "OK: first start of 1.5.0 (in a terminal)",
            r#"{"format":1,"kind":"change_ended","id":"b940b9fd855ade96c59d85c631414871","time":1800000060,"stack":"shop","environment":"production","change":"install","ending":"succeeded","to":"1.5.0","asked":"terminal","started":1800000000,"finished":1800000055,"proven":null,"by_itself":false,"text":"shop production: OK: first start of 1.5.0 (in a terminal)"}"#,
        ),
        (
            r#"{"change_ended":{"change":"install","ending":"restored","from":"1.4.0","to":"1.5.0","proven":null,"asked":null,"by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "⚠️ first start of 1.5.0 failed; 1.4.0 runs again",
            "WARNING: first start of 1.5.0 failed; 1.4.0 runs again",
            r#"{"format":1,"kind":"change_ended","id":"b940b9fd855ade96c59d85c631414871","time":1800000060,"stack":"shop","environment":"production","change":"install","ending":"restored","from":"1.4.0","to":"1.5.0","started":1800000000,"finished":1800000055,"proven":null,"by_itself":false,"text":"shop production: WARNING: first start of 1.5.0 failed; 1.4.0 runs again"}"#,
        ),
        (
            r#"{"change_ended":{"change":"install","ending":"failed","from":null,"to":"1.5.0","proven":null,"asked":null,"by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "❌ first start of 1.5.0 failed; a person must decide: orcargo status says how things stand",
            "FAILED: first start of 1.5.0 failed; a person must decide: orcargo status says how things stand",
            r#"{"format":1,"kind":"change_ended","id":"b940b9fd855ade96c59d85c631414871","time":1800000060,"stack":"shop","environment":"production","change":"install","ending":"failed","to":"1.5.0","started":1800000000,"finished":1800000055,"proven":null,"by_itself":false,"text":"shop production: FAILED: first start of 1.5.0 failed; a person must decide: orcargo status says how things stand"}"#,
        ),
        (
            r#"{"change_ended":{"change":"restore","ending":"succeeded","from":null,"to":null,"proven":true,"asked":null,"by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "✅ the data was put back to a backup",
            "OK: the data was put back to a backup",
            r#"{"format":1,"kind":"change_ended","id":"3bfe66df32b2ace01eb8e45f0c873d74","time":1800000060,"stack":"shop","environment":"production","change":"restore","ending":"succeeded","proven":true,"started":1800000000,"finished":1800000055,"text":"shop production: OK: the data was put back to a backup"}"#,
        ),
        (
            r#"{"change_ended":{"change":"restore","ending":"failed","from":null,"to":null,"proven":null,"asked":null,"by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "❌ putting the data back failed: orcargo status says how things stand",
            "FAILED: putting the data back failed: orcargo status says how things stand",
            r#"{"format":1,"kind":"change_ended","id":"3bfe66df32b2ace01eb8e45f0c873d74","time":1800000060,"stack":"shop","environment":"production","change":"restore","ending":"failed","started":1800000000,"finished":1800000055,"text":"shop production: FAILED: putting the data back failed: orcargo status says how things stand"}"#,
        ),
        (
            r#"{"change_ended":{"change":"backup","ending":"failed","from":null,"to":null,"proven":null,"asked":"schedule","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "❌ backup failed (by the schedule)",
            "FAILED: backup failed (by the schedule)",
            r#"{"format":1,"kind":"change_ended","id":"d2bba5adc5f7edec6bf7e909e3e5ad5b","time":1800000060,"stack":"shop","environment":"production","change":"backup","ending":"failed","asked":"schedule","started":1800000000,"finished":1800000055,"text":"shop production: FAILED: backup failed (by the schedule)"}"#,
        ),
        (
            r#"{"change_ended":{"change":"build","ending":"failed","from":null,"to":"1.5.0","proven":null,"asked":"commit","by_itself":false,"started":1800000000,"finished":1800000055}}"#,
            1_800_000_060,
            "❌ build of 1.5.0 failed; what ran before still runs (by a new commit)",
            "FAILED: build of 1.5.0 failed; what ran before still runs (by a new commit)",
            r#"{"format":1,"kind":"change_ended","id":"307cdca8bf60d23542a39d84b3e13df6","time":1800000060,"stack":"shop","environment":"production","change":"build","ending":"failed","to":"1.5.0","asked":"commit","started":1800000000,"finished":1800000055,"text":"shop production: FAILED: build of 1.5.0 failed; what ran before still runs (by a new commit)"}"#,
        ),
    ];

    #[test]
    fn exact_words_and_bodies() {
        for &(input, time, line, plain, body) in CASES {
            check(input, time, line, plain, body);
        }
    }

    #[test]
    fn asker_carries_only_a_kind() {
        for (asker, word) in [
            (
                Asker::Person {
                    id: 12,
                    name: "example person".to_owned(),
                },
                "person",
            ),
            (
                Asker::Key {
                    id: 34,
                    name: "example key".to_owned(),
                    person_id: 12,
                    person: "example person".to_owned(),
                },
                "key",
            ),
            (
                Asker::Terminal {
                    user: "example user".to_owned(),
                    key: Some("example terminal key".to_owned()),
                },
                "terminal",
            ),
            (Asker::WebKey, "web_key"),
            (Asker::Schedule, "schedule"),
            (Asker::Commit, "commit"),
        ] {
            assert_eq!(
                serde_json::to_value(AskedBy::of(&asker)).unwrap(),
                json!(word)
            );
        }
    }

    #[test]
    fn ids_depend_on_each_part_of_the_key() {
        let started = Notice::ProblemStarted {
            label: "app".to_owned(),
            since: 1,
        };
        let same = Notice::ProblemStarted {
            label: "app".to_owned(),
            since: 1,
        };
        let other_label = Notice::ProblemStarted {
            label: "disk".to_owned(),
            since: 1,
        };
        let ended = Notice::ProblemEnded {
            label: "app".to_owned(),
            since: 1,
            lasted: 10,
        };
        let id = started.id("shop", "dev", 11);
        assert_eq!(id.len(), 32);
        assert_eq!(id, same.id("shop", "dev", 11));
        for other in [
            started.id("other", "dev", 11),
            started.id("shop", "prod", 11),
            started.id("shop", "dev", 12),
            other_label.id("shop", "dev", 11),
            ended.id("shop", "dev", 11),
        ] {
            assert_ne!(id, other);
        }
        assert_ne!(started.id("shop", "dev", 11), started.id("sho", "pdev", 11));
    }

    #[test]
    fn change_ids_distinguish_start_and_finish_in_one_look() {
        let id = |started, finished| {
            Notice::ChangeEnded(Ended {
                change: ChangeKind::Update,
                ending: Ending::Failed,
                from: None,
                to: None,
                proven: None,
                asked: None,
                by_itself: false,
                started,
                finished,
            })
            .id("shop", "dev", 42)
        };
        assert_eq!(id(10, 20), id(10, 20));
        assert_ne!(id(10, 20), id(11, 20));
        assert_ne!(id(10, 20), id(10, 21));
    }

    #[test]
    fn plain_removes_controls_and_non_ascii() {
        let notice = Notice::ProblemStarted {
            label: "café\tapp\r\n".to_owned(),
            since: 1,
        };
        assert_eq!(notice.plain(), "Problem: caf??app??");
    }
}
