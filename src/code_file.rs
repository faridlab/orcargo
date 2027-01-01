//! Version settings supplied with the code, and the runtime answers carried by its image.

use std::fs::OpenOptions;
use std::io::{self, Read as _};
use std::num::NonZeroU16;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::code_app::{Before, HealthPage};

/// The file at the top of the build context.
pub(crate) const FILE: &str = "orcargo.app.yaml";
/// The image label written by every build.
pub(crate) const LABEL: &str = "io.github.faridlab.orcargo.app";
const MAX: u64 = 64 * 1024;

/// Why the code file cannot be used.
#[derive(Debug, Error)]
pub enum FileError {
    /// The name is a link or does not lead to a regular file.
    #[error("{FILE} must be a regular file, without a symbolic link")]
    NotRegular,
    /// The file is too large.
    #[error("{FILE} must be at most 64 KB")]
    Large,
    /// The file could not be read.
    #[error("cannot read {FILE}: {0}")]
    Read(io::Error),
    /// The document cannot be read as a mapping.
    #[error("{FILE} must be a YAML mapping with version 1")]
    Document,
    /// An answer does not have the required form.
    #[error("{FILE}: give `{0}` {1}")]
    Key(&'static str, &'static str),
    /// The version is newer than this Orcargo understands.
    #[error("{FILE}: version {0} needs a newer Orcargo")]
    Newer(u64),
    /// The answer belongs to the owner of the stack.
    #[error("{FILE}: `{0}` belongs on the server, where the owner sets it")]
    Owner(&'static str),
    /// A key that Orcargo does not understand.
    #[error("{FILE}: unknown key {0:?}")]
    Unknown(String),
    /// A build key that Orcargo does not understand.
    #[error("{FILE}: unknown key in `build`: {0:?}")]
    UnknownBuild(String),
    /// The chosen Dockerfile was not kept as a file inside the copied code.
    #[error("{FILE}: `build.dockerfile` must name a regular file inside the code; check that it exists and is not ignored by .gitignore")]
    MissingDockerfile,
}

/// A relative Dockerfile path made of plain components.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Dockerfile(String);

impl Dockerfile {
    /// The path from the source root.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// A stage of a Dockerfile.
#[derive(Debug, PartialEq, Eq)]
struct Target(String);

/// The command for the image's shell, validated with the rules for a before command.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Start(Before);

impl Start {
    /// The command as written in the code settings.
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The exact arguments in exec-form CMD.
    pub(crate) fn args(&self) -> [&str; 3] {
        ["sh", "-c", self.as_str()]
    }

    /// The Dockerfile instruction Docker commit uses. Exec form leaves shell expansion to sh.
    pub(crate) fn cmd(&self) -> String {
        format!("CMD {}", serde_json::json!(self.args()))
    }
}

/// The port where the application listens.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct Port(NonZeroU16);

/// The validated runtime answers, also for an image built without a file.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Runtime {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) start: Option<Start>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<Port>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) before: Option<Before>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) health: Option<HealthPage>,
}

impl Runtime {
    /// The listening port supplied with the code.
    pub(crate) fn port(&self) -> Option<u16> {
        self.port.as_ref().map(|port| port.0.get())
    }

    /// Reads the answers from the value of the image label.
    pub(crate) fn from_label(label: &str) -> Option<Self> {
        let answers = serde_json::from_str::<Map<String, Value>>(label).ok()?;
        if answers.values().any(Value::is_null) {
            return None;
        }
        let runtime: Self = serde_json::from_str(label).ok()?;
        if let Some(health) = &runtime.health {
            if runtime.port() != Some(health.port()) {
                return None;
            }
        }
        Some(runtime)
    }
}

/// Build and runtime answers from the source file.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CodeFile {
    pub(crate) dockerfile: Option<Dockerfile>,
    target: Option<Target>,
    pub(crate) runtime: Runtime,
}

impl CodeFile {
    /// The stage to build, or an empty argument when Docker chooses it.
    pub(crate) fn target(&self) -> &str {
        self.target.as_ref().map_or("", |target| target.0.as_str())
    }

    /// Which answers were supplied, without showing either command.
    pub(crate) fn summary(&self) -> Option<String> {
        let mut found = Vec::new();
        if self.dockerfile.is_some() {
            found.push("Dockerfile".to_owned());
        }
        if self.target.is_some() {
            found.push("build target".to_owned());
        }
        if self.runtime.start.is_some() {
            found.push("start".to_owned());
        }
        if let Some(port) = &self.runtime.port {
            found.push(format!("port {}", port.0));
        }
        if let Some(health) = &self.runtime.health {
            found.push(format!("health page {}", health.path()));
        }
        if self.runtime.before.is_some() {
            found.push("command before a start".to_owned());
        }
        (!found.is_empty()).then(|| format!("From {FILE}: {}.", found.join(", ")))
    }
}

fn plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"._-".contains(&byte)
}

fn owner(key: &str) -> Option<&'static str> {
    [
        "data",
        "env",
        "variables",
        "secrets",
        "memory",
        "limits",
        "address",
        "addresses",
        "domain",
        "domains",
    ]
    .into_iter()
    .find(|name| *name == key)
}

fn build(value: &Value, file: &mut CodeFile) -> Result<(), FileError> {
    let fields = value
        .as_object()
        .ok_or(FileError::Key("build", "as a mapping"))?;
    for (key, value) in fields {
        match key.as_str() {
            "dockerfile" => {
                let path = value.as_str().filter(|path| {
                    !path.starts_with('-')
                        && path
                            .split('/')
                            .all(|part| !matches!(part, "" | "." | "..") && part.bytes().all(plain))
                });
                let path = path.ok_or(FileError::Key(
                    "build.dockerfile",
                    "as a relative path of letters, digits, dots, underscores, dashes and slashes, without empty parts, dot parts or a leading dash",
                ))?;
                file.dockerfile = Some(Dockerfile(path.to_owned()));
            }
            "target" => {
                let target = value.as_str().filter(|target| {
                    target
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_alphabetic())
                        && target.bytes().all(plain)
                });
                let target = target.ok_or(FileError::Key(
                    "build.target",
                    "as a stage name starting with a letter, using letters, digits, '.', '_' and '-'",
                ))?;
                file.target = Some(Target(target.to_owned()));
            }
            key => {
                return Err(owner(key)
                    .map_or_else(|| FileError::UnknownBuild(key.to_owned()), FileError::Owner))
            }
        }
    }
    Ok(())
}

fn command(value: Value, key: &'static str) -> Result<Before, FileError> {
    if let Value::String(text) = value {
        if let Ok(command) = Before::try_from(text) {
            return Ok(command);
        }
    }
    Err(FileError::Key(
        key,
        "as one nonempty line of at most 1000 characters, without control characters",
    ))
}

fn parse(text: &str) -> Result<CodeFile, FileError> {
    let mut fields: Map<String, Value> =
        serde_saphyr::from_str(text).map_err(|_| FileError::Document)?;
    match fields.remove("version").and_then(|v| v.as_u64()) {
        Some(1) => {}
        Some(newer) if newer > 1 => return Err(FileError::Newer(newer)),
        _ => return Err(FileError::Key("version", "as the number 1")),
    }
    let mut file = CodeFile::default();
    let mut health = None;
    for (key, value) in fields {
        match key.as_str() {
            "build" => build(&value, &mut file)?,
            "start" => file.runtime.start = Some(Start(command(value, "start")?)),
            "before" => file.runtime.before = Some(command(value, "before")?),
            "port" => {
                let port = value
                    .as_u64()
                    .and_then(|port| u16::try_from(port).ok())
                    .and_then(NonZeroU16::new)
                    .ok_or(FileError::Key("port", "as a number from 1 to 65535"))?;
                file.runtime.port = Some(Port(port));
            }
            "health" => health = Some(value),
            key => {
                return Err(
                    owner(key).map_or_else(|| FileError::Unknown(key.to_owned()), FileError::Owner)
                )
            }
        }
    }
    if let Some(health) = health {
        let path = health
            .as_str()
            .filter(|path| path.starts_with('/'))
            .ok_or(FileError::Key("health", "as a path starting with '/'"))?;
        let port = file.runtime.port.as_ref().ok_or(FileError::Key(
            "port",
            "as the port that serves the health page",
        ))?;
        file.runtime.health = Some(HealthPage::try_from(format!("{}{path}", port.0)).map_err(
            |_| {
                FileError::Key(
                    "health",
                    "as a path with at most 200 letters, digits, dots, underscores, tildes, dashes or slashes after the first slash",
                )
            },
        )?);
    }
    Ok(file)
}

/// Reads at most one small regular file from the top of the code.
pub(crate) fn read(root: &Path) -> Result<Option<CodeFile>, FileError> {
    let path = root.join(FILE);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(FileError::Read(error)),
    };
    if !meta.is_file() {
        return Err(FileError::NotRegular);
    }
    if meta.len() > MAX {
        return Err(FileError::Large);
    }
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed();
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .map_err(FileError::Read)?;
    if !file.metadata().map_err(FileError::Read)?.is_file() {
        return Err(FileError::NotRegular);
    }
    let mut bytes = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(FileError::Read)?;
    if !u64::try_from(bytes.len()).is_ok_and(|size| size <= MAX) {
        return Err(FileError::Large);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| FileError::Document)?;
    parse(text).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_only_runtime_answers_in_its_label() {
        let file = parse(
            "version: 1\nbuild:\n  dockerfile: docker/web.Dockerfile\n  target: Web_1-final.dev\n\
             start: ./server --quiet\nport: 3000\nhealth: /health\nbefore: ./migrate\n",
        )
        .unwrap();
        assert_eq!(file.dockerfile.unwrap().as_str(), "docker/web.Dockerfile");
        assert_eq!(file.target.as_ref().unwrap().0, "Web_1-final.dev");
        assert_eq!(
            serde_json::json!(file.runtime),
            serde_json::json!({
                "start": "./server --quiet", "port": 3000, "health": "3000/health",
                "before": "./migrate",
            })
        );
        assert_eq!(
            Runtime::from_label(&serde_json::json!(file.runtime).to_string()),
            Some(file.runtime)
        );
        assert_eq!(
            serde_json::json!(parse("version: 1").unwrap().runtime).to_string(),
            "{}"
        );
    }

    #[test]
    fn the_file_refuses_unsupported_or_malformed_answers_by_key() {
        for (yaml, key) in [
            ("[version, 1]", FILE),
            ("version: [", FILE),
            ("{}", "version"),
            ("version: '1'", "version"),
            ("version: 0", "version"),
            ("version: 2", "newer Orcargo"),
            ("version: 1\nbuild: null", "build"),
            ("version: 1\nbuild: []", "build"),
            ("version: 1\nbuild: {other: do-not-show}", "other"),
            ("version: 1\nother: do-not-show", "other"),
            ("version: 1\nstart: ''", "start"),
            ("version: 1\nstart: null", "start"),
            ("version: 1\nstart: \"a\\nb\"", "start"),
            ("version: 1\nstart: \"a\\x00b\"", "start"),
            ("version: 1\nbefore: \"a\\tb\"", "before"),
            ("version: 1\nbefore: []", "before"),
            ("version: 1\nport: 0", "port"),
            ("version: 1\nport: 65536", "port"),
            ("version: 1\nport: -1", "port"),
            ("version: 1\nport: '3000'", "port"),
            ("version: 1\nhealth: /live", "port"),
            ("version: 1\nport: 3000\nhealth: live", "health"),
            (
                "version: 1\nport: 3000\nhealth: /live?key=do-not-show",
                "health",
            ),
        ] {
            let error = parse(yaml).unwrap_err().to_string();
            assert!(error.contains(key), "{yaml}: {error}");
            assert!(!error.contains("do-not-show"), "{error}");
        }
        for command in ["start", "before"] {
            let long = "x".repeat(1001);
            assert!(parse(&format!("version: 1\n{command}: {long}")).is_err());
        }
        for bad in [
            "", "/a", "-a", "a//b", "a/", "a/.", "../a", "./a", "a b", r"a\b",
        ] {
            let error = parse(&format!("version: 1\nbuild: {{dockerfile: '{bad}'}}")).unwrap_err();
            assert!(error.to_string().contains("build.dockerfile"));
        }
        for bad in ["", "-prod", "9prod", "_prod", "a/b", "a b", "é"] {
            let error = parse(&format!("version: 1\nbuild: {{target: '{bad}'}}")).unwrap_err();
            assert!(error.to_string().contains("build.target"));
        }
    }

    #[test]
    fn the_owner_sets_server_answers() {
        for key in [
            "data",
            "env",
            "variables",
            "secrets",
            "memory",
            "limits",
            "address",
            "addresses",
            "domain",
            "domains",
        ] {
            let error = parse(&format!("version: 1\n{key}: do-not-show"))
                .unwrap_err()
                .to_string();
            assert!(error.contains(key) && error.contains("server") && error.contains("owner"));
            assert!(!error.contains("do-not-show"));
        }
    }

    #[test]
    fn a_present_label_has_to_hold_valid_answers() {
        for bad in [
            "",
            "null",
            "[]",
            "{broken",
            r#"{"host":"invented"}"#,
            r#"{"start":null}"#,
            r#"{"port":0}"#,
            r#"{"start":"a\nb"}"#,
            r#"{"health":"3000/ready"}"#,
            r#"{"port":3000,"health":"80/ready"}"#,
        ] {
            assert!(Runtime::from_label(bad).is_none(), "{bad}");
        }
        assert_eq!(Runtime::from_label("{}"), Some(Runtime::default()));
    }
}
