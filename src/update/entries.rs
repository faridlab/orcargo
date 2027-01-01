//! Changing what an app from code says about itself: its data folder, the command before a start and its health
//! page. A new data folder is mounted at once, and what the app kept there inside its container moves along.
//!
//! The container that has the data goes only after the volume was filled and backed up. From the first step to the
//! last a file says that this is going on: after a crash nothing starts the app, as only one of its containers has
//! the newest data, and the same command finishes it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{backup, version, Change, History, Kind, Machine, Person, Stack, UpdateError};
use crate::code_app::{DataFolder, Entries, EntryError, VERSION};
use crate::code_file::{self, Runtime};
use crate::compose::Container;
use crate::history::{self, Attempt};
use crate::probe::{self, message_of};
use crate::settings::Settings;
use crate::{compose, config};

/// Copies the folder of the app's container into the new volume, with a Compose file that is not in its place yet.
/// The container stays as it is, stopped. The app never had this volume, so what an earlier try left there goes first.
const MOVE: &str = r#"set -eu
umask 077
next="$(mktemp ./.orcargo-next.XXXXXXXX)"
moved="$(mktemp ./.orcargo-moved.XXXXXXXX)"
said="$(mktemp ./.orcargo-said.XXXXXXXX)"
trap 'rm -f "$next" "$moved" "$said"' EXIT
trap 'exit 130' INT TERM HUP
printf '%s' "$ORCARGO_COMPOSE" > "$next"
docker compose -f "$next" pull snapshot
docker compose stop app
empty='find /data -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +'
if docker cp "$ORCARGO_APP:$ORCARGO_FOLDER/." - > "$moved" 2> "$said"; then
  docker compose -f "$next" run --rm -T --no-deps snapshot sh -ec "$empty; tar -C /data -xpf -" < "$moved"
elif grep -q 'Could not find the file' "$said"; then
  if [ "$ORCARGO_RAN" = 1 ]; then
    echo "the version that runs has no folder $ORCARGO_FOLDER, and everything else in its container would be lost. Check the name. For a folder that only a newer version has, start that version first"
    exit 1
  fi
  docker compose -f "$next" run --rm -T --no-deps snapshot sh -ec "$empty"
else
  cat "$said" >&2
  exit 1
fi
"#;

/// The service of an app from code.
const APP: &str = "app";
const QUICK: Duration = Duration::from_secs(30);
/// Docker looks at every file that the app wrote.
const MANY_FILES: Duration = Duration::from_mins(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Files {
    compose: String,
    settings: String,
}

impl Files {
    fn read(stack: &Stack, machine: &dyn Machine) -> Result<Self, UpdateError> {
        let read = |path: &Path| {
            machine.read(path).map_err(|error| {
                UpdateError::Settings(format!("cannot read {}: {error}", path.display()))
            })
        };
        Ok(Self {
            compose: read(&stack.path(&stack.settings.compose_file))?,
            settings: read(&stack.file)?,
        })
    }

    fn write(&self, stack: &Stack, machine: &dyn Machine) -> Result<(), String> {
        let write = |path: &Path, text: &str| {
            machine
                .replace(path, text)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))
        };
        write(&stack.path(&stack.settings.compose_file), &self.compose)?;
        write(&stack.file, &self.settings)
    }

    /// Writes both files, or leaves both as they were.
    fn put(&self, old: &Self, stack: &Stack, machine: &dyn Machine) -> Result<(), UpdateError> {
        self.write(stack, machine).map_err(|error| {
            UpdateError::Failed(match old.write(stack, machine) {
                Ok(()) => format!("{error}. Nothing was changed."),
                Err(second) => {
                    format!("{error}; and the files from before are not back: {second}")
                }
            })
        })
    }
}

/// A move of the data that began. It stands in a file until it is over.
#[derive(Debug, Serialize, Deserialize)]
struct Move {
    old: Files,
    new: Files,
    /// The container that has the data. While it stands, nothing of it is lost and the volume may be half full.
    container: String,
    /// Whether the app ran, so it starts again after.
    ran: bool,
}

fn mark(stack: &Stack) -> PathBuf {
    history::folder(stack).join("data-moving.json")
}

/// Whether the data of the app is on its way into a volume. An empty file is one that is over.
pub(crate) fn moving(stack: &Stack, machine: &dyn Machine) -> bool {
    machine
        .read(&mark(stack))
        .is_ok_and(|text| !text.is_empty())
}

impl Move {
    fn begin(&self, stack: &Stack, machine: &dyn Machine) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|error| error.to_string())?;
        let path = mark(stack);
        // Written at once in the second step, so a crash leaves all of it or nothing.
        match machine.create_private(&path, "") {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(error),
            _ => machine.replace(&path, &text),
        }
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }

    fn end(stack: &Stack, machine: &dyn Machine) -> Result<(), UpdateError> {
        let path = mark(stack);
        machine.replace(&path, "").map_err(|error| {
            UpdateError::Failed(format!(
                "cannot write {}: {error}. Run the same command again.",
                path.display()
            ))
        })
    }

    /// Takes a move that was cut off to a place where one container has the data for certain: forward when the
    /// container has the volume already, and back to before it when it has not.
    fn settle(
        stack: &Stack,
        machine: &dyn Machine,
        person: &mut dyn Person,
        settings: &Settings,
    ) -> Result<(), UpdateError> {
        if !moving(stack, machine) {
            return Ok(());
        }
        let wrong = |error: String| UpdateError::Failed(message_of(settings, &error));
        let text = machine
            .read(&mark(stack))
            .map_err(|error| wrong(error.to_string()))?;
        let begun: Self = serde_json::from_str(&text).map_err(|error| wrong(error.to_string()))?;
        person.show("An earlier move of the data was cut off. That comes first.");
        if !begun.old_stands(stack, machine).map_err(wrong)? {
            begun.new.write(stack, machine).map_err(wrong)?;
            return begun.go_on(stack, machine, person);
        }
        begun.old.write(stack, machine).map_err(wrong)?;
        // The old files and the old container belong together, so this is as before the move, started or not.
        Self::end(stack, machine)?;
        if begun.ran {
            compose::control(machine, "start", &begun.container).map_err(wrong)?;
        }
        Ok(())
    }

    fn old_stands(&self, stack: &Stack, machine: &dyn Machine) -> Result<bool, String> {
        let containers = compose::containers(stack, machine)?;
        Ok(containers.iter().any(|one| one.id == self.container))
    }

    /// Makes the container anew by the new files. Once the old one is gone there is one place for the data again, so
    /// the move is over, also when the version does not start well.
    fn go_on(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        person: &mut dyn Person,
    ) -> Result<(), UpdateError> {
        let up = bring_up(stack, machine, person, self.ran);
        if self.old_stands(stack, machine) == Ok(false) {
            Self::end(stack, machine)?;
        }
        up
    }

    /// Takes the old files and the old container back after a failure while that still stands.
    fn back(
        &self,
        stack: &Stack,
        machine: &dyn Machine,
        settings: &Settings,
        why: &str,
    ) -> UpdateError {
        if let Err(second) = self.old.write(stack, machine) {
            return UpdateError::Failed(format!(
                "{why}; and the files from before are not back: {second}. The same command tries again."
            ));
        }
        if let Err(error) = Self::end(stack, machine) {
            return error;
        }
        let back = if self.ran {
            compose::control(machine, "start", &self.container)
        } else {
            Ok(())
        };
        UpdateError::Failed(match back {
            Ok(()) => format!("{why}. The app is as it was before."),
            Err(second) => format!(
                "{why}; then the app did not start again: {}. Its container still has the data: do not remove it. \
                 The same command tries again.",
                message_of(settings, &second)
            ),
        })
    }
}

fn app_of(stack: &Stack, machine: &dyn Machine) -> Result<Option<Container>, String> {
    let containers = compose::containers(stack, machine)?;
    // A command before a start that was left behind has a container of the same service.
    Ok(containers
        .into_iter()
        .find(|one| one.service == APP && !one.name.contains("-app-run-")))
}

fn asked(machine: &dyn Machine, args: &[&str], limit: Duration) -> Result<String, String> {
    let output = machine
        .run("docker", args, limit)
        .map_err(|error| error.to_string())?;
    if output.success {
        Ok(output.stdout)
    } else {
        Err(output.stderr)
    }
}

/// Whether this path is the folder or in it.
fn within(path: &str, folder: &str) -> bool {
    Path::new(path).starts_with(folder)
}

/// Whether a volume that is not the app's own stands at, below or above this folder, as `VOLUME` in a Dockerfile makes one.
fn has_other_volume(
    machine: &dyn Machine,
    app: &Container,
    folder: &DataFolder,
    own: &DataFolder,
) -> Result<bool, String> {
    let format = "{{range .Mounts}}{{println .Destination}}{{end}}";
    let args = ["container", "inspect", "--format", format, &app.name];
    Ok(asked(machine, &args, QUICK)?.lines().any(|place| {
        place != own.as_str() && (within(place, folder.as_str()) || within(folder.as_str(), place))
    }))
}

/// Places in a container that hold nothing of value, or that Docker itself writes.
const PASSING: [&str; 11] = [
    "/dev",
    "/etc/hostname",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/proc",
    "/run",
    "/sys",
    "/tmp",
    "/var/cache",
    "/var/log",
    "/var/tmp",
];

/// What the app wrote in the files of its container, which go with it. A folder is left out when something in it is
/// named.
fn written(machine: &dyn Machine, app: &Container) -> Result<Vec<String>, String> {
    let changes = asked(machine, &["container", "diff", &app.name], MANY_FILES)?;
    let mut paths: Vec<&str> = changes
        .lines()
        .filter_map(|line| line.strip_prefix("A ").or_else(|| line.strip_prefix("C ")))
        .collect();
    paths.sort_unstable();
    // The paths are in order, so what is below a folder begins where the folder with its `/` would stand.
    let folder = |path: &str| {
        let below = format!("{path}/");
        let at = paths.partition_point(|other| *other < below.as_str());
        paths.get(at).is_some_and(|other| other.starts_with(&below))
    };
    Ok(paths
        .iter()
        .filter(|path| !folder(path) && !PASSING.iter().any(|place| within(path, place)))
        .map(|path| (*path).to_owned())
        .collect())
}

/// Asks before the container goes, when it holds files outside the data folder.
fn agrees_to_lose(
    machine: &dyn Machine,
    person: &mut dyn Person,
    app: &Container,
    folder: &DataFolder,
) -> Result<bool, String> {
    let lost: Vec<String> = written(machine, app)?
        .into_iter()
        .filter(|path| !within(path, folder.as_str()))
        .collect();
    if lost.is_empty() {
        return Ok(true);
    }
    let some: Vec<&str> = lost.iter().take(5).map(String::as_str).collect();
    Ok(person.agrees(&format!(
        "The container of the app is made anew, and only {} is kept. It also wrote {} other {}, which will be LOST:\n  {}\nGo on?",
        folder.as_str(),
        lost.len(),
        if lost.len() == 1 { "file" } else { "files" },
        some.join("\n  ")
    )))
}

/// Why a data folder stays.
pub(crate) const KEEPS_ITS_FOLDER: &str =
    "a data folder can be changed and not taken away, as the app would lose its data";

/// What an app from code says about itself now.
///
/// # Errors
/// When its files cannot be read, or were changed by hand.
pub fn entries(stack: &Stack, machine: &dyn Machine) -> Result<Entries, UpdateError> {
    // After a crash the two files can be of two times; those from before it belong together.
    if let Some(begun) = machine
        .read(&mark(stack))
        .ok()
        .and_then(|text| serde_json::from_str::<Move>(&text).ok())
    {
        return Ok(Entries::read(&begun.old.compose, &begun.old.settings)?);
    }
    let files = Files::read(stack, machine)?;
    Ok(Entries::read(&files.compose, &files.settings)?)
}

/// Reads the image label of the requested version, or the one the env file names now.
pub(crate) fn code_for_version(
    stack: &Stack,
    machine: &dyn Machine,
    wanted: Option<&version::Version>,
) -> Result<Option<(Entries, Runtime)>, UpdateError> {
    if stack.settings.version_setting.as_deref() != Some(VERSION) {
        return Ok(None);
    }
    let settings = probe::settings(stack, machine).map_err(UpdateError::Settings)?;
    let Some(image) = crate::build::image_of(&settings) else {
        return Ok(None);
    };
    let Ok(owner) = entries(stack, machine) else {
        return Ok(None);
    };
    let current;
    let version = if let Some(wanted) = wanted {
        wanted
    } else {
        current = version::current(&settings, VERSION)?;
        &current
    };
    let tag = format!("{image}:{version}");
    // An absent label prints nothing, whereas an empty label prints a JSON string.
    let format = [
        "{{range $key, $value := .Config.Labels}}{{if eq $key \"",
        code_file::LABEL,
        "\"}}{{json $value}}{{end}}{{end}}",
    ]
    .concat();
    let unreadable = || UpdateError::CodeLabel(version.clone());
    let said = machine
        .run(
            "docker",
            &["image", "inspect", "--format", &format, &tag],
            QUICK,
        )
        .map_err(|_| unreadable())?;
    if !said.success {
        return Err(unreadable());
    }
    let label = said.stdout.trim();
    let runtime = if label.is_empty() {
        Runtime::default()
    } else {
        let value: String = serde_json::from_str(label).map_err(|_| unreadable())?;
        Runtime::from_label(&value).ok_or_else(unreadable)?
    };
    Ok(Some((owner, runtime)))
}

/// The answers that a move of the data was bringing when it was cut off.
pub(crate) fn moving_to(stack: &Stack, machine: &dyn Machine) -> Option<Entries> {
    let begun: Move = serde_json::from_str(&machine.read(&mark(stack)).ok()?).ok()?;
    Entries::read(&begun.new.compose, &begun.new.settings).ok()
}

/// Gives an app from code these answers. The lock of the stack must be held. Answers with the new settings, or with
/// nothing when it had these already. With `was`, only when the app still says that.
///
/// # Errors
/// Why nothing was changed, or what failed and how things stand.
pub fn set_entries(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    new: &Entries,
    was: Option<&Entries>,
) -> Result<Option<Stack>, UpdateError> {
    if crate::act::removal_started(stack, machine) {
        return Err(UpdateError::Removing);
    }
    let settings = probe::settings(stack, machine).map_err(UpdateError::Settings)?;
    Move::settle(stack, machine, person, &settings)?;
    let old = Files::read(stack, machine)?;
    let now = Entries::read(&old.compose, &old.settings)?;
    if now == *new {
        return Ok(None);
    }
    if was.is_some_and(|was| *was != now) {
        return Err(EntryError::Meanwhile.into());
    }
    let files = Files {
        compose: new.compose(),
        settings: new.put_into(&old.settings, &now)?,
    };
    let failed = |error: String| {
        let error = message_of(&settings, &error);
        UpdateError::Failed(format!("{error}. Nothing was changed."))
    };
    if now.data != new.data {
        let Some(folder) = &new.data else {
            return Err(failed(KEEPS_ITS_FOLDER.to_owned()));
        };
        if let Some(app) = app_of(stack, machine).map_err(failed)? {
            let history = History::read(stack, machine)?;
            // A first start that failed is the one change that a data folder can be the cure for.
            let open = history.attempts.last().filter(|last| !last.settled());
            if let Some(open) = open.filter(|open| open.kind != Kind::Install) {
                return Err(failed(format!(
                    "{}. Finish it or go back before the data folder changes",
                    open.sentence()
                )));
            }
            folder
                .is_not_the_code_of(machine, &app.image)
                .map_err(failed)?;
            let ran =
                open.is_none() && !matches!(app.state.as_str(), "exited" | "created" | "dead");
            let begun = Move {
                old,
                new: files,
                container: app.id.clone(),
                ran,
            };
            if let Some(own) = &now.data {
                let beside = has_other_volume(machine, &app, folder, own).map_err(failed)?
                    || written(machine, &app)
                        .map_err(failed)?
                        .iter()
                        .any(|path| path != folder.as_str() && within(path, folder.as_str()));
                if beside {
                    return Err(failed(format!(
                        "the app has data in {} that is not in the volume, and it would be lost. \
                         Copy what you need into {}, or make a new app with the right folder",
                        folder.as_str(),
                        own.as_str()
                    )));
                }
            }
            let worked = history.attempts.iter().any(Attempt::settled);
            if worked && !agrees_to_lose(machine, person, &app, folder).map_err(failed)? {
                return Err(UpdateError::Refused);
            }
            person.changes();
            begun.begin(stack, machine).map_err(failed)?;
            let ready = if now.data.is_some() {
                begun.new.write(stack, machine)
            } else {
                person.show(&format!(
                    "The app stops while its data moves from {} in the container to a volume.",
                    folder.as_str()
                ));
                fill(
                    stack, machine, person, &settings, &begun, &app, folder, worked,
                )
            };
            if let Err(why) = ready {
                return Err(begun.back(stack, machine, &settings, &why));
            }
            begun.go_on(stack, machine, person)?;
            return loaded(stack).map(Some);
        }
    }
    files.put(&old, stack, machine)?;
    loaded(stack).map(Some)
}

fn loaded(stack: &Stack) -> Result<Stack, UpdateError> {
    config::load(&stack.file, Some(&stack.environment))
        .map_err(|error| UpdateError::Failed(error.to_string()))
}

/// Makes the container of the app anew by the files as they are now, and starts it when it ran.
fn bring_up(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    ran: bool,
) -> Result<(), UpdateError> {
    let stack = loaded(stack)?;
    let mut change = Change::while_moving(&stack, machine, person)?;
    change.running_is_enough = true;
    let version = version::current(&change.settings, change.setting)?;
    // Also one that stays stopped gets the volume, or a later start would write beside it.
    change
        .steps(&["docker compose up --no-start app".to_owned()], &version)
        .and_then(|()| {
            if ran {
                change.start(&version).map(drop)
            } else {
                Ok(())
            }
        })
        .map_err(|reason| {
            UpdateError::Failed(format!(
                "{reason}\n\nThe data folder is set and the data is in the volume of the app, but {version} did not start well with it."
            ))
        })
}

/// Fills the volume, puts the files in their places, and makes the first backup from the volume while the old
/// container still stands.
#[allow(
    clippy::too_many_arguments,
    reason = "all of it is one step of one move"
)]
fn fill(
    stack: &Stack,
    machine: &dyn Machine,
    person: &mut dyn Person,
    settings: &Settings,
    begun: &Move,
    app: &Container,
    folder: &DataFolder,
    worked: bool,
) -> Result<(), String> {
    let variables = [
        ("ORCARGO_COMPOSE", begun.new.compose.as_str()),
        ("ORCARGO_APP", app.name.as_str()),
        ("ORCARGO_FOLDER", folder.as_str()),
        ("ORCARGO_RAN", if worked { "1" } else { "0" }),
    ];
    let mut last = String::new();
    let moved = machine.step(MOVE, &variables, &mut |line| {
        let line = probe::clean(settings, line);
        person.show(&format!("  {line}"));
        if !line.trim().is_empty() {
            last = line;
        }
    });
    if person.stopped() {
        return Err("it was stopped with Ctrl-C".to_owned());
    }
    match moved {
        Ok(true) => {}
        Ok(false) => {
            return Err(format!(
                "the data could not be moved: {}",
                message_of(settings, &last)
            ))
        }
        Err(error) => return Err(format!("the data could not be moved: {error}")),
    }
    begun.new.write(stack, machine)?;
    let stack =
        config::load(&stack.file, Some(&stack.environment)).map_err(|error| error.to_string())?;
    let by = person.asker();
    backup::under_lock(&stack, machine, by, false).map_err(|error| error.to_string())?;
    person.show("A first backup of the volume was made.");
    if person.stopped() {
        return Err("it was stopped with Ctrl-C".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Event;
    use crate::machine::{Local, Output, RunError};
    use std::cell::{Cell, RefCell};

    /// A stack whose files are real and whose Docker answers from here.
    struct Pretend {
        files: Local,
        folder: PathBuf,
        /// Whether the app has a container, and its state.
        state: Cell<Option<&'static str>>,
        code: Cell<&'static str>,
        /// A step that holds this text fails.
        breaks: Cell<&'static str>,
        did: RefCell<Vec<String>>,
        /// The ID of the container, what is mounted in it, and what the app wrote in its own files.
        container: Cell<u8>,
        mounts: Cell<&'static str>,
        wrote: Cell<&'static str>,
        /// The computer goes off at this step.
        dies: Cell<&'static str>,
        clock: Cell<u64>,
    }

    impl Drop for Pretend {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.folder).unwrap();
        }
    }

    impl Pretend {
        fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("orcargo-entries-{}-{name}", std::process::id()));
            std::fs::create_dir_all(folder.join("backups")).unwrap();
            let one = Entries::default();
            let draft = one.draft("orcargo-code/abc", &"1".parse().unwrap());
            let settings = format!(
                "version: 1\nname: 'blog'\nenvironments:\n  default:\n    compose_file: compose.yaml\n    env_file: .env\n{}",
                draft.settings
            );
            for (name, text) in [
                ("compose.yaml", &draft.compose),
                (".env", &draft.env),
                ("orcargo.yaml", &settings),
            ] {
                std::fs::write(folder.join(name), text).unwrap();
            }
            let stack = config::load(&folder.join("orcargo.yaml"), None).unwrap();
            crate::lock::make_folder(&stack).unwrap();
            Self {
                files: Local::new(folder.clone()),
                folder,
                state: Cell::new(Some("running")),
                code: Cell::new("/app"),
                breaks: Cell::new("nothing"),
                did: RefCell::default(),
                container: Cell::new(1),
                mounts: Cell::new(""),
                wrote: Cell::new(""),
                dies: Cell::new("never"),
                clock: Cell::new(1_800_000_000),
            }
        }

        fn stack(&self) -> Stack {
            config::load(&self.folder.join("orcargo.yaml"), None).unwrap()
        }

        fn files(&self) -> (String, String) {
            let read = |name| std::fs::read_to_string(self.folder.join(name)).unwrap();
            (read("compose.yaml"), read("orcargo.yaml"))
        }

        fn set(&self, new: &Entries) -> Result<Option<Stack>, UpdateError> {
            set_entries(&self.stack(), self, &mut Quiet, new, None)
        }

        fn did(&self) -> String {
            self.did.borrow().join(", ")
        }
    }

    struct Quiet;

    impl Person for Quiet {
        fn show(&mut self, _: &str) {}
        fn agrees(&mut self, question: &str) -> bool {
            assert!(question.contains("LOST"));
            false
        }
    }

    impl Machine for Pretend {
        fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
            let line = format!("{program} {}", args.join(" "));
            let mut stdout = String::new();
            if line.contains("{{range .Mounts}}") {
                self.mounts.get().clone_into(&mut stdout);
            } else if line.contains("container diff") {
                self.wrote.get().clone_into(&mut stdout);
            } else if line.contains("RestartCount") {
                "0 /blog-app-1\n".clone_into(&mut stdout);
            } else if line.contains("ps -a") {
                if let Some(state) = self.state.get() {
                    stdout = format!(
                        r#"{{"ID":"{}","Name":"blog-app-1","Service":"app","Image":"orcargo-code/abc:1","State":"{state}"}}"#,
                        self.container.get()
                    );
                }
            } else if line.contains("WorkingDir") {
                self.code.get().clone_into(&mut stdout);
            } else if line.contains("cat backups/latest") {
                stdout = self.clock.get().to_string();
            } else if line.ends_with(" up -d") || line.starts_with("docker start") {
                let up = line.ends_with(" up -d");
                self.did
                    .borrow_mut()
                    .push(if up { "up".to_owned() } else { line.clone() });
                self.state.set(Some("running"));
            } else if line.contains("config --format") {
                stdout = r#"{"name":"blog","services":{"app":{"image":"orcargo-code/abc:1"}}}"#
                    .to_owned();
            }
            Ok(Output {
                success: !line.starts_with("docker inspect --type container"),
                stdout,
                stderr: String::new(),
            })
        }
        fn step(
            &self,
            line: &str,
            _: &[(&str, &str)],
            _: &mut dyn FnMut(&str),
        ) -> Result<bool, RunError> {
            self.clock.set(self.clock.get() + 5);
            let name = match line {
                MOVE => "move",
                crate::catalogue::BACKUP => "backup",
                "docker compose up -d app" => "up",
                ends if ends.contains("oneoff") => "leftovers",
                other => other,
            };
            self.did.borrow_mut().push(name.to_owned());
            assert!(!name.contains(self.dies.get()), "the computer went off");
            if name.contains("--no-start") {
                self.container.set(self.container.get() + 1);
            }
            if name == "up" {
                self.state.set(Some("running"));
            }
            if name == "move" {
                self.state.set(Some("exited"));
            }
            Ok(!name.contains(self.breaks.get()))
        }
        fn read(&self, path: &Path) -> std::io::Result<String> {
            self.files.read(path)
        }
        fn replace(&self, path: &Path, text: &str) -> std::io::Result<()> {
            self.files.replace(path, text)
        }
        fn create_private(&self, path: &Path, text: &str) -> std::io::Result<()> {
            self.files.create_private(path, text)
        }
        fn append(&self, path: &Path, line: &str) -> std::io::Result<()> {
            self.files.append(path, line)
        }
        fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
            unreachable!()
        }
        fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
            unreachable!()
        }
        fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
            unreachable!()
        }
        fn has_variable(&self, _: &str) -> bool {
            false
        }
        fn locked(&self, _: &Path) -> bool {
            false
        }
        fn wait(&self, time: Duration) {
            self.clock.set(self.clock.get() + time.as_secs());
        }
        fn exists(&self, path: &Path) -> bool {
            path.exists()
        }
        fn port_in_use(&self, _: &str, _: u16) -> bool {
            false
        }
        fn now(&self) -> u64 {
            self.clock.get()
        }
    }

    fn data(folder: &str) -> Entries {
        Entries {
            data: Some(folder.to_owned().try_into().unwrap()),
            ..Entries::default()
        }
    }

    #[test]
    fn data_moves_and_is_backed_up_before_the_container_that_held_it_goes() {
        let machine = Pretend::new("moves");
        machine.set(&data("/data")).unwrap().unwrap();
        assert_eq!(
            machine.did(),
            "move, backup, docker compose up --no-start app, leftovers, up"
        );
        assert_eq!(entries(&machine.stack(), &machine).unwrap(), data("/data"));
        assert!(machine.set(&data("/data")).unwrap().is_none());
        // The volume is there already; it is only mounted at another place.
        machine.did.borrow_mut().clear();
        machine.wrote.set("C /etc\nA /store\nA /stores/a\n");
        machine.set(&data("/store")).unwrap();
        assert_eq!(
            machine.did(),
            "docker compose up --no-start app, leftovers, up"
        );
        // What is beside the volume would go with the container.
        machine.mounts.set("/store\n/volume\n");
        for folder in ["/volume", "/volume/below"] {
            let error = machine.set(&data(folder)).unwrap_err();
            assert!(error.to_string().contains("would be lost"), "{error}");
        }
        machine.wrote.set("C /new\nA /new/notes\n");
        let before = machine.files();
        let error = machine.set(&data("/new")).unwrap_err();
        assert!(error.to_string().contains("would be lost"), "{error}");
        assert_eq!(machine.files(), before);
        let error = machine.set(&Entries::default()).unwrap_err();
        assert!(error.to_string().contains("not taken away"), "{error}");
    }

    #[test]
    fn what_somebody_else_said_meanwhile_is_not_written_over() {
        let machine = Pretend::new("meanwhile");
        let with = |health: &str| Entries {
            health: Some(health.to_owned().try_into().unwrap()),
            ..Entries::default()
        };
        machine.set(&with("3000/")).unwrap();
        let before = machine.files();
        let set = |new: &Entries, was: &Entries| {
            set_entries(&machine.stack(), &machine, &mut Quiet, new, Some(was))
        };
        let error = set(&with("4000/"), &Entries::default()).unwrap_err();
        assert!(error.to_string().contains("changed meanwhile"), "{error}");
        assert_eq!(machine.files(), before);
        // Sent twice, such as after a move that was cut off: it is what the app says already.
        assert!(set(&with("3000/"), &Entries::default()).unwrap().is_none());
        set(&with("4000/"), &with("3000/")).unwrap().unwrap();
    }

    #[test]
    fn a_build_that_is_done_starts_by_what_the_app_says_then() {
        let machine = Pretend::new("built");
        machine.state.set(None);
        // What the build began with had no steps for a first start; the files have them by now.
        let mut began = machine.stack();
        began.settings.install.clear();
        let version = "1".parse().unwrap();
        let old = crate::build::start(&began, &machine, &mut Quiet, &version).unwrap_err();
        assert!(matches!(old, UpdateError::NoInstall), "{old}");
        let new = crate::job::start_built(&began, &machine, &mut Quiet, &version).unwrap_err();
        assert_eq!(new, UpdateError::NotReady.to_string());
    }

    #[test]
    fn a_move_that_fails_leaves_the_app_with_its_old_files_and_container() {
        for breaks in ["move", "backup"] {
            for state in ["running", "exited"] {
                let machine = Pretend::new(&format!("fails-{breaks}-{state}"));
                machine.breaks.set(breaks);
                machine.state.set(Some(state));
                let before = machine.files();
                let error = machine.set(&data("/data")).unwrap_err();
                assert!(error.to_string().ends_with("as it was before."), "{error}");
                assert_eq!(machine.files(), before);
                assert!(!moving(&machine.stack(), &machine));
                assert!(!machine.did.borrow().iter().any(|one| one == "up"));
                assert_eq!(machine.did().contains("docker start 1"), state == "running");
            }
        }
    }

    #[test]
    fn a_move_that_was_cut_off_is_finished_before_anything_starts() {
        for (dies, again) in [
            (
                "move",
                "docker start 1, move, backup, docker compose up --no-start app, leftovers, up",
            ),
            (
                "backup",
                "docker start 1, move, backup, docker compose up --no-start app, leftovers, up",
            ),
            (
                "--no-start",
                "docker start 1, move, backup, docker compose up --no-start app, leftovers, up",
            ),
        ] {
            let machine = Pretend::new(&format!("dies{dies}"));
            machine.dies.set(dies);
            let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                machine.set(&data("/data"))
            }));
            assert!(cut.is_err());
            assert!(moving(&machine.stack(), &machine));
            let stack = machine.stack();
            let start = crate::act::Action::Start {
                name: "blog-app-1".to_owned(),
            };
            let error = crate::act::run(&stack, &machine, &mut Quiet, &start).unwrap_err();
            assert!(error.to_string().contains("on its way"), "{error}");
            let error = Change::new(&stack, &machine, &mut Quiet).err().unwrap();
            assert!(matches!(error, UpdateError::Moving));
            assert_eq!(entries(&stack, &machine).unwrap(), Entries::default());

            machine.dies.set("never");
            machine.did.borrow_mut().clear();
            machine.set(&data("/data")).unwrap().unwrap();
            assert_eq!(machine.did(), again);
            assert!(!moving(&machine.stack(), &machine));
        }
    }

    #[test]
    fn a_cut_after_the_container_got_the_volume_never_copies_over_it() {
        let machine = Pretend::new("late");
        machine.set(&data("/data")).unwrap();
        let files = machine.files();
        let old = Entries::default();
        let begun = Move {
            old: Files {
                compose: old.compose(),
                settings: old.put_into(&files.1, &data("/data")).unwrap(),
            },
            new: Files {
                compose: files.0.clone(),
                settings: files.1.clone(),
            },
            container: "1".to_owned(),
            ran: true,
        };
        begun.begin(&machine.stack(), &machine).unwrap();
        machine.did.borrow_mut().clear();
        assert!(machine.set(&data("/data")).unwrap().is_none());
        assert_eq!(
            machine.did(),
            "docker compose up --no-start app, leftovers, up"
        );
        assert_eq!(machine.files(), files);
        assert!(!moving(&machine.stack(), &machine));
    }

    #[test]
    fn files_outside_the_data_folder_go_only_with_a_yes() {
        let machine = Pretend::new("asks");
        machine.set(&Entries::default()).unwrap();
        history::write(
            &machine.stack(),
            &machine,
            &Event::Started {
                time: 1,
                kind: Kind::Install,
                from: "1".parse().unwrap(),
                to: "1".parse().unwrap(),
                first: 1,
                before: None,
                by: None,
                deployment: None,
                files: None,
                let_through: None,
                backup: None,
                by_itself: false,
            },
        )
        .unwrap();
        let ended = Event::Finished {
            time: 2,
            ending: history::Ending::Succeeded,
            message: String::new(),
            proven: Some(true),
        };
        history::write(&machine.stack(), &machine, &ended).unwrap();
        machine.wrote.set(
            "C /etc\nA /etc/hosts\nC /tmp\nA /tmp/a\nA /data\nA /data/a\nC /store\nC /store/db\n",
        );
        assert_eq!(
            written(
                &machine,
                &app_of(&machine.stack(), &machine).unwrap().unwrap()
            )
            .unwrap(),
            ["/data/a", "/store/db"]
        );
        let before = machine.files();
        let error = machine.set(&data("/data")).unwrap_err();
        assert!(matches!(error, UpdateError::Refused), "{error}");
        assert_eq!((machine.files(), machine.did()), (before, String::new()));
        assert!(!moving(&machine.stack(), &machine));
        machine.wrote.set("C /data\nA /data/a\nA /tmp/a\n");
        machine.set(&data("/data")).unwrap();
    }

    #[test]
    fn a_volume_that_the_image_makes_is_not_taken_for_the_one_that_was_filled() {
        let machine = Pretend::new("image-volume");
        machine.mounts.set("/data\n");
        machine.dies.set("move");
        let cut =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| machine.set(&data("/data"))));
        assert!(cut.is_err());
        machine.dies.set("never");
        machine.did.borrow_mut().clear();
        machine.set(&data("/data")).unwrap();
        assert!(
            machine.did().starts_with("docker start 1, move, backup"),
            "{}",
            machine.did()
        );
    }

    #[test]
    fn a_version_that_does_not_start_after_the_move_can_still_be_replaced() {
        let machine = Pretend::new("sick");
        machine.breaks.set("leftovers");
        assert!(machine.set(&data("/data")).is_err());
        assert!(!moving(&machine.stack(), &machine));
        assert_eq!(entries(&machine.stack(), &machine).unwrap(), data("/data"));
    }

    #[test]
    fn a_stopped_app_gets_its_volume_and_stays_stopped() {
        let machine = Pretend::new("stopped");
        machine.state.set(Some("exited"));
        machine.set(&data("/data")).unwrap();
        assert_eq!(
            machine.did(),
            "move, backup, docker compose up --no-start app"
        );
    }

    #[test]
    fn answers_about_the_next_version_touch_no_container() {
        let machine = Pretend::new("answers");
        let new = Entries {
            before: Some("./migrate".to_owned().try_into().unwrap()),
            health: Some("3000/health".to_owned().try_into().unwrap()),
            data: None,
        };
        machine.set(&new).unwrap();
        assert_eq!(entries(&machine.stack(), &machine).unwrap(), new);
        machine.state.set(None);
        machine.set(&data("/data")).unwrap();
        assert_eq!(
            machine.did(),
            "",
            "an app that never started has nothing to move"
        );
    }

    #[test]
    fn a_folder_is_refused_before_anything_changes() {
        let machine = Pretend::new("refused");
        let before = machine.files();
        for (code, folder) in [("/app", "/app"), ("/srv/app/src/", "/srv/app")] {
            machine.code.set(code);
            let error = machine.set(&data(folder)).unwrap_err();
            assert!(error.to_string().contains("where the code is"), "{error}");
        }
        machine.code.set("/application");
        history::write(
            &machine.stack(),
            &machine,
            &Event::Started {
                time: 1,
                kind: Kind::Update,
                from: "1".parse().unwrap(),
                to: "2".parse().unwrap(),
                first: 1,
                before: None,
                by: None,
                deployment: None,
                files: None,
                let_through: None,
                backup: None,
                by_itself: false,
            },
        )
        .unwrap();
        let error = machine.set(&data("/app")).unwrap_err();
        assert!(
            error.to_string().contains("Finish it or go back"),
            "{error}"
        );
        assert_eq!((machine.files(), machine.did()), (before, String::new()));
    }
}
