//! The pinned Railpack planner and what Orcargo accepts from its output.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, Read as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use rustix::fs::OFlags;
use serde::Deserialize;
use thiserror::Error;

use crate::code_file::Runtime;
use crate::probe::message_of;
use crate::settings::Settings;

const VERSION: &str = "0.46.2";
/// The program used for planning is also the frontend used to build its plan.
pub(crate) const FRONTEND: &str = "ghcr.io/railwayapp/railpack-frontend:v0.46.2@sha256:89ecf01c32063c9b554e775e6dd47e35bc27f8645edb00350d6ed1caf0585a0a";
const BUILDER: &str = "ghcr.io/railwayapp/railpack-builder:mise-2026.12.12@sha256:630ec001fcbeef021702450f45eae82988b2f303a46a0d2bc8907ad1824f7497";
/// The plan passed to the frontend.
pub(crate) const PLAN: &str = "plan.json";
const INFO: &str = "info.json";
const EXIT: &str = "exit";
/// How its error begins when it knows no language for the code.
const NOT_RECOGNISED: &str = "Railpack could not determine how to build";

/// The exit file lets `BuildKit` export the reason even when Railpack fails.
pub(crate) fn recipe() -> String {
    format!(
        "FROM {BUILDER}\n\
         COPY --from={FRONTEND} /railpack /usr/local/bin/railpack\n\
         COPY . /orcargo-app\n\
         RUN mkdir /out && {{ railpack prepare /orcargo-app --plan-out /out/{PLAN} --info-out /out/{INFO}; echo $? > /out/{EXIT}; }}\n\
         FROM scratch\n\
         COPY --from=0 /out /\n"
    )
}

/// Why Railpack could not be used.
#[derive(Debug, Error)]
pub enum Error {
    /// A different language was found.
    #[error("Orcargo found {0}. Without a Dockerfile it builds Node.js, Python, Go and static sites; add a Dockerfile for others")]
    Unsupported(String),
    /// No language was found.
    #[error("Railpack found no app to build; give Orcargo the folder with the app's code or add a Dockerfile")]
    Nothing,
    /// The app has no command to run.
    #[error("Railpack found no start command; set `start` in `orcargo.app.yaml`")]
    NoStart,
    /// A network error occurred during planning.
    #[error("Railpack could not reach the network while planning; try again")]
    Network,
    /// Railpack itself was killed while planning.
    #[error("Railpack was killed while planning; give the build more memory with --memory")]
    Killed,
    /// Planning failed and may have supplied a diagnostic.
    #[error("Railpack could not plan the app: {0}. Check the code or add a Dockerfile")]
    Planning(String),
    /// An output file could not be read.
    #[error("cannot read Railpack's {0}: {1}. Try again or add a Dockerfile")]
    Read(&'static str, #[source] io::Error),
    /// An output file was not regular.
    #[error("Railpack's {0} must be a regular file. Try again or add a Dockerfile")]
    NotRegular(&'static str),
    /// An output file was too large.
    #[error("Railpack's {0} is too large. Check the code or add a Dockerfile")]
    Large(&'static str),
    /// An output file does not have the expected form.
    #[error("Railpack gave an invalid {0}. Try again or add a Dockerfile")]
    Invalid(&'static str),
}

#[derive(Clone, Copy)]
enum Language {
    Node,
    Python,
    Go,
    Static,
}

impl Language {
    fn from_provider(provider: &str) -> Result<Self, Error> {
        match provider {
            "node" => Ok(Self::Node),
            "python" => Ok(Self::Python),
            "golang" => Ok(Self::Go),
            "staticfile" => Ok(Self::Static),
            other => Err(Error::Unsupported(match other {
                "php" => "PHP".to_owned(),
                "ruby" => "Ruby".to_owned(),
                "java" => "Java".to_owned(),
                other => safe(other),
            })),
        }
    }

    fn name_and_package(self) -> (&'static str, &'static str) {
        match self {
            Self::Node => ("Node.js", "node"),
            Self::Python => ("Python", "python"),
            Self::Go => ("Go", "go"),
            Self::Static => ("a static site", ""),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    detected_providers: Option<Vec<String>>,
    resolved_packages: Option<BTreeMap<String, Package>>,
    logs: Option<Vec<Log>>,
    #[serde(default)]
    success: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Package {
    resolved_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Log {
    level: String,
    msg: String,
}

#[derive(Deserialize)]
struct Document {
    deploy: Option<Deploy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Deploy {
    start_command: Option<String>,
}

/// The accepted language, version and planned start, before building the image.
pub(crate) struct Plan {
    language: Language,
    version: Option<String>,
    start: Option<String>,
}

impl Plan {
    /// The command to put into the container before committing, when the plan's own start should change.
    pub(crate) fn start_override(&self, runtime: &Runtime) -> Option<String> {
        if let Some(start) = &runtime.start {
            return Some(start.as_str().to_owned());
        }
        self.start
            .as_deref()
            .filter(|start| serves_files(start))
            // Bash won't exec Caddy with the redirection Railpack adds. Caddy needs Docker's stop signal.
            .map(|start| format!("exec {start}"))
    }

    /// One line for the person who asked for the build.
    pub(crate) fn summary(&self, runtime: &Runtime) -> String {
        let (name, _) = self.language.name_and_package();
        let found = self.version.as_ref().map_or_else(
            || name.to_owned(),
            |version| format!("{name} {}", safe(version)),
        );
        let start = if runtime.start.is_some() {
            ", using start from orcargo.app.yaml".to_owned()
        } else if self.start.as_deref().is_some_and(serves_files) {
            format!(", served on port {}", runtime.port().unwrap_or(80))
        } else {
            self.start.as_deref().map_or_else(String::new, |start| {
                format!(", started with `{}`", safe(start))
            })
        };
        format!(
            "No Dockerfile: Orcargo builds this with Railpack {VERSION}. Found: {found}{start}."
        )
    }
}

/// Whether the plan only serves files with Caddy, as for a static site or the built page of a Node.js app.
fn serves_files(start: &str) -> bool {
    start.starts_with("caddy run ")
}

/// Bounds a line of Railpack output and removes terminal controls.
fn safe(text: &str) -> String {
    message_of(
        &Settings::default(),
        &text.replace(['\u{2028}', '\u{2029}'], "\n"),
    )
}

fn read(folder: &Path, name: &'static str, max: u64) -> Result<Vec<u8>, Error> {
    let path = folder.join(name);
    let failed = |error| Error::Read(name, error);
    if !path.symlink_metadata().map_err(failed)?.is_file() {
        return Err(Error::NotRegular(name));
    }
    let flags = (OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed();
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
        .map_err(failed)?;
    let meta = file.metadata().map_err(failed)?;
    if !meta.is_file() {
        return Err(Error::NotRegular(name));
    }
    if meta.len() > max {
        return Err(Error::Large(name));
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).map_err(failed)?;
    if u64::try_from(bytes.len()).is_ok_and(|size| size <= max) {
        Ok(bytes)
    } else {
        Err(Error::Large(name))
    }
}

/// Reads and checks the output before the image build can start.
pub(crate) fn load(folder: &Path, has_start: bool) -> Result<Plan, Error> {
    let exit = read(folder, EXIT, 16)?;
    let exit = std::str::from_utf8(&exit)
        .map_err(|_| Error::Invalid(EXIT))?
        .trim();
    match exit {
        "75" => return Err(Error::Network),
        "137" => return Err(Error::Killed),
        "0" | "1" => {}
        _ => return Err(Error::Invalid(EXIT)),
    }
    let info = read(folder, INFO, 1024 * 1024)?;
    let (language, version) = judge(exit == "0", &info)?;
    let document = read(folder, PLAN, 4 * 1024 * 1024)?;
    starting(language, version, &document, has_start)
}

/// The last thing that Railpack calls an error, as it wrote it.
fn last_error(info: &Info) -> Option<&str> {
    info.logs
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .rev()
        .find(|log| log.level.eq_ignore_ascii_case("error"))
        .map(|log| log.msg.as_str())
}

fn judge(exited_cleanly: bool, bytes: &[u8]) -> Result<(Language, Option<String>), Error> {
    let info: Info = serde_json::from_slice(bytes).map_err(|_| Error::Invalid(INFO))?;
    let mut languages = info
        .detected_providers
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(String::as_str)
        .map(Language::from_provider);
    let Some(language) = languages.next().transpose()? else {
        // Without a language its own error names every one that Railpack knows. Any other error says what is wrong.
        return Err(match last_error(&info) {
            Some(message) if !message.starts_with(NOT_RECOGNISED) => Error::Planning(safe(message)),
            _ => Error::Nothing,
        });
    };
    for other in languages {
        other?;
    }
    if !exited_cleanly || !info.success {
        let last = last_error(&info)
            .map(safe)
            .filter(|line| !line.is_empty())
            .unwrap_or_else(|| "no error details were given".to_owned());
        return Err(Error::Planning(last));
    }
    let (_, package) = language.name_and_package();
    let version = info
        .resolved_packages
        .and_then(|mut packages| packages.remove(package))
        .and_then(|package| package.resolved_version);
    Ok((language, version))
}

fn starting(
    language: Language,
    version: Option<String>,
    bytes: &[u8],
    has_start: bool,
) -> Result<Plan, Error> {
    let doc: Document = serde_json::from_slice(bytes).map_err(|_| Error::Invalid(PLAN))?;
    let start = doc
        .deploy
        .and_then(|deploy| deploy.start_command)
        .filter(|command| !command.trim().is_empty());
    if start.as_ref().is_some_and(|command| command.contains('\0')) {
        return Err(Error::Invalid(PLAN));
    }
    if start.is_none() && !has_start {
        return Err(Error::NoStart);
    }
    Ok(Plan {
        language,
        version,
        start,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_error_is_shown_and_its_text_is_safe() {
        let hostile = format!("\x1b[31m\t\r\x07{}\u{2028}finished", "x".repeat(2_000));
        let info = serde_json::json!({
            "detectedProviders": ["node"],
            "logs": [
                {"Level": "error", "Msg": "an earlier error"},
                {"Level": "error", "Msg": hostile},
                {"Level": "warn", "Msg": "a later warning"},
            ],
        });
        let result = judge(false, &serde_json::to_vec(&info).unwrap());
        let Err(Error::Planning(message)) = result else {
            panic!("planning must fail");
        };
        assert!(!message.contains(char::is_control));
        assert!(!message.contains('\u{2028}'));
        assert!(!message.contains("earlier error") && !message.contains("later warning"));
        assert!(message.ends_with("finished"));
        assert!(message.chars().count() <= 301);
    }

    #[test]
    fn an_error_before_a_language_is_found_is_told() {
        let judged = |message: &str| {
            let info = serde_json::json!({ "success": false, "logs": [{ "Level": "error", "Msg": message }] });
            judge(false, info.to_string().as_bytes()).err().unwrap()
        };
        assert!(matches!(
            judged("Railpack could not determine how to build the app.\n\n- Php\n- Node\n\nThe app contains:\n\n./\n- readme.txt\n\nCheck out the docs"),
            Error::Nothing
        ));
        let broken = judged("error parsing railpack.json");
        assert!(matches!(&broken, Error::Planning(line) if line.contains("railpack.json")));
    }

    #[test]
    fn versions_and_start_commands_are_safe_in_the_summary() {
        let plan = Plan {
            language: Language::Node,
            version: Some(format!("\x1b[31m\n\t{}", "v".repeat(2_000))),
            start: Some(format!("\x07\u{2029}{}", "s".repeat(2_000))),
        };
        let summary = plan.summary(&Runtime::default());
        assert!(!summary.contains(char::is_control));
        assert!(!summary.contains('\u{2029}'));
        assert!(summary.chars().count() < 700);
    }

    #[test]
    fn reports_have_size_limits_and_must_be_regular_files() {
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let folder = std::env::temp_dir().join(format!("orcargo-railpack-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let folder = Scratch(folder);
        let path = |name: &str| folder.0.join(name);
        assert!(matches!(load(&folder.0, false), Err(Error::Read(EXIT, _))));
        std::fs::write(path(EXIT), " ".repeat(17)).unwrap();
        assert!(matches!(load(&folder.0, false), Err(Error::Large(EXIT))));
        std::fs::write(path(EXIT), "0").unwrap();
        std::fs::create_dir(path(INFO)).unwrap();
        assert!(matches!(
            load(&folder.0, false),
            Err(Error::NotRegular(INFO))
        ));
        std::fs::remove_dir(path(INFO)).unwrap();
        std::os::unix::fs::symlink(path(EXIT), path(INFO)).unwrap();
        assert!(matches!(
            load(&folder.0, false),
            Err(Error::NotRegular(INFO))
        ));
        std::fs::remove_file(path(INFO)).unwrap();
        std::fs::write(path(INFO), " ".repeat(1024 * 1024 + 1)).unwrap();
        assert!(matches!(load(&folder.0, false), Err(Error::Large(INFO))));
        std::fs::write(
            path(INFO),
            r#"{"detectedProviders":["node"],"success":true}"#,
        )
        .unwrap();
        assert!(matches!(load(&folder.0, false), Err(Error::Read(PLAN, _))));
        std::fs::write(path(PLAN), " ".repeat(4 * 1024 * 1024 + 1)).unwrap();
        assert!(matches!(load(&folder.0, false), Err(Error::Large(PLAN))));
    }
}
