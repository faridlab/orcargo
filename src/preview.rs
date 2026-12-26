//! Read the source of a GitHub preview from the pull request itself.

use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::machine::{Files, Machine, RunError};
use crate::{image_app, secret, trust};

use std::io;
use std::num::NonZeroU16;

const PROXY_PORT: &str = "8080";

/// A repository on github.com, written as owner/name.
#[derive(Debug)]
pub struct Repository(String);

impl FromStr for Repository {
    type Err = PreviewError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (owner, name) = value.split_once('/').ok_or(PreviewError::Repository)?;
        if owner.is_empty()
            || !owner
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || name.is_empty()
            || matches!(name, "." | "..")
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
        {
            return Err(PreviewError::Repository);
        }
        Ok(Self(value.to_ascii_lowercase()))
    }
}

/// The currently eligible source of a preview.
#[derive(Debug, Serialize)]
pub struct Source {
    format: u8,
    repository: String,
    number: NonZeroU64,
    commit: String,
}

#[derive(Deserialize)]
struct Pull {
    number: NonZeroU64,
    state: String,
    head: Ref,
    base: Ref,
}

#[derive(Deserialize)]
struct Ref {
    sha: String,
    repo: Option<GitHubRepository>,
}

#[derive(Deserialize)]
struct GitHubRepository {
    id: NonZeroU64,
    full_name: String,
}

/// Why a GitHub pull request could not be verified.
#[derive(Debug, Error)]
pub enum PreviewError {
    /// A repository must have exactly one owner and one name.
    #[error("the repository must be a GitHub owner/name")]
    Repository,
    /// GitHub CLI did not start or answer.
    #[error(transparent)]
    Program(#[from] RunError),
    /// GitHub CLI returned an error, possibly containing credentials or settings.
    #[error("GitHub could not read the pull request; check access with gh auth status")]
    Access,
    /// GitHub did not return a usable pull request.
    #[error("GitHub returned an unexpected pull request")]
    Response,
    /// The PR closed between the event and verification.
    #[error("the pull request is closed")]
    Closed,
    /// Preview images may only come from a branch in the base repository.
    #[error("the pull request head must be a branch in the same repository")]
    Fork,
    /// The user did not pin the image by OCI digest.
    #[error("a preview image must be a named Docker image pinned by sha256 digest")]
    Image,
    /// GitHub Actions did not attest the image for this commit.
    #[error("GitHub could not verify the preview image's provenance for the current PR head")]
    Attestation,
    /// The PR advanced during verification.
    #[error("the pull request head changed during image verification")]
    HeadChanged,
    /// Closing must be confirmed by GitHub itself.
    #[error("the pull request is still open")]
    Open,
    /// The private preview files could not be used.
    #[error("the private preview directory or its state could not be used: {0}")]
    File(#[from] io::Error),
    /// The directory or files are writable by others.
    #[error(transparent)]
    Trust(#[from] trust::TrustError),
    /// Another sync for this PR is still running.
    #[error("another command is changing this preview")]
    Busy,
    /// The isolated project name could not be generated.
    #[error(transparent)]
    Random(#[from] secret::SealError),
    /// The preview metadata is invalid.
    #[error("the preview metadata is unreadable")]
    Metadata,
    /// Docker could not apply the generated stack.
    #[error("Docker could not {0} the isolated preview")]
    Docker(&'static str),
    /// Old Docker engines cannot enforce a loopback-only published port.
    #[error("previews need Docker Engine 28 or later for loopback port publishing")]
    DockerVersion,
}

/// Verify the open PR on GitHub and return its current head.
///
/// # Errors
/// If GitHub cannot confirm the pull request is still open and from this repository.
pub fn verify(
    machine: &impl Machine,
    repository: &Repository,
    number: NonZeroU64,
) -> Result<Source, PreviewError> {
    let pull = get(machine, repository, number)?;
    source(repository, number, pull)
}

fn get(
    machine: &impl Machine,
    repository: &Repository,
    number: NonZeroU64,
) -> Result<Pull, PreviewError> {
    let endpoint = format!("/repos/{}/pulls/{number}", repository.0);
    let output = machine.run(
        "gh",
        &[
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            &endpoint,
        ],
        Duration::from_secs(20),
    )?;
    if !output.success {
        return Err(PreviewError::Access);
    }
    let pull: Pull = serde_json::from_str(&output.stdout).map_err(|_| PreviewError::Response)?;
    let base = pull.base.repo.as_ref().ok_or(PreviewError::Response)?;
    if pull.number != number || !base.full_name.eq_ignore_ascii_case(&repository.0) {
        return Err(PreviewError::Response);
    }
    Ok(pull)
}

fn source(repository: &Repository, number: NonZeroU64, pull: Pull) -> Result<Source, PreviewError> {
    let base = pull.base.repo.ok_or(PreviewError::Response)?;
    if pull.number != number || !base.full_name.eq_ignore_ascii_case(&repository.0) {
        return Err(PreviewError::Response);
    }
    if pull.state != "open" {
        return Err(PreviewError::Closed);
    }
    let head = pull.head.repo.ok_or(PreviewError::Fork)?;
    if head.id != base.id || !head.full_name.eq_ignore_ascii_case(&base.full_name) {
        return Err(PreviewError::Fork);
    }
    let commit = pull.head.sha;
    if commit.len() != 40 || !commit.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(PreviewError::Response);
    }
    Ok(Source {
        format: 1,
        repository: repository.0.clone(),
        number,
        commit,
    })
}

/// A digest-pinned image for a preview.
pub struct Image(image_app::Reference);

impl FromStr for Image {
    type Err = PreviewError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if !value.contains("@sha256:") {
            return Err(PreviewError::Image);
        }
        image_app::Reference::try_from(value.to_owned())
            .map(Self)
            .map_err(|_| PreviewError::Image)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct State {
    id: String,
    port: NonZeroU16,
    #[serde(default)]
    closed: bool,
}

/// A directory reserved for preview stacks of one repository.
pub struct Previews<'a> {
    root: PathBuf,
    machine: &'a crate::machine::Local,
    repository: &'a Repository,
}

impl<'a> Previews<'a> {
    /// Open a private directory reserved for this repository.
    ///
    /// # Errors
    /// If the directory cannot be opened or trusted.
    pub fn open(
        directory: &Path,
        machine: &'a crate::machine::Local,
        repository: &'a Repository,
    ) -> Result<Self, PreviewError> {
        let root = std::path::absolute(directory)?;
        kept(machine, &root)?;
        Ok(Self {
            root,
            machine,
            repository,
        })
    }

    /// Start or update this open PR's isolated preview using the image attested for its head.
    ///
    /// # Errors
    /// If GitHub cannot verify the PR and image, or Docker cannot start the preview.
    pub fn start(
        &self,
        number: NonZeroU64,
        image: &Image,
        port: NonZeroU16,
    ) -> Result<String, PreviewError> {
        self.check_docker()?;
        let source = verify(self.machine, self.repository, number)?;
        let uri = format!("oci://{}", image.0.as_str());
        let checked = self.machine.run(
            "gh",
            &[
                "attestation",
                "verify",
                &uri,
                "--repo",
                &self.repository.0,
                "--source-digest",
                &source.commit,
            ],
            Duration::from_mins(2),
        )?;
        if !checked.success {
            return Err(PreviewError::Attestation);
        }
        let directory = self.folder(number)?;
        match self.machine.create_private_folder(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        let _lock = self.lock(&directory, Duration::ZERO)?;
        if verify(self.machine, self.repository, number)?.commit != source.commit {
            return Err(PreviewError::HeadChanged);
        }
        let state = self.state(&directory)?.map_or_else(
            || {
                secret::random::<16>().map(|bytes| State {
                    id: HEXLOWER.encode(&bytes),
                    port,
                    closed: false,
                })
            },
            |old| {
                Ok(State {
                    port,
                    closed: false,
                    ..old
                })
            },
        )?;
        let stack = project(&directory, &state, image.0.as_str());
        let metadata = encode(&state)?;
        let record = directory.join("state.json");
        // Remember the project before starting so a failed start can still be cleaned up.
        if self.machine.exists(&record) {
            self.machine.replace(&record, &metadata)?;
        } else {
            self.machine.create_private(&record, &metadata)?;
        }
        let model = directory.join("compose.json");
        if self.machine.exists(&model) {
            self.machine.replace(&model, &stack)?;
        } else {
            self.machine.create_private(&model, &stack)?;
        }
        self.compose(
            &directory,
            &state,
            &stack,
            &["up", "-d", "--no-build", "--wait", "--wait-timeout", "60"],
            "start",
        )?;
        let address = self.compose(
            &directory,
            &state,
            &stack,
            &["port", "listener", PROXY_PORT],
            "read the loopback port of",
        )?;
        let addr = address
            .trim()
            .parse::<std::net::SocketAddrV4>()
            .map_err(|_| PreviewError::Docker("read the loopback port of"))?;
        if *addr.ip() != std::net::Ipv4Addr::LOCALHOST || addr.port() == 0 {
            return Err(PreviewError::Docker("read the loopback port of"));
        }
        self.machine.append(&directory.join("history.jsonl"), &encode(&json!({
            "time": self.machine.now(), "event": "started", "commit": source.commit, "image": image.0.as_str()
        }))?)?;
        Ok(format!("http://{addr}"))
    }

    /// Remove the generated Docker project once GitHub says the PR is closed.
    ///
    /// # Errors
    /// If the PR is still open, the directory is unsafe or Docker cannot remove the preview.
    pub fn close(&self, number: NonZeroU64) -> Result<(), PreviewError> {
        let directory = self.folder(number)?;
        if !self.machine.exists(&directory) {
            return Ok(());
        }
        let _lock = self.lock(&directory, Duration::from_mins(12))?;
        if get(self.machine, self.repository, number)?.state != "closed" {
            return Err(PreviewError::Open);
        }
        let Some(mut state) = self.state(&directory)? else {
            return Ok(());
        };
        if state.closed {
            return Ok(());
        }
        let stack = project(&directory, &state, "busybox:1.37");
        self.compose(&directory, &state, &stack, &["down"], "remove")?;
        self.machine.append(
            &directory.join("history.jsonl"),
            &encode(&json!({
                "time": self.machine.now(), "event": "closed"
            }))?,
        )?;
        state.closed = true;
        self.machine
            .replace(&directory.join("state.json"), &encode(&state)?)?;
        Ok(())
    }

    fn folder(&self, number: NonZeroU64) -> Result<PathBuf, PreviewError> {
        let (owner, repository) = self
            .repository
            .0
            .split_once('/')
            .ok_or(PreviewError::Repository)?;
        Ok(self.root.join(format!("{owner}.{repository}-{number}")))
    }

    fn lock(&self, directory: &Path, wait: Duration) -> Result<crate::machine::Held, PreviewError> {
        kept(self.machine, directory)?;
        self.machine
            .hold(&directory.join("lock"), wait)?
            .ok_or(PreviewError::Busy)
    }

    fn state(&self, directory: &Path) -> Result<Option<State>, PreviewError> {
        let text = match self.machine.read(&directory.join("state.json")) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let state: State = serde_json::from_str(&text).map_err(|_| PreviewError::Metadata)?;
        if state.id.len() != 32
            || !state
                .id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(PreviewError::Metadata);
        }
        Ok(Some(state))
    }

    fn compose(
        &self,
        directory: &Path,
        state: &State,
        input: &str,
        args: &[&str],
        operation: &'static str,
    ) -> Result<String, PreviewError> {
        let directory = directory.to_str().ok_or(PreviewError::Metadata)?;
        let name = format!("orcargo-preview-{}", state.id);
        let mut all = vec![
            "compose",
            "--project-directory",
            directory,
            "--env-file",
            "/dev/null",
            "-p",
            &name,
            "-f",
            "-",
        ];
        all.extend_from_slice(args);
        let result = self
            .machine
            .feed("docker", &all, input, Duration::from_mins(10))?;
        if result.success {
            Ok(result.stdout)
        } else {
            Err(PreviewError::Docker(operation))
        }
    }

    fn check_docker(&self) -> Result<(), PreviewError> {
        let result = self.machine.run(
            "docker",
            &["version", "--format", "{{.Server.Version}}"],
            Duration::from_secs(15),
        )?;
        if !result.success {
            return Err(PreviewError::Docker("verify the host for"));
        }
        if result
            .stdout
            .trim()
            .split('.')
            .next()
            .and_then(|major| major.parse::<u32>().ok())
            .is_some_and(|major| major >= 28)
        {
            Ok(())
        } else {
            Err(PreviewError::DockerVersion)
        }
    }
}

fn project(directory: &Path, state: &State, image: &str) -> String {
    json!({
        "services": {
            "app": {
                "image": image,
                "security_opt": ["no-new-privileges:true"],
                "labels": {"io.github.faridlab.orcargo.preview": directory.to_string_lossy().replace('$', "$$")},
                "networks": ["private"]
            },
            "listener": {
                "image": crate::gateway::docker::IMAGE,
                "entrypoint": ["caddy"],
                "command": ["reverse-proxy", "--from", format!("http://:{PROXY_PORT}"), "--to", format!("http://app:{}", state.port)],
                "security_opt": ["no-new-privileges:true"],
                "tmpfs": ["/data", "/config"],
                "depends_on": ["app"],
                "networks": ["private", "default"],
                "ports": [format!("127.0.0.1::{PROXY_PORT}")]
            }
        },
        "networks": {"private": {"internal": true}}
    }).to_string()
}

fn kept(machine: &impl Files, path: &Path) -> Result<(), PreviewError> {
    trust::kept(
        path,
        trust::Keeper {
            user: rustix::process::geteuid().as_raw(),
            group: None,
        },
        |path| machine.entry(path),
    )?;
    if machine.entry(path)?.kind != trust::Kind::Folder {
        return Err(PreviewError::Metadata);
    }
    Ok(())
}

fn encode(value: &impl Serialize) -> Result<String, PreviewError> {
    serde_json::to_string(value).map_err(|_| PreviewError::Metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn verifies_open_same_repository_head() -> Result<(), Box<dyn std::error::Error>> {
        let repository = "Example/Shop".parse()?;
        let number = "12".parse()?;
        let commit = "1234567890abcdef1234567890abcdef12345678";
        let answer = |state, id| {
            json!({
                "number": 12,
                "state": state,
                "base": {"repo": {"id": 1, "full_name": "Example/Shop"}, "sha": commit},
                "head": {"repo": {"id": id, "full_name": "Example/Shop"}, "sha": commit}
            })
        };
        let pull = serde_json::from_value(answer("open", 1))?;
        assert_eq!(source(&repository, number, pull)?.commit, commit);
        let pull = serde_json::from_value(answer("closed", 1))?;
        assert!(matches!(
            source(&repository, number, pull),
            Err(PreviewError::Closed)
        ));
        let pull = serde_json::from_value(answer("open", 2))?;
        assert!(matches!(
            source(&repository, number, pull),
            Err(PreviewError::Fork)
        ));
        Ok(())
    }
}
