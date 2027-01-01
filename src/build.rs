//! Building the image of an app from its code, in a builder of Orcargo's own: one container of `BuildKit` with a limit
//! on its memory. `docker build` has no such limit on Docker 27 and older, and one for each step on newer ones,
//! so a build could take the memory of the apps that run.
//!
//! The builder is privileged, as `BuildKit` makes containers itself. It is stopped after every build.

use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::apps::{self, Name};
use crate::asker::Asker;
use crate::build_source::{self, Source as BuildSource, ZipName};
use crate::code_app::{Entries, NAME};
use crate::code_file::{self, CodeFile, Start};
use crate::config::Stack;
use crate::git::{self, GitError};
use crate::history::{self, Attempt, History};
use crate::lock::{self, LockError};
use crate::machine::{Machine, RunError};
use crate::people::Moment;
use crate::probe::message_of;
use crate::railpack;
pub use crate::railpack::Error as RailpackError;
use crate::secret::SealError;
use crate::settings::Settings;
use crate::source::{self, Above, SourceError};
use crate::stacks::Listed;
use crate::store::{AccessError, Change, Store};
use crate::units::Bytes;
use crate::unzip::{self, UnzipError};
use crate::update::{self, Person, UpdateError};
use crate::version::Version;

/// The name of the builder. A machine has one.
const BUILDER: &str = "orcargo-build";
/// `BuildKit` 0.33.1 for every kind of processor.
const IMAGE: &str =
    "moby/buildkit:v0.33.1@sha256:cec9f139f45e93c5c69c60f8b07cfad9f43f4ef6b6a6cd917527fea5ff2e3dea";
/// How the names of the images start that are built here. No other image is ever written over.
const OURS: &str = "orcargo-code/";

const QUICK: Duration = Duration::from_secs(30);
/// Getting the image of `BuildKit` can take long.
const PREPARE: Duration = Duration::from_mins(10);
/// The time one build may take.
const LIMIT: Duration = Duration::from_mins(30);
/// Less than this and `BuildKit` itself has no room.
const SMALLEST: Bytes = Bytes(256_000_000);
/// The time between two looks at whether another build is done.
const TURN: Duration = Duration::from_secs(1);

/// Said by the line below when the time was over.
const TOO_LONG: &str = "orcargo: the time for a build is over";
/// Builds, and ends the build when the time is over by stopping the builder: a build goes on in it after the
/// program that asked for it is gone. The clock must not outlive this line, or it would stop a later build.
const CLOCK: &str = r#"( trap 'kill "$sleep" 2>/dev/null; exit' TERM; sleep "$ORCARGO_BUILD_SECONDS" > /dev/null 2>&1 & sleep=$!
  wait "$sleep" && echo "orcargo: the time for a build is over" && docker buildx stop "$ORCARGO_BUILDER" ) &
clock=$!
trap 'kill "$clock" 2>/dev/null' EXIT
trap 'exit 130' INT TERM HUP
"#;

const BUILD: &str = r#"set -- --label "$ORCARGO_BUILD_LABEL" --label "$ORCARGO_SOURCE_LABEL"
if [ -n "$ORCARGO_BUILD_FILE" ]; then set -- "$@" --file "$ORCARGO_BUILD_FILE"; fi
if [ -n "$ORCARGO_BUILD_TARGET" ]; then set -- "$@" --target "$ORCARGO_BUILD_TARGET"; fi
docker buildx build --builder "$ORCARGO_BUILDER" --load --provenance=false --progress=plain --tag "$ORCARGO_BUILD_IMAGE" "$@" "$ORCARGO_BUILD_SOURCE""#;

// A cached planning failure would keep failing after the network recovered.
const PLAN_BUILD: &str = r#"printf '%s\n' "$ORCARGO_PLAN_RECIPE" |
docker buildx build --builder "$ORCARGO_BUILDER" --no-cache --progress=plain --output "$ORCARGO_PLAN_OUTPUT" --file - "$ORCARGO_BUILD_SOURCE""#;

const RAILPACK_BUILD: &str = r#"docker buildx build --builder "$ORCARGO_BUILDER" --load --provenance=false --progress=plain --tag "$ORCARGO_BUILD_IMAGE" --build-arg "BUILDKIT_SYNTAX=$ORCARGO_RAILPACK_FRONTEND" --build-arg "cache-key=$ORCARGO_RAILPACK_APP" --file "$ORCARGO_BUILD_FILE" "$ORCARGO_BUILD_SOURCE""#;

/// Why there is no new image.
#[derive(Debug, Error)]
pub enum BuildError {
    /// The app does not come from code.
    #[error("{0} was not made from code with `orcargo create`, so there is nothing to build")]
    NotCode(String),
    /// The code cannot be used.
    #[error(transparent)]
    Source(#[from] SourceError),
    /// Railpack could not make a usable plan.
    #[error(transparent)]
    Railpack(#[from] RailpackError),
    /// The zip file cannot be used.
    #[error(transparent)]
    Unzip(#[from] UnzipError),
    /// The code did not come from the Git server.
    #[error(transparent)]
    Git(#[from] GitError),
    /// A file cannot be used.
    #[error("cannot use {path}: {source}")]
    File {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// A lock cannot be used.
    #[error(transparent)]
    Lock(#[from] LockError),
    /// `docker` cannot run.
    #[error(transparent)]
    Run(#[from] RunError),
    /// `docker buildx` is not there.
    #[error("`docker buildx` does not work here, and a build needs it (package `docker-buildx-plugin`): {0}")]
    NoBuildx(String),
    /// The builder cannot be made.
    #[error("cannot make the builder: {0}")]
    Builder(String),
    /// The limit makes no sense.
    #[error("a build needs at least {SMALLEST} of memory, and this machine has {0}")]
    Memory(Bytes),
    /// A newer request of the same app waits now.
    #[error("a newer build of this app takes its place")]
    Superseded,
    /// It took too long.
    #[error("the build was stopped: it took more than {} minutes", LIMIT.as_secs() / 60)]
    TooLong,
    /// The person ended it.
    #[error("the build was stopped; nothing of the app changed")]
    Stopped,
    /// A step was killed.
    #[error("the build failed: a step was killed, most likely because it needed more than {0} of memory. Give it more with --memory, or make the step smaller")]
    OutOfMemory(Bytes),
    /// The data folder would hide the code.
    #[error("version {0} is built and cannot be used: {1}. Name another folder with `orcargo build --data`")]
    Data(Version, String),
    /// The Dockerfile did not work.
    #[error("the build failed; what is above says at which step")]
    Failed,
    /// The image's start or the cleanup could not be finished.
    #[error("cannot set the start of the image: {0}")]
    Start(String),
}

/// A name for the images of a new app, which no other app has.
fn new_image() -> Result<String, SealError> {
    let id = crate::secret::random::<8>()?;
    Ok(format!("{OURS}{}", data_encoding::HEXLOWER.encode(&id)))
}

/// Makes the app of this code and adds it to the list. Nothing is built yet.
///
/// # Errors
/// When its files cannot be written, or the panel cannot keep it.
#[allow(
    clippy::too_many_arguments,
    reason = "each is said by the one who asks for the app"
)]
pub fn make(
    store: &mut Store,
    machine: &dyn Machine,
    name: Name,
    version: &Version,
    entries: &Entries,
    by: Option<&Asker>,
    now: Moment,
    allowed: impl FnOnce(&Change<'_>) -> Result<(), AccessError>,
) -> Result<Listed, apps::Error> {
    let draft = entries.draft(&new_image()?, version);
    apps::make_when(store, machine, name, draft.definition(), by, now, allowed)
}

/// The version of a build that is asked for now, such as `20261230-143012`: later ones sort after it.
#[must_use]
pub fn version_at(now: u64) -> Option<Version> {
    let time = crate::time::utc(now);
    let time = time.strip_suffix("+00")?.replace(['-', ':'], "");
    time.replace(' ', "-").parse().ok()
}

/// How much memory a build gets: what was asked for, or half of the machine.
fn memory(machine: &dyn Machine, wanted: Option<Bytes>) -> Result<Bytes, BuildError> {
    let args = ["info", "--format", "{{.MemTotal}}"];
    let output = machine.run("docker", &args, QUICK)?;
    let all = output
        .stdout
        .trim()
        .parse()
        .map(Bytes)
        .map_err(|_| BuildError::Builder(message_of(&Settings::parse(""), &output.stderr)))?;
    let memory = wanted.unwrap_or(Bytes(all.0 / 2));
    if memory < SMALLEST || memory > all {
        return Err(BuildError::Memory(all));
    }
    Ok(memory)
}

/// Makes the builder, or makes it again when its limit or its image is another one. What it kept of earlier builds
/// stays.
fn prepare(machine: &dyn Machine, memory: Bytes) -> Result<(), BuildError> {
    let said = |text: &str| message_of(&Settings::parse(""), text);
    let version = machine.run("docker", &["buildx", "version"], QUICK)?;
    if !version.success {
        return Err(BuildError::NoBuildx(said(&version.stderr)));
    }
    let limit = format!("memory={}", memory.0);
    let swap = format!("memory-swap={}", memory.0);
    let image = format!("image={IMAGE}");
    let there = machine.run("docker", &["buildx", "inspect", BUILDER], QUICK)?;
    if there.success {
        let options = there.stdout.replace('"', "");
        if [&limit, &swap, &image].iter().all(|option| {
            options
                .split_whitespace()
                .any(|word| word == option.as_str())
        }) {
            return Ok(());
        }
        let args = ["buildx", "rm", "--keep-state", "--force", BUILDER];
        machine.run("docker", &args, QUICK)?;
    }
    let mut args = vec!["buildx", "create", "--name", BUILDER];
    args.extend(["--driver", "docker-container"]);
    // Little of the processor when others want it too; all of it when nobody does.
    for option in [&image, &limit, &swap, "cpu-shares=256"] {
        args.extend(["--driver-opt", option]);
    }
    let made = machine.run("docker", &args, PREPARE)?;
    if made.success {
        Ok(())
    } else {
        Err(BuildError::Builder(said(&made.stderr)))
    }
}

/// The copy of the code. It goes away with this.
struct Work(PathBuf);

impl Work {
    /// A new private folder. One that is there belongs to a build that began in the same second.
    fn new(path: PathBuf) -> Result<Self, BuildError> {
        match std::fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => Ok(Self(path)),
            Err(source) => Err(BuildError::File { path, source }),
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        // The next build of the app removes one that stays.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Where the copies of the code stand, by the version that they become.
const WORK: &str = "build-";
/// The file with the newest version of an app that a build was asked for.
const NEXT: &str = "build.next";

/// Where the zip file with the code of a version stands until it is built.
pub(crate) fn zip_file(stack: &Stack, version: &Version) -> PathBuf {
    history::folder(stack).join(format!("{WORK}{version}.zip"))
}

/// A zip file that was sent. It goes away with this.
struct Sent(PathBuf);

impl Drop for Sent {
    fn drop(&mut self) {
        // As above.
        drop(std::fs::remove_file(&self.0));
    }
}

/// Where the code comes from.
#[derive(Debug, Clone, Copy)]
pub enum Code<'a> {
    /// A folder of this machine.
    Folder(&'a Path),
    /// The file at [`zip_file`], which is removed.
    Zip(Option<&'a ZipName>),
    /// The newest commit there.
    Git(&'a git::Source),
}

impl Code<'_> {
    fn copy(
        self,
        stack: &Stack,
        machine: &dyn Machine,
        version: &Version,
        to: &Path,
        person: &mut dyn Person,
    ) -> Result<(source::Taken, Option<CodeFile>, Option<BuildSource>), BuildError> {
        let origin = match self {
            Self::Folder(from) => {
                let (taken, settings) = source::copy_with_settings(from, to, Above::InRepository)?;
                return Ok((taken, settings, None));
            }
            Self::Git(from) => {
                let zip = zip_file(stack, version);
                let fetched = from.fetch(stack, machine, &zip, &mut |line| person.show(line));
                if fetched.is_err() && person.stopped() {
                    return Err(BuildError::Stopped);
                }
                fetched?
            }
            Self::Zip(file) => file.cloned().map(|file| BuildSource::Zip { file }),
        };
        let zip = Sent(zip_file(stack, version));
        let apart = Work::new(history::folder(stack).join(format!("{WORK}{version}-zip")))?;
        let code = unzip::open(&zip.0, &apart.0)?;
        let (taken, settings) = source::copy_with_settings(&code, to, Above::Never)?;
        Ok((taken, settings, origin))
    }
}

/// The name of the images of an app that is built here; nothing for any other stack.
pub(crate) fn image_of(settings: &Settings) -> Option<&str> {
    settings.get(NAME).filter(|name| name.starts_with(OURS))
}

/// Whether a name is one that [`new_image`] gives, and so belongs to one app and nothing else.
pub(crate) fn is_own_name(name: &str) -> bool {
    name.strip_prefix(OURS)
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// Whether the image of this app is built here.
///
/// # Errors
/// When its env file cannot be read.
pub fn is_from_code(stack: &Stack, machine: &dyn Machine) -> Result<bool, BuildError> {
    let Some(env) = stack.settings.env_file.as_ref() else {
        return Ok(false);
    };
    let path = stack.path(env);
    let text = machine
        .read(&path)
        .map_err(|source| BuildError::File { path, source })?;
    Ok(image_of(&Settings::parse(&text)).is_some())
}

/// Whether a version of the app ever ran, so a new one is an update.
///
/// # Errors
/// When the history cannot be read.
pub fn ran(stack: &Stack, machine: &dyn Machine) -> Result<bool, history::HistoryError> {
    let history = History::read(stack, machine)?;
    Ok(history.attempts.iter().any(Attempt::settled))
}

/// Starts a version that was built: as an update when one ran before, else for the first time. The lock of the stack
/// must be held.
///
/// # Errors
/// As an update or a first start.
pub(crate) fn start(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    version: &Version,
) -> Result<(), UpdateError> {
    if ran(stack, machine)? {
        update::update(stack, machine, person, version)
    } else {
        update::install(stack, machine, person, version)
    }
}

/// Whether a newer build of the app was asked for. One from the future is of a clock that was wrong.
fn newer(machine: &dyn Machine, next: &Path, ticket: &str) -> bool {
    let now = version_at(machine.now()).map(|now| now.to_string());
    std::fs::read_to_string(next)
        .is_ok_and(|newest| *newest > *ticket && now.is_none_or(|now| newest <= now))
}

/// Whether this version is still the newest that was asked for, before it is started.
///
/// # Errors
/// When a newer one was asked for while this one was built.
pub(crate) fn still_wanted(
    stack: &Stack,
    machine: &dyn Machine,
    version: &Version,
) -> Result<(), BuildError> {
    let next = history::folder(stack).join(NEXT);
    if newer(machine, &next, &version.to_string()) {
        return Err(BuildError::Superseded);
    }
    Ok(())
}

/// Waits until no other build runs on this machine. Of the builds of one app that wait, only the newest goes on.
fn turn(
    machine: &dyn Machine,
    data: &Path,
    next: &Path,
    version: &Version,
    person: &mut dyn Person,
) -> Result<crate::machine::Held, BuildError> {
    let wrong = |path: &Path| {
        let path = path.to_owned();
        |source| BuildError::File { path, source }
    };
    let ticket = version.to_string();
    // A build that was asked for earlier can get here later, when it had more to copy.
    if newer(machine, next, &ticket) {
        return Err(BuildError::Superseded);
    }
    std::fs::write(next, &ticket).map_err(wrong(next))?;
    let path = data.join("build.lock");
    let mut told = false;
    loop {
        let held = machine.hold(&path, TURN).map_err(wrong(&path))?;
        if std::fs::read_to_string(next).map_err(wrong(next))? != ticket {
            return Err(BuildError::Superseded);
        }
        if person.stopped() {
            return Err(BuildError::Stopped);
        }
        if let Some(held) = held {
            return Ok(held);
        }
        if !told {
            told = true;
            person.show("Another build runs on this machine. This one begins after it.");
        }
    }
}

/// Whether this, in a folder of Orcargo in an app, is the code of a build that runs or was killed.
pub(crate) fn is_work(path: &Path) -> bool {
    let named = |path: Option<&Path>, is: fn(&str) -> bool| {
        path.and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .is_some_and(is)
    };
    named(Some(path), |name| name.starts_with(WORK))
        && named(path.ancestors().nth(2), |name| name == history::FOLDER)
}

/// Removes the copies that earlier builds of this app left behind when they were killed.
fn tidy(folder: &Path, version: &Version) {
    let mine = format!("{WORK}{version}");
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|name| name.starts_with(WORK) && *name < *mine)
        {
            // Only copies, and the next build tries again.
            let path = entry.path();
            drop(if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            });
        }
    }
}

/// Builds the code into this version of the app. Nothing that runs is touched.
///
/// # Errors
/// Why there is no image of this version.
pub fn run(
    stack: &Stack,
    machine: &dyn Machine,
    data: &Path,
    code: Code<'_>,
    version: &Version,
    wanted: Option<Bytes>,
    person: &mut dyn Person,
) -> Result<(), BuildError> {
    let not_code = || BuildError::NotCode(stack.name.clone());
    // It goes away however this ends.
    let _sent = matches!(code, Code::Zip(_) | Code::Git(_)).then(|| Sent(zip_file(stack, version)));
    let env = stack
        .settings
        .env_file
        .as_ref()
        .map(|file| stack.path(file))
        .ok_or_else(not_code)?;
    let text = machine
        .read(&env)
        .map_err(|source| BuildError::File { path: env, source })?;
    let image = image_of(&Settings::parse(&text))
        .map(|name| format!("{name}:{version}"))
        .ok_or_else(not_code)?;
    lock::make_folder(stack)?;
    let folder = history::folder(stack);
    let work = Work::new(folder.join(format!("{WORK}{version}")))?;
    person.changes();
    let (taken, settings, origin) = code.copy(stack, machine, version, &work.0, person)?;
    person.show(&format!(
        "Building version {version}. Files that go along: {}, {}.",
        taken.files,
        Bytes(taken.bytes).with_kilobytes()
    ));
    if !taken.left_out.is_empty() {
        person.show(&format!(
            "Not in the build, as they can hold secrets: {}. Give the app its settings as variables.",
            taken.left_out.join(", ")
        ));
    }
    if let Some(summary) = settings.as_ref().and_then(CodeFile::summary) {
        person.show(&summary);
    }
    let _turn = turn(machine, data, &folder.join(NEXT), version, person)?;
    tidy(&folder, version);
    let memory = memory(machine, wanted)?;
    prepare(machine, memory)?;
    let settings = settings.unwrap_or_default();
    let origin = BuildSource::label(origin.as_ref());
    build_image(machine, &work.0, &image, memory, &settings, &origin, person)?;
    // Files that somebody changed by hand are theirs to get right.
    let data = update::entries(stack, machine)
        .ok()
        .and_then(|said| said.data);
    data.map_or(Ok(()), |data| data.is_not_the_code_of(machine, &image))
        .map_err(|why| BuildError::Data(version.clone(), why))
}

fn build_image(
    machine: &dyn Machine,
    source: &Path,
    image: &str,
    memory: Bytes,
    settings: &CodeFile,
    origin: &str,
    person: &mut dyn Person,
) -> Result<(), BuildError> {
    if settings.dockerfile.is_none() && !source.join(source::DOCKERFILE).is_file() {
        return build_railpack(
            machine,
            source,
            image,
            memory,
            &settings.runtime,
            origin,
            person,
        );
    }
    // A concurrent update must never be able to start the image with its original command.
    let staging = settings
        .runtime
        .start
        .as_ref()
        .map(|_| staging_tag(image))
        .transpose()?;
    let builder = StopBuilder(machine);
    let result = build(
        machine,
        source,
        staging.as_deref().unwrap_or(image),
        memory,
        settings,
        origin,
        person,
    );
    drop(builder);
    let (Some(staging), Some(start)) = (staging, &settings.runtime.start) else {
        return result;
    };
    built_staging(machine, &staging, result, person)?;
    publish_staged(machine, &staging, image, person, || {
        set_start(machine, &staging, start)
    })
}

// Ending the client alone can leave the builder running, even when planning failed.
struct StopBuilder<'a>(&'a dyn Machine);

impl Drop for StopBuilder<'_> {
    fn drop(&mut self) {
        drop(self.0.run("docker", &["buildx", "stop", BUILDER], QUICK));
    }
}

fn build_railpack(
    machine: &dyn Machine,
    source: &Path,
    image: &str,
    memory: Bytes,
    runtime: &code_file::Runtime,
    origin: &str,
    person: &mut dyn Person,
) -> Result<(), BuildError> {
    let builder = StopBuilder(machine);
    let source = absolute(source)?;
    // The local exporter writes in this private folder, outside both Docker contexts.
    let mut work = source.as_os_str().to_os_string();
    work.push("-railpack");
    let work = Work::new(work.into())?;
    let output = work.0.join("out");
    let staging = staging_tag(image)?;
    let (app, _) = image.rsplit_once(':').ok_or(BuildError::Failed)?;
    show_limits(person, memory);
    let begun = Instant::now();
    let plan = plan_railpack(machine, &source, &output, memory, runtime, person)?;
    person.show(&plan.summary(runtime));
    if person.stopped() {
        return Err(BuildError::Stopped);
    }
    let seconds = LIMIT.saturating_sub(begun.elapsed()).as_secs();
    if seconds == 0 {
        return Err(BuildError::TooLong);
    }
    let seconds = seconds.to_string();
    let plan_file = output.join(railpack::PLAN);
    let source = source.to_string_lossy();
    let plan_file = plan_file.to_string_lossy();
    let variables = [
        ("ORCARGO_BUILDER", BUILDER),
        ("ORCARGO_BUILD_IMAGE", &staging),
        ("ORCARGO_BUILD_SOURCE", &*source),
        ("ORCARGO_BUILD_SECONDS", &seconds),
        ("ORCARGO_BUILD_FILE", &*plan_file),
        ("ORCARGO_RAILPACK_FRONTEND", railpack::FRONTEND),
        ("ORCARGO_RAILPACK_APP", app),
    ];
    let built = build_step(machine, RAILPACK_BUILD, &variables, memory, person);
    drop(builder);
    built_staging(machine, &staging, built, person)?;
    publish_staged(machine, &staging, image, person, || {
        let start = plan.start_override(runtime);
        commit_railpack(machine, &staging, runtime, start.as_deref(), origin)
    })
}

fn plan_railpack(
    machine: &dyn Machine,
    source: &Path,
    output: &Path,
    memory: Bytes,
    runtime: &code_file::Runtime,
    person: &mut dyn Person,
) -> Result<railpack::Plan, BuildError> {
    let seconds = LIMIT.as_secs().to_string();
    let recipe = railpack::recipe();
    // Buildx parses --output as CSV, so a comma or quote in a folder name must be escaped.
    let output_path = output.to_string_lossy();
    let export = if output_path.contains([',', '"', '\r', '\n']) {
        format!("type=local,\"dest={}\"", output_path.replace('"', "\"\""))
    } else {
        format!("type=local,dest={output_path}")
    };
    let source = source.to_string_lossy();
    let variables = [
        ("ORCARGO_BUILDER", BUILDER),
        ("ORCARGO_BUILD_SOURCE", &*source),
        ("ORCARGO_BUILD_SECONDS", &seconds),
        ("ORCARGO_PLAN_RECIPE", &recipe),
        ("ORCARGO_PLAN_OUTPUT", &export),
    ];
    build_step(machine, PLAN_BUILD, &variables, memory, person)?;
    match railpack::load(output, runtime.start.is_some()) {
        Err(RailpackError::Killed) => Err(BuildError::OutOfMemory(memory)),
        result => Ok(result?),
    }
}

fn commit_railpack(
    machine: &dyn Machine,
    image: &str,
    runtime: &code_file::Runtime,
    start: Option<&str>,
    origin: &str,
) -> Result<(), BuildError> {
    let json = serde_json::json!(runtime).to_string();
    let label = format!("{}={json}", code_file::LABEL);
    let made_from = format!("{}={origin}", build_source::LABEL);
    let mut options = vec!["--label", label.as_str(), "--label", made_from.as_str()];
    let port = runtime.port().map(|port| format!("PORT={port}"));
    if let Some(port) = &port {
        options.extend(["--env", port.as_str()]);
    }
    // Docker stores the command as one argument to Railpack's bash -c, with no extra quoting.
    let cmd = start.as_slice();
    commit_image(machine, image, &options, cmd, &[])?;
    let config = image_config(machine, image, "read the new image configuration")?;
    for (key, value, description) in [
        (code_file::LABEL, json.as_str(), "app settings"),
        (build_source::LABEL, origin, "build source"),
    ] {
        let saved = config.labels.as_ref().and_then(|labels| labels.get(key));
        if saved.map(String::as_str) != Some(value) {
            return Err(BuildError::Start(format!(
                "Docker did not keep the exact {description} label"
            )));
        }
    }
    if port.is_some_and(|port| !config.env.is_some_and(|env| env.contains(&port))) {
        return Err(BuildError::Start("Docker did not keep PORT".to_owned()));
    }
    if start.is_some()
        && (!config.entrypoint.is_some_and(|entrypoint| {
            entrypoint
                .iter()
                .map(String::as_str)
                .eq(["/bin/bash", "-c"])
        }) || !config
            .cmd
            .iter()
            .map(String::as_str)
            .eq(cmd.iter().copied()))
    {
        return Err(BuildError::Start(
            "Docker did not keep the exact start command".to_owned(),
        ));
    }
    Ok(())
}

fn staging_tag(image: &str) -> Result<String, BuildError> {
    let (name, version) = image.rsplit_once(':').ok_or(BuildError::Failed)?;
    Ok(format!("{name}-start:{version}"))
}

fn built_staging(
    machine: &dyn Machine,
    staging: &str,
    result: Result<(), BuildError>,
    person: &mut dyn Person,
) -> Result<(), BuildError> {
    if result.is_err()
        && docker(
            machine,
            "remove the temporary tag",
            &["image", "rm", "--no-prune", staging],
        )
        .is_err()
    {
        // The failed build may not have loaded an image.
        person.show("The build could not remove its temporary image tag, or no image was loaded.");
    }
    result
}

fn publish_staged(
    machine: &dyn Machine,
    staging: &str,
    image: &str,
    person: &mut dyn Person,
    finish: impl FnOnce() -> Result<(), BuildError>,
) -> Result<(), BuildError> {
    let mut published = false;
    let result = (|| {
        if person.stopped() {
            return Err(BuildError::Stopped);
        }
        finish()?;
        if person.stopped() {
            return Err(BuildError::Stopped);
        }
        // A lost reply can still mean that Docker made the tag.
        published = true;
        docker(
            machine,
            "publish the image",
            &["image", "tag", staging, image],
        )?;
        Ok(())
    })();
    let cleaned = docker(
        machine,
        "remove the temporary tag",
        &["image", "rm", "--no-prune", staging],
    );
    let result = joined(result, cleaned);
    let result = if result.is_ok() && person.stopped() {
        Err(BuildError::Stopped)
    } else {
        result
    };
    if result.is_err() && published {
        return joined(
            result,
            docker(
                machine,
                "remove the version tag",
                &["image", "rm", "--no-prune", image],
            ),
        );
    }
    result
}

fn set_start(machine: &dyn Machine, image: &str, start: &Start) -> Result<(), BuildError> {
    commit_image(
        machine,
        image,
        // Docker keeps the entrypoint of the container when the commit gives an empty one.
        &["--entrypoint", ""],
        &["true"],
        &["--change", &start.cmd()],
    )?;
    let config = image_config(machine, image, "read the new start command")?;
    if config
        .entrypoint
        .is_none_or(|entrypoint| entrypoint.is_empty())
        && config.cmd.iter().map(String::as_str).eq(start.args())
    {
        Ok(())
    } else {
        Err(BuildError::Start(
            "Docker did not keep the exact start command".to_owned(),
        ))
    }
}

fn commit_image(
    machine: &dyn Machine,
    image: &str,
    options: &[&str],
    command: &[&str],
    instructions: &[&str],
) -> Result<(), BuildError> {
    let original = docker(
        machine,
        "read the original image ID",
        &["image", "inspect", "--format", "{{.Id}}", image],
    )?;
    let original = original.trim();
    if !original
        .strip_prefix("sha256:")
        .is_some_and(|id| id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(BuildError::Start(
            "Docker did not give an image ID".to_owned(),
        ));
    }
    let id = crate::secret::random::<8>()
        .map_err(|_| BuildError::Start("cannot name the temporary container".to_owned()))?;
    let name = format!("orcargo-start-{}", data_encoding::HEXLOWER.encode(&id));
    let mut create = vec!["create", "--pull=never", "--name", name.as_str()];
    create.extend_from_slice(options);
    create.push(image);
    create.extend_from_slice(command);
    let changed = docker(machine, "create the temporary container", &create).and_then(|_| {
        let mut commit = vec!["commit"];
        commit.extend_from_slice(instructions);
        commit.extend([name.as_str(), image]);
        let action = if instructions.is_empty() {
            "commit the image configuration"
        } else {
            "commit the start command"
        };
        docker(machine, action, &commit).map(drop)
    });
    // Even a lost reply may have left the named container or changed the tag.
    let removed = docker(
        machine,
        "remove the temporary container",
        &["rm", "-v", &name],
    );
    remove_untagged(machine, original);
    joined(changed, removed)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageConfig {
    entrypoint: Option<Vec<String>>,
    cmd: Vec<String>,
    labels: Option<std::collections::BTreeMap<String, String>>,
    env: Option<Vec<String>>,
}

fn image_config(
    machine: &dyn Machine,
    image: &str,
    action: &str,
) -> Result<ImageConfig, BuildError> {
    let saved = docker(
        machine,
        action,
        &["image", "inspect", "--format", "{{json .Config}}", image],
    )?;
    serde_json::from_str(&saved).map_err(|_| {
        BuildError::Start("Docker did not give the new image configuration".to_owned())
    })
}

fn remove_untagged(machine: &dyn Machine, id: &str) {
    let Ok(tags) = docker(
        machine,
        "read the original image tags",
        &["image", "inspect", "--format", "{{json .RepoTags}}", id],
    ) else {
        return;
    };
    // Docker can remove the last tag when asked to remove an image by ID.
    if serde_json::from_str::<Option<Vec<String>>>(&tags)
        .is_ok_and(|tags| tags.is_none_or(|tags| tags.is_empty()))
    {
        // The classic image store keeps the original while its child is here.
        drop(machine.run("docker", &["image", "rm", "--no-prune", id], QUICK));
    }
}

fn joined<T, U>(
    result: Result<T, BuildError>,
    cleaned: Result<U, BuildError>,
) -> Result<T, BuildError> {
    match (result, cleaned) {
        (Ok(value), Ok(_)) => Ok(value),
        (Err(error), Ok(_)) | (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(cleanup)) => Err(BuildError::Start(format!("{error}; {cleanup}"))),
    }
}

fn docker(machine: &dyn Machine, action: &str, args: &[&str]) -> Result<String, BuildError> {
    let output = machine.run("docker", args, QUICK)?;
    if !output.success {
        // Docker can repeat the command or the image configuration in its error.
        return Err(BuildError::Start(format!("Docker could not {action}")));
    }
    Ok(output.stdout)
}

fn build(
    machine: &dyn Machine,
    source: &Path,
    image: &str,
    memory: Bytes,
    settings: &CodeFile,
    origin: &str,
    person: &mut dyn Person,
) -> Result<(), BuildError> {
    show_limits(person, memory);
    let seconds = LIMIT.as_secs().to_string();
    let source = absolute(source)?;
    let dockerfile = settings
        .dockerfile
        .as_ref()
        .map(|file| source.join(file.as_str()));
    let dockerfile = dockerfile
        .as_deref()
        .map_or_else(|| "".into(), Path::to_string_lossy);
    let source = source.to_string_lossy();
    let label = format!(
        "{}={}",
        code_file::LABEL,
        serde_json::json!(settings.runtime)
    );
    let made_from = format!("{}={origin}", build_source::LABEL);
    let variables = [
        ("ORCARGO_BUILDER", BUILDER),
        ("ORCARGO_BUILD_IMAGE", image),
        ("ORCARGO_BUILD_SOURCE", &*source),
        ("ORCARGO_BUILD_SECONDS", &seconds),
        ("ORCARGO_BUILD_LABEL", &label),
        ("ORCARGO_SOURCE_LABEL", &made_from),
        ("ORCARGO_BUILD_FILE", &*dockerfile),
        ("ORCARGO_BUILD_TARGET", settings.target()),
    ];
    build_step(machine, BUILD, &variables, memory, person)
}

fn show_limits(person: &mut dyn Person, memory: Bytes) {
    person.show(&format!(
        "It gets at most {memory} of memory and {} minutes.",
        LIMIT.as_secs() / 60
    ));
}

fn absolute(source: &Path) -> Result<PathBuf, BuildError> {
    source.canonicalize().map_err(|error| BuildError::File {
        path: source.to_owned(),
        source: error,
    })
}

fn build_step(
    machine: &dyn Machine,
    command: &str,
    variables: &[(&str, &str)],
    memory: Bytes,
    person: &mut dyn Person,
) -> Result<(), BuildError> {
    let (mut late, mut killed) = (false, false);
    let good = machine.step(&format!("{CLOCK}{command}"), variables, &mut |line| {
        late |= line == TOO_LONG;
        killed |= line.contains("exit code: 137") || line.contains("cannot allocate memory");
        if !line.starts_with("View build details:") {
            person.show(line);
        }
    });
    if command != BUILD && late {
        return Err(BuildError::TooLong);
    }
    if command != BUILD && person.stopped() {
        return Err(BuildError::Stopped);
    }
    if good? {
        return Ok(());
    }
    Err(if late {
        BuildError::TooLong
    } else if command == BUILD && person.stopped() {
        BuildError::Stopped
    } else if killed {
        BuildError::OutOfMemory(memory)
    } else if command == PLAN_BUILD {
        RailpackError::Planning("the planning build failed (see its output above)".to_owned())
            .into()
    } else {
        BuildError::Failed
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::{Local, Output};
    use std::cell::RefCell;

    struct Listener {
        said: Vec<String>,
        stops: bool,
        stop_at: Option<&'static str>,
    }

    impl Person for Listener {
        fn asker(&self) -> Option<Asker> {
            None
        }
        fn show(&mut self, line: &str) {
            self.stops |= self.stop_at.is_some_and(|marker| line.contains(marker));
            self.said.push(line.to_owned());
        }
        fn agrees(&mut self, _question: &str) -> bool {
            unreachable!("a build asks nothing")
        }
        fn stopped(&mut self) -> bool {
            self.stops
        }
    }

    fn listener() -> Listener {
        Listener {
            said: Vec::new(),
            stops: false,
            stop_at: None,
        }
    }

    struct Planning {
        exit: &'static str,
        info: Option<String>,
        plan: Option<String>,
        step: (&'static [&'static str], bool),
    }

    impl Planning {
        fn app(provider: &str, package: &str, version: &str, start: Option<&str>) -> Self {
            Self {
                exit: "0",
                info: Some(serde_json::json!({
                    "detectedProviders": [provider], "success": true,
                    "resolvedPackages": { (package): {"name": package, "resolvedVersion": version} },
                }).to_string()),
                plan: Some(serde_json::json!({"deploy": {"startCommand": start}}).to_string()),
                step: (&["planning finished"], true),
            }
        }

        fn write(&self, path: &Path) {
            std::fs::create_dir(path).unwrap();
            std::fs::write(path.join("exit"), self.exit).unwrap();
            for (name, text) in [("info.json", &self.info), (railpack::PLAN, &self.plan)] {
                if let Some(text) = text {
                    std::fs::write(path.join(name), text).unwrap();
                }
            }
        }
    }

    /// A machine whose `docker` answers from here; its files are real.
    struct Pretend {
        files: Local,
        /// What `buildx inspect` says; `None` when there is no builder.
        builder: Option<String>,
        /// The output of the build, and whether it works.
        build: (&'static [&'static str], bool),
        ran: RefCell<Vec<String>>,
        args: RefCell<Vec<Vec<String>>>,
        variables: RefCell<Vec<(String, String)>>,
        fail: Option<&'static str>,
        saved_start: Option<&'static str>,
        keep_parent: bool,
        planning: Option<Planning>,
        /// Which label Docker does not keep as it was given.
        bad_label: Option<&'static str>,
        ready: bool,
    }

    impl Pretend {
        fn new(folder: &Path) -> Self {
            Self {
                files: Local::new(folder.to_owned()),
                builder: None,
                build: (&[], true),
                ran: RefCell::default(),
                args: RefCell::default(),
                variables: RefCell::default(),
                fail: None,
                saved_start: None,
                keep_parent: false,
                planning: None,
                bad_label: None,
                ready: false,
            }
        }

        fn config(&self) -> String {
            if self.planning.is_none() {
                return serde_json::json!({"Entrypoint": [], "Cmd": ["sh", "-c", self.saved_start.unwrap()]}).to_string();
            }
            let calls = self.args.borrow();
            let create = calls
                .iter()
                .find(|args| args.first().is_some_and(|arg| arg == "create"))
                .unwrap();
            let value_of = |flag: &str| {
                create
                    .windows(2)
                    .find(|pair| pair[0] == flag)
                    .map(|pair| pair[1].as_str())
            };
            let mut labels = create
                .windows(2)
                .filter(|pair| pair[0] == "--label")
                .map(|pair| pair[1].split_once('=').unwrap())
                .collect::<std::collections::BTreeMap<_, _>>();
            if let Some(label) = self.bad_label {
                labels.insert(label, "wrong label");
            }
            let cmd = create
                .iter()
                .skip_while(|arg| *arg != "orcargo-code/abc-start:2")
                .nth(1);
            serde_json::json!({
                "Entrypoint": ["/bin/bash", "-c"], "Cmd": [cmd.map_or("original start", String::as_str)],
                "Labels": labels,
                "Env": value_of("--env").into_iter().collect::<Vec<_>>(),
            }).to_string()
        }
    }

    impl Machine for Pretend {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
            self.ran
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            self.args
                .borrow_mut()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect());
            let (success, stdout) = match args {
                [verb, ..] if Some(*verb) == self.fail => (false, String::new()),
                ["image", "rm", "--no-prune", id]
                    if self.keep_parent && *id == image_id().as_str() =>
                {
                    return Ok(Output {
                        success: false,
                        stderr: "image has dependent child images".to_owned(),
                        ..Output::default()
                    });
                }
                ["image", "inspect", "--format", "{{.Id}}", ..] => (true, image_id()),
                ["image", "inspect", "--format", "{{json .RepoTags}}", ..] => {
                    let tags = if self.fail == Some("commit") {
                        r#"["orcargo-code/abc-start:2"]"#
                    } else {
                        "[]"
                    };
                    (true, tags.to_owned())
                }
                ["image", "inspect", "--format", "{{json .Config}}", ..] => (true, self.config()),
                ["info", "--format", "{{json .}}"] if self.ready => (
                    true,
                    r#"{"ServerVersion":"29","MemTotal":8000000000}"#.to_owned(),
                ),
                ["info", ..] => (true, "8000000000\n".to_owned()),
                ["-Pk", ..] => (true, "head\n/dev/a 100 25 75 25% /\n".to_owned()),
                [.., "config", "--format", "json"] => (
                    true,
                    r#"{"name":"blog","services":{"app":{"image":"orcargo-code/abc:1"}}}"#
                        .to_owned(),
                ),
                ["buildx", "inspect", ..] => (
                    self.builder.is_some(),
                    self.builder.clone().unwrap_or_default(),
                ),
                _ => (true, String::new()),
            };
            Ok(Output {
                success,
                stdout,
                stderr: String::new(),
            })
        }
        fn step(
            &self,
            line: &str,
            variables: &[(&str, &str)],
            show: &mut dyn FnMut(&str),
        ) -> Result<bool, RunError> {
            self.variables.borrow_mut().extend(
                variables
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
            );
            let variable = |key: &str| variables.iter().find(|(name, _)| *name == key).unwrap().1;
            if line == format!("{CLOCK}{PLAN_BUILD}") {
                self.ran.borrow_mut().push("plan".to_owned());
                let plan = self.planning.as_ref().unwrap();
                let path = variable("ORCARGO_PLAN_OUTPUT")
                    .strip_prefix("type=local,dest=")
                    .unwrap();
                assert!(!Path::new(path).starts_with(variable("ORCARGO_BUILD_SOURCE")));
                assert_eq!(variable("ORCARGO_BUILDER"), BUILDER);
                assert_eq!(variable("ORCARGO_BUILD_SECONDS"), "1800");
                assert_eq!(variable("ORCARGO_PLAN_RECIPE"), railpack::recipe());
                if plan.step.1 {
                    plan.write(Path::new(path));
                }
                for line in plan.step.0 {
                    show(line);
                }
                return Ok(plan.step.1);
            }
            if self.planning.is_some() {
                assert_eq!(line, format!("{CLOCK}{RAILPACK_BUILD}"));
                assert_eq!(variable("ORCARGO_BUILDER"), BUILDER);
                assert_eq!(variable("ORCARGO_RAILPACK_FRONTEND"), railpack::FRONTEND);
                assert_eq!(variable("ORCARGO_RAILPACK_APP"), "orcargo-code/abc");
                assert!(Path::new(variable("ORCARGO_BUILD_FILE")).is_file());
            } else {
                assert_eq!(line, format!("{CLOCK}{BUILD}"));
            }
            self.ran
                .borrow_mut()
                .push(format!("build {}", variable("ORCARGO_BUILD_IMAGE")));
            for line in self.build.0 {
                show(line);
            }
            Ok(self.build.1)
        }
        fn read(&self, path: &Path) -> std::io::Result<String> {
            self.files.read(path)
        }
        fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
            unreachable!()
        }
        fn replace(&self, _: &Path, _: &str) -> std::io::Result<()> {
            unreachable!("a build changes no file of the app")
        }
        fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
            unreachable!()
        }
        fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
            unreachable!()
        }
        fn append(&self, _: &Path, _: &str) -> std::io::Result<()> {
            assert!(self.ready, "a build writes no history");
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
        fn has_variable(&self, _: &str) -> bool {
            false
        }
        fn locked(&self, _: &Path) -> bool {
            false
        }
        fn wait(&self, _: Duration) {}
        fn exists(&self, path: &Path) -> bool {
            path.exists()
        }
        fn port_in_use(&self, _: &str, _: u16) -> bool {
            false
        }
        fn now(&self) -> u64 {
            0
        }
        fn hold(
            &self,
            path: &Path,
            wait: Duration,
        ) -> std::io::Result<Option<crate::machine::Held>> {
            self.files.hold(path, wait.min(Duration::from_millis(10)))
        }
    }

    fn image_id() -> String {
        format!("sha256:{}", "a".repeat(64))
    }

    #[test]
    fn a_panel_build_reports_the_image_before_checking_and_asks_only_after_an_unsettled_change() {
        use crate::job::{self, Jobs, Order, Origin};
        use crate::text::ProgramText;

        for (name, built, ready, history, question) in [
            ("first", true, true, &[][..], false),
            ("first-again", true, true, &["failed"], false),
            ("update", true, true, &["succeeded"], false),
            ("unsettled", true, true, &["succeeded", "failed"], true),
            ("not-ready", true, false, &[], false),
            ("build-failed", false, true, &[], false),
        ] {
            let folder = Folder::new(name);
            let stack = folder.stack();
            assert!(stack.settings.confirm);
            let who = Asker::Person {
                id: 1,
                name: "ann".to_owned(),
            };
            let order: Order =
                serde_json::from_str(r#"{"do":"build","version":"2","file":"blog.zip"}"#).unwrap();
            let jobs = Jobs::of(&stack);
            let (id, log) = jobs
                .begin(&order.title(), 0, Some(&who), Origin::Panel)
                .unwrap();
            // A regression that asks again can read a reply immediately and fail the test.
            jobs.reply(id, 1, false, None).unwrap();
            let mut events = String::new();
            for (ending, kind) in history.iter().zip(["install", "update"]) {
                let started = serde_json::json!({
                    "event": "started", "time": 1, "kind": kind,
                    "from": "1", "to": "1", "first": 1, "before": null,
                });
                let finished =
                    serde_json::json!({"event":"finished","time":2,"ending":ending,"message":""});
                events += &[started.to_string(), finished.to_string(), String::new()].join("\n");
            }
            if !events.is_empty() {
                std::fs::write(history::folder(&stack).join("history.jsonl"), events).unwrap();
            }
            let worked = history.contains(&"succeeded");
            let zip = crate::unzip::tests::zipped(&[("Dockerfile", "FROM scratch")]);
            std::fs::write(zip_file(&stack, &version("2")), zip).unwrap();
            let machine = Pretend {
                build: (
                    &["#12 done", "View build details: docker-desktop://build"],
                    built,
                ),
                ready,
                ..Pretend::new(&folder.0)
            };
            job::work(&stack, &machine, id, &order, &log).unwrap();
            let job = jobs.read(id).unwrap();
            let lines: Vec<_> = job.lines.iter().map(ProgramText::as_str).collect();
            let reported = lines
                .iter()
                .filter(|line| **line == "Version 2 is built.")
                .count();
            assert_eq!(reported, usize::from(built), "{lines:?}");
            assert!(!lines
                .iter()
                .any(|line| line.starts_with("View build details:")));
            assert_eq!(
                lines.iter().any(|line| line.contains("Go on?")),
                question,
                "{lines:?}"
            );
            let output = lines.join("\n");
            if built {
                assert!(output.contains("#12 done\nVersion 2 is built."), "{output}");
                assert_eq!(output.contains("first start of 2."), ready && !worked);
                assert_eq!(output.contains("from 1 to 2."), ready && worked);
            }
            if built && !ready {
                assert_eq!(
                    job.problem.as_ref().map(ProgramText::as_str),
                    Some(UpdateError::NotReady.to_string().as_str())
                );
            }
            let made_from = format!(r#"{}={{"file":"blog.zip"}}"#, build_source::LABEL);
            assert!(machine
                .variables
                .borrow()
                .contains(&("ORCARGO_SOURCE_LABEL".to_owned(), made_from)));
        }
    }

    #[test]
    fn the_build_passes_both_labels_and_uses_the_chosen_file_and_stage() {
        let folder = Folder::new("code-settings");
        let machine = Pretend::new(&folder.0);
        folder.run(&machine, &mut listener()).unwrap();
        let variable = |name: &str| {
            machine
                .variables
                .borrow()
                .iter()
                .rev()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .clone()
        };
        let label = |json: &str| format!("{}={json}", code_file::LABEL);
        assert_eq!(variable("ORCARGO_BUILD_LABEL"), label("{}"));
        assert_eq!(
            variable("ORCARGO_SOURCE_LABEL"),
            format!("{}={{}}", build_source::LABEL)
        );
        assert_eq!(variable("ORCARGO_BUILD_FILE"), "");
        assert_eq!(variable("ORCARGO_BUILD_TARGET"), "");
        assert!(!machine.ran.borrow().iter().any(|line| line == "plan"));

        std::fs::rename(
            folder.0.join("code/Dockerfile"),
            folder.0.join("code/Webfile"),
        )
        .unwrap();
        std::fs::write(folder.0.join("code").join(code_file::FILE),
            "version: 1\nbuild: {dockerfile: Webfile, target: web}\nbefore: ./migrate\nport: 3000\nhealth: /ready",
        ).unwrap();
        let mut person = listener();
        folder.run(&machine, &mut person).unwrap();
        assert_eq!(
            variable("ORCARGO_BUILD_LABEL"),
            label(r#"{"before":"./migrate","health":"3000/ready","port":3000}"#)
        );
        assert!(variable("ORCARGO_BUILD_FILE").ends_with("/build-2/Webfile"));
        assert_eq!(variable("ORCARGO_BUILD_TARGET"), "web");
        assert!(person
            .said
            .iter()
            .any(|line| line.contains("port 3000, health page /ready, command before a start")));
        let script = format!(
            "docker() {{ printf '%s\\000' \"$@\"; }}\nORCARGO_BUILD_SECONDS=1\n{CLOCK}{BUILD}"
        );
        let output = crate::machine::program("sh")
            .args(["-c", &script])
            .envs(
                machine
                    .variables
                    .borrow()
                    .iter()
                    .map(|(key, value)| (key, value)),
            )
            .output()
            .unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        let args: Vec<_> = stdout.split_terminator('\0').collect();
        assert_eq!(args.iter().filter(|arg| **arg == "--label").count(), 2);
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--label", &variable("ORCARGO_BUILD_LABEL")]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--label", &variable("ORCARGO_SOURCE_LABEL")]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--file", &variable("ORCARGO_BUILD_FILE")]));
        assert!(args.windows(2).any(|pair| pair == ["--target", "web"]));
    }

    #[test]
    fn railpack_builds_the_four_supported_kinds() {
        let folder = Folder::new("railpack-kinds");
        std::fs::remove_file(folder.0.join("code/Dockerfile")).unwrap();
        for (provider, package, version, start, found) in [
            (
                "node",
                "node",
                "26.15.1",
                "npm run start",
                "Node.js 26.15.1, started with `npm run start`",
            ),
            (
                "python",
                "python",
                "3.13.2",
                "python main.py",
                "Python 3.13.2, started with `python main.py`",
            ),
            (
                "golang",
                "go",
                "1.26.0",
                "./out",
                "Go 1.26.0, started with `./out`",
            ),
            (
                "staticfile",
                "caddy",
                "2.10.0",
                "caddy run --config /Caddyfile 2>&1",
                "a static site, served on port 80",
            ),
        ] {
            let machine = Pretend {
                planning: Some(Planning::app(provider, package, version, Some(start))),
                ..Pretend::new(&folder.0)
            };
            let mut person = listener();
            folder.run(&machine, &mut person).unwrap();
            assert!(person.said.contains(&format!(
                "No Dockerfile: Orcargo builds this with Railpack 0.46.2. Found: {found}."
            )));
            let calls = machine.args.borrow();
            let create = calls
                .iter()
                .find(|args| args.first().is_some_and(|arg| arg == "create"))
                .unwrap();
            assert_eq!(
                create[4..9],
                [
                    "--label",
                    &format!("{}={{}}", code_file::LABEL),
                    "--label",
                    &format!("{}={{}}", build_source::LABEL),
                    "orcargo-code/abc-start:2"
                ]
            );
            let command = if provider == "staticfile" {
                vec![format!("exec {start}")]
            } else {
                Vec::new()
            };
            assert_eq!(create[9..], command);
            assert!(calls.iter().any(|args| args
                == &[
                    "image",
                    "tag",
                    "orcargo-code/abc-start:2",
                    "orcargo-code/abc:2"
                ]));
            assert_railpack_clean(&folder, &machine);
        }
    }

    #[test]
    fn railpack_commits_the_exact_label_port_and_start_even_when_no_start_was_found() {
        const START: &str = r#"printf '%s' "$PORT" '\name'; exec ./run "a'b" '\${x}'"#;
        let folder = Folder::new("railpack-start");
        std::fs::remove_file(folder.0.join("code/Dockerfile")).unwrap();
        std::fs::write(
            folder.0.join("code").join(code_file::FILE),
            format!(
                "version: 1\nport: 3000\nstart: {}",
                serde_json::json!(START)
            ),
        )
        .unwrap();
        for planned in [None, Some("caddy run --config /Caddyfile 2>&1")] {
            let machine = Pretend {
                planning: Some(Planning::app("staticfile", "caddy", "2.10.0", planned)),
                ..Pretend::new(&folder.0)
            };
            let mut person = listener();
            folder.run(&machine, &mut person).unwrap();
            assert!(person.said.iter().any(
                |line| line.contains("Found: a static site, using start from orcargo.app.yaml")
            ));
            assert!(!person
                .said
                .iter()
                .any(|line| line.contains("caddy run") || line.contains(START)));
            let expected = format!(
                "{}={}",
                code_file::LABEL,
                serde_json::json!({"port": 3000, "start": START})
            );
            let calls = machine.args.borrow();
            let create = calls
                .iter()
                .find(|args| args.first().is_some_and(|arg| arg == "create"))
                .unwrap();
            let name = &create[3];
            assert_eq!(
                create[4..],
                [
                    "--label",
                    &expected,
                    "--label",
                    &format!("{}={{}}", build_source::LABEL),
                    "--env",
                    "PORT=3000",
                    "orcargo-code/abc-start:2",
                    START
                ]
            );
            assert!(calls
                .iter()
                .any(|args| args == &["commit", name, "orcargo-code/abc-start:2"]));
            assert!(calls.iter().any(|args| args == &["rm", "-v", name]));
            assert_railpack_clean(&folder, &machine);
        }
    }

    #[test]
    fn railpack_does_not_publish_an_image_missing_its_source_label() {
        let folder = Folder::new("railpack-source");
        std::fs::remove_file(folder.0.join("code/Dockerfile")).unwrap();
        let machine = Pretend {
            planning: Some(Planning::app(
                "staticfile",
                "caddy",
                "2.10.0",
                Some("caddy run"),
            )),
            bad_label: Some(build_source::LABEL),
            ..Pretend::new(&folder.0)
        };
        let error = folder.run(&machine, &mut listener()).unwrap_err();
        assert!(
            error.to_string().contains("exact build source label"),
            "{error}"
        );
        assert!(!machine
            .ran
            .borrow()
            .iter()
            .any(|line| line.starts_with("docker image tag ")));
        assert_railpack_clean(&folder, &machine);
    }

    #[test]
    fn railpack_passes_the_recipe_on_stdin_and_the_plan_to_the_frontend() {
        let folder = Folder::new("railpack-args");
        std::fs::remove_file(folder.0.join("code/Dockerfile")).unwrap();
        let machine = Pretend {
            planning: Some(Planning::app(
                "node",
                "node",
                "26.15.1",
                Some("npm run start"),
            )),
            ..Pretend::new(&folder.0)
        };
        folder.run(&machine, &mut listener()).unwrap();
        let variables = machine.variables.borrow();
        let inspect = |command: &str, copy_stdin: &str| {
            let script = format!(
                "docker() {{ {copy_stdin} printf '%s\\000' \"$@\"; }}\nORCARGO_BUILD_SECONDS=1\n{CLOCK}{command}"
            );
            let output = crate::machine::program("sh")
                .args(["-c", &script])
                .envs(variables.iter().map(|(key, value)| (key, value)))
                .output()
                .unwrap();
            assert!(output.status.success());
            (
                String::from_utf8(output.stdout).unwrap(),
                String::from_utf8(output.stderr).unwrap(),
            )
        };
        let (args, recipe) = inspect(PLAN_BUILD, "cat >&2;");
        assert!(args.starts_with("buildx\0build\0--builder\0orcargo-build\0--no-cache\0--progress=plain\0--output\0type=local,dest="));
        assert!(args.contains("/build-2-railpack/out\0--file\0-\0"));
        assert!(args.ends_with("/build-2\0"));
        assert_eq!(recipe.trim(), railpack::recipe().trim());
        assert!(recipe.contains("railpack prepare /orcargo-app --plan-out /out/plan.json --info-out /out/info.json; echo $?"));
        let (args, _) = inspect(RAILPACK_BUILD, "");
        assert!(args.starts_with("buildx\0build\0--builder\0orcargo-build\0--load\0--provenance=false\0--progress=plain\0--tag\0orcargo-code/abc-start:2\0"));
        assert!(args.contains(&format!(
            "--build-arg\0BUILDKIT_SYNTAX={}\0--build-arg\0cache-key=orcargo-code/abc\0",
            railpack::FRONTEND
        )));
        assert!(args.contains("/build-2-railpack/out/plan.json\0"));
        assert!(args.ends_with("/build-2\0"));
        assert!(!args.contains("--label"));
    }

    fn assert_railpack_clean(folder: &Folder, machine: &Pretend) {
        let history = history::folder(&folder.stack());
        assert!(!history.join("build-2").exists());
        assert!(!history.join("build-2-railpack").exists());
        assert_eq!(
            machine
                .ran
                .borrow()
                .iter()
                .filter(|line| *line == "docker buildx stop orcargo-build")
                .count(),
            1
        );
    }

    #[test]
    fn rejected_plans_are_cleaned_up_before_the_image_build() {
        let folder = Folder::new("railpack-rejected");
        std::fs::remove_file(folder.0.join("code/Dockerfile")).unwrap();
        for (exit, info, plan, expected) in [
            (
                "1",
                Some(r#"{"detectedProviders":["php"],"success":false}"#),
                None,
                "Orcargo found PHP",
            ),
            ("1", Some(r#"{"success":false}"#), None, "found no app"),
            (
                "0",
                Some(r#"{"detectedProviders":["node"],"success":true}"#),
                Some(r#"{"deploy":{}}"#),
                "set `start` in `orcargo.app.yaml`",
            ),
            ("75", None, None, "try again"),
            (
                "1",
                Some(
                    r#"{"detectedProviders":["node"],"logs":[{"Level":"error","Msg":"bad settings"}]}"#,
                ),
                None,
                "could not plan the app: bad settings",
            ),
            ("0", None, None, "cannot read Railpack's info.json"),
            ("137", None, None, "more than 4 GB of memory"),
        ] {
            let machine = Pretend {
                planning: Some(Planning {
                    exit,
                    info: info.map(str::to_owned),
                    plan: plan.map(str::to_owned),
                    step: (&[], true),
                }),
                ..Pretend::new(&folder.0)
            };
            let error = folder.run(&machine, &mut listener()).unwrap_err();
            if exit == "137" {
                assert!(matches!(
                    error,
                    BuildError::OutOfMemory(Bytes(4_000_000_000))
                ));
            } else {
                assert!(error.to_string().contains(expected), "{error}");
            }
            assert!(!machine
                .ran
                .borrow()
                .iter()
                .any(|line| line.starts_with("build ")));
            assert_railpack_clean(&folder, &machine);
        }
    }

    #[test]
    fn railpack_cleans_up_after_timeouts_stops_and_image_failures() {
        let folder = Folder::new("railpack-stopped");
        std::fs::remove_file(folder.0.join("code/Dockerfile")).unwrap();
        for (step, stop_at, build, fail, bad_label, staged) in [
            (
                (&[TOO_LONG][..], false),
                None,
                (&[][..], true),
                None,
                false,
                false,
            ),
            (
                (&["exit code: 137"][..], false),
                None,
                (&[][..], true),
                None,
                false,
                false,
            ),
            (
                (&["plan stopped"][..], true),
                Some("plan stopped"),
                (&[][..], true),
                None,
                false,
                false,
            ),
            (
                (&[][..], true),
                Some("build stopped"),
                (&["build stopped"][..], true),
                None,
                false,
                true,
            ),
            (
                (&[][..], true),
                None,
                (&["build failed"][..], false),
                None,
                false,
                true,
            ),
            (
                (&[][..], true),
                None,
                (&[][..], true),
                Some("commit"),
                false,
                true,
            ),
            ((&[][..], true), None, (&[][..], true), None, true, true),
        ] {
            let mut planning = Planning::app("node", "node", "26.15.1", Some("npm run start"));
            planning.step = step;
            let machine = Pretend {
                planning: Some(planning),
                build,
                fail,
                bad_label: bad_label.then_some(code_file::LABEL),
                ..Pretend::new(&folder.0)
            };
            let mut person = Listener {
                stop_at,
                ..listener()
            };
            let error = folder.run(&machine, &mut person).unwrap_err();
            if stop_at.is_some() {
                assert!(matches!(error, BuildError::Stopped), "{error}");
            } else if step.0 == [TOO_LONG] {
                assert!(matches!(error, BuildError::TooLong), "{error}");
            } else if step.0 == ["exit code: 137"] {
                assert!(matches!(error, BuildError::OutOfMemory(_)), "{error}");
            }
            let calls = machine.ran.borrow();
            assert_eq!(
                calls
                    .iter()
                    .any(|line| line == "docker image rm --no-prune orcargo-code/abc-start:2"),
                staged
            );
            assert!(!calls
                .iter()
                .any(|line| line.starts_with("docker image tag ")));
            if fail.is_some() || bad_label {
                assert!(calls
                    .iter()
                    .any(|line| line.starts_with("docker rm -v orcargo-start-")));
            }
            assert_railpack_clean(&folder, &machine);
        }
    }

    #[test]
    fn start_commits_exact_arguments_and_cleans_up_after_a_failure() {
        const START: &str = r#"printf '%s' "$HOME" '\name'; exec ./server "a'b" '\${x}'"#;
        const CMD: &str =
            r#"CMD ["sh","-c","printf '%s' \"$HOME\" '\\name'; exec ./server \"a'b\" '\\${x}'"]"#;
        let folder = Folder::new("start");
        std::fs::write(
            folder.0.join("code").join(code_file::FILE),
            format!("version: 1\nstart: {}", serde_json::json!(START)),
        )
        .unwrap();
        for (failure, kept, keep_parent) in [
            (None, START, false),
            (Some("commit"), START, false),
            (None, "wrong start", false),
            (None, START, true),
        ] {
            let machine = Pretend {
                fail: failure,
                saved_start: Some(kept),
                keep_parent,
                ..Pretend::new(&folder.0)
            };
            let success = folder.run(&machine, &mut listener()).is_ok();
            assert_eq!(success, failure.is_none() && kept == START);
            let calls = machine.args.borrow();
            let has = |wanted: &[&str]| {
                calls
                    .iter()
                    .any(|args| args.iter().map(String::as_str).eq(wanted.iter().copied()))
            };
            let create = calls
                .iter()
                .find(|args| args.first().is_some_and(|arg| arg == "create"))
                .unwrap();
            let [_, _, _, name, _, entrypoint, staging, harmless] = create.as_slice() else {
                panic!("{create:?}")
            };
            assert_eq!((entrypoint.as_str(), harmless.as_str()), ("", "true"));
            assert_eq!(staging, "orcargo-code/abc-start:2");
            assert!(has(&["commit", "--change", CMD, name, staging]));
            assert!(has(&["rm", "-v", name]));
            assert_eq!(
                has(&["image", "rm", "--no-prune", &image_id()]),
                failure.is_none()
            );
            assert!(has(&["image", "rm", "--no-prune", staging]));
            assert_eq!(
                has(&["image", "tag", staging, "orcargo-code/abc:2"]),
                success
            );
        }
    }

    #[test]
    fn a_version_only_file_has_no_summary() {
        let folder = Folder::new("version-only");
        let machine = Pretend::new(&folder.0);
        let mut person = listener();
        std::fs::write(folder.0.join("code").join(code_file::FILE), "version: 1").unwrap();
        folder.run(&machine, &mut person).unwrap();
        assert!(!person
            .said
            .iter()
            .any(|line| line.starts_with("From orcargo.app.yaml:")));
    }

    #[test]
    fn a_stopped_start_override_removes_the_temporary_tag() {
        let folder = Folder::new("stopped-start");
        let machine = Pretend::new(&folder.0);
        std::fs::write(
            folder.0.join("code").join(code_file::FILE),
            "version: 1\nstart: exec ./server",
        )
        .unwrap();
        let file = code_file::read(&folder.0.join("code")).unwrap().unwrap();
        let mut person = listener();
        person.stops = true;
        assert!(matches!(
            publish_staged(
                &machine,
                "orcargo-code/abc-start:2",
                "orcargo-code/abc:2",
                &mut person,
                || set_start(
                    &machine,
                    "orcargo-code/abc-start:2",
                    &file.runtime.start.unwrap()
                )
            ),
            Err(BuildError::Stopped)
        ));
        assert_eq!(
            &*machine.ran.borrow(),
            &["docker image rm --no-prune orcargo-code/abc-start:2"]
        );
    }

    /// A folder with an app and its code.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("orcargo-build-{}-{name}", std::process::id()));
            std::fs::create_dir_all(path.join("code")).unwrap();
            std::fs::create_dir_all(path.join("app")).unwrap();
            std::fs::write(path.join("code/Dockerfile"), "FROM scratch").unwrap();
            let draft = Entries::default().draft("orcargo-code/abc", &version("1"));
            let settings = format!(
                "version: 1\nname: 'blog'\nenvironments:\n  default:\n    compose_file: compose.yaml\n    env_file: .env\n{}",
                draft.settings
            );
            for (name, text) in [
                ("compose.yaml", &draft.compose),
                (".env", &draft.env),
                ("orcargo.yaml", &settings),
            ] {
                std::fs::write(path.join("app").join(name), text).unwrap();
            }
            Self(path)
        }

        fn stack(&self) -> Stack {
            crate::config::load(&self.0.join("app/orcargo.yaml"), Some("default")).unwrap()
        }

        fn run(&self, machine: &Pretend, person: &mut Listener) -> Result<(), BuildError> {
            let code = self.0.join("code");
            run(
                &self.stack(),
                machine,
                &self.0,
                Code::Folder(&code),
                &version("2"),
                None,
                person,
            )
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn a_version_is_not_started_after_a_newer_one_was_asked_for() {
        let folder = Folder::new("wanted");
        // Its clock says that it is the first second of 1970.
        let machine = Pretend::new(&folder.0);
        let wanted = |newest: &str| {
            let stack = folder.stack();
            std::fs::create_dir_all(history::folder(&stack)).unwrap();
            std::fs::write(history::folder(&stack).join(NEXT), newest).unwrap();
            still_wanted(&stack, &machine, &version("19691231-235900"))
        };
        assert!(wanted("19691231-235900").is_ok());
        assert!(matches!(
            wanted("19691231-235930"),
            Err(BuildError::Superseded)
        ));
        assert!(
            wanted("20300101-000000").is_ok(),
            "the clock was wrong then"
        );
    }

    #[test]
    fn a_later_build_has_a_later_version() {
        assert_eq!(version_at(1_798_641_012), Some(version("20261230-143012")));
    }

    #[test]
    fn a_build_gets_half_of_the_memory_and_its_builder_is_stopped_after() {
        let folder = Folder::new("half");
        let machine = Pretend::new(&folder.0);
        folder.run(&machine, &mut listener()).unwrap();
        let ran = machine.ran.borrow();
        let made = ran
            .iter()
            .find(|line| line.contains("buildx create"))
            .unwrap();
        assert!(made.contains("--driver-opt memory=4000000000 --driver-opt memory-swap=4000000000"));
        assert!(made.contains(IMAGE));
        assert_eq!(
            ran[ran.len() - 2..],
            [
                "build orcargo-code/abc:2",
                "docker buildx stop orcargo-build"
            ]
        );
        let left = history::folder(&folder.stack()).join("build-2");
        assert!(!left.exists(), "the copy of the code goes away");
    }

    #[test]
    fn a_builder_is_made_again_only_when_its_limit_is_another_one() {
        let folder = Folder::new("again");
        let mut machine = Pretend::new(&folder.0);
        let options = |memory: &str| {
            Some(format!(
                "Name: orcargo-build\nDriver Options: image=\"{IMAGE}\" memory=\"{memory}\" memory-swap=\"{memory}\"\n"
            ))
        };
        machine.builder = options("4000000000");
        folder.run(&machine, &mut listener()).unwrap();
        let made = |machine: &Pretend| {
            let ran = machine.ran.borrow();
            ran.iter().any(|line| line.contains("buildx create"))
        };
        assert!(!made(&machine));
        machine.builder = options("40000000000");
        folder.run(&machine, &mut listener()).unwrap();
        assert!(made(&machine));
        assert!(machine
            .ran
            .borrow()
            .contains(&"docker buildx rm --keep-state --force orcargo-build".to_owned()));
    }

    #[test]
    fn the_reason_of_a_build_that_ends_is_told() {
        let folder = Folder::new("why");
        let mut machine = Pretend::new(&folder.0);
        machine.build = (
            &["#9 ERROR: did not complete successfully: exit code: 137"],
            false,
        );
        let error = folder.run(&machine, &mut listener()).unwrap_err();
        assert!(matches!(error, BuildError::OutOfMemory(_)), "{error}");
        machine.build = (&["exit code: 137", TOO_LONG], false);
        let error = folder.run(&machine, &mut listener()).unwrap_err();
        assert!(matches!(error, BuildError::TooLong), "{error}");
        machine.build = (&["exit code: 1"], false);
        let error = folder.run(&machine, &mut listener()).unwrap_err();
        assert!(matches!(error, BuildError::Failed), "{error}");
        let ran = machine.ran.borrow();
        assert_eq!(ran.last().unwrap(), "docker buildx stop orcargo-build");
    }

    #[test]
    fn a_build_of_the_same_second_keeps_its_copy() {
        let folder = Folder::new("second");
        let first = history::folder(&folder.stack()).join("build-2");
        std::fs::create_dir_all(&first).unwrap();
        let error = folder
            .run(&Pretend::new(&folder.0), &mut listener())
            .unwrap_err();
        assert!(matches!(error, BuildError::File { .. }), "{error}");
        assert!(first.is_dir());
    }

    #[test]
    fn an_image_that_was_not_built_here_is_never_written_over() {
        let folder = Folder::new("others");
        std::fs::write(folder.0.join("app/.env"), "APP_IMAGE=nginx\n").unwrap();
        let machine = Pretend::new(&folder.0);
        let error = folder.run(&machine, &mut listener()).unwrap_err();
        assert!(matches!(error, BuildError::NotCode(_)), "{error}");
        assert!(machine.ran.borrow().is_empty());
    }

    #[test]
    fn a_waiting_build_gives_way_to_a_newer_one_and_to_a_person() {
        let folder = Folder::new("turn");
        let machine = Pretend::new(&folder.0);
        let next = folder.0.join("build.next");
        let held = machine
            .hold(&folder.0.join("build.lock"), Duration::ZERO)
            .unwrap();
        assert!(held.is_some());
        std::thread::scope(|scope| {
            let waits = scope.spawn(|| {
                let machine = Pretend::new(&folder.0);
                let mut person = listener();
                let result = turn(&machine, &folder.0, &next, &version("1"), &mut person);
                (result.err(), person.said)
            });
            while !std::fs::read_to_string(&next).is_ok_and(|text| text == "1") {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::fs::write(&next, "2").unwrap();
            let (error, said) = waits.join().unwrap();
            assert!(matches!(error, Some(BuildError::Superseded)));
            assert!(said.len() <= 1, "waiting is told once: {said:?}");
        });
        let mut person = listener();
        person.stops = true;
        let result = turn(&machine, &folder.0, &next, &version("3"), &mut person);
        assert!(matches!(result.err(), Some(BuildError::Stopped)));
        drop(held);
        turn(&machine, &folder.0, &next, &version("4"), &mut listener()).unwrap();
    }
}
