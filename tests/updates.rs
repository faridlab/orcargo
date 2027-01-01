//! `update` and `rollback` against a pretend server that remembers what was done to it.

#![allow(clippy::unwrap_used, reason = "a panic here is the failure report")]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use orcargo::config::{self, Stack};
use orcargo::history::{self, DeploymentId, Ending, Event, History};
use orcargo::machine::{Held, Machine, Output, RunError};
use orcargo::report::Outcome;
use orcargo::restore_points::BackupName;
use orcargo::status;
use orcargo::update::{self, Back, Database, Person, UpdateError, Wish};
use orcargo::versions;

const RESTORE: Database = Database::Restore {
    without_backup: false,
};
const START: u64 = 1_800_000_000;
/// The name of the images of an app that is built here.
const CODE: &str = "orcargo-code/0123456789abcdef";

struct Server {
    why: Cell<u32>,
    why_logs: Cell<u32>,
    /// The number of a deployment that this machine is told; empty when none is.
    deployment: Cell<&'static str>,
    files: RefCell<HashMap<PathBuf, String>>,
    /// The version that runs; empty while the app is stopped.
    running: RefCell<String>,
    done: RefCell<Vec<String>>,
    /// A step holding this text fails.
    breaks: RefCell<&'static str>,
    /// The app crashes and is started again all the time, and each look finds it up.
    crashes: Cell<bool>,
    /// This version never becomes healthy.
    sick: RefCell<&'static str>,
    /// Whether the Compose file has a check for the app, and what Docker says of its health.
    checked: Cell<bool>,
    health: Cell<&'static str>,
    backup: Cell<u64>,
    /// What the command that lists the backups prints.
    listed: RefCell<String>,
    /// The backup command writes over the backup that is there.
    overwrites: Cell<bool>,
    /// Every step ends within the second it began in.
    quick: Cell<bool>,
    clock: Cell<u64>,
    in_shell: Cell<bool>,
    /// Nothing was ever started here.
    empty: Cell<bool>,
    volumes: Cell<&'static str>,
    gateway: Cell<Gateway>,
    /// Whether the gateway is kept out of the networks now, and what was done without that.
    held: Arc<AtomicBool>,
    open: RefCell<Vec<String>>,
    /// The digests of the image of the app here, and what fetching it brings.
    here: RefCell<String>,
    fetches: Cell<Option<&'static str>>,
    /// The versions of the images that were built here, and one that a container still uses.
    built: RefCell<Vec<String>>,
    used: Cell<&'static str>,
    labels: RefCell<HashMap<String, &'static str>>,
    asked: RefCell<Vec<String>>,
    sick_page: Cell<&'static str>,
}

/// Lets the gateway in again.
struct Hold(Arc<AtomicBool>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// The gateway of the machine, as far as an update meets it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gateway {
    None,
    /// In the network of the stack, which the Compose file leaves as it is.
    Joined,
    /// In it, and the Compose file asks for another one.
    InTheWay,
    /// The same, and it cannot be taken out.
    Stuck,
    /// The same, and somebody else takes it out just before.
    Outrun,
    /// In it, and the step `pull` brings a Compose file that asks for another one.
    Pulled,
    /// In it, and Compose cannot say what `up` would do.
    Unsure,
    /// A container of the gateway's name that is somebody else's.
    Foreign,
}

impl Server {
    fn new() -> Self {
        Self {
            why: Cell::new(0),
            why_logs: Cell::new(0),
            deployment: Cell::new(""),
            files: RefCell::new(HashMap::from([(
                "/srv/shop/.env".into(),
                "IMAGE=shop:1.0\nKEY=topsecret\n".to_owned(),
            )])),
            running: RefCell::new("1.0".to_owned()),
            done: RefCell::default(),
            breaks: RefCell::new("nothing"),
            sick: RefCell::new("nothing"),
            crashes: Cell::new(false),
            checked: Cell::new(true),
            health: Cell::new("healthy"),
            backup: Cell::new(START - 3_600),
            listed: RefCell::default(),
            overwrites: Cell::new(false),
            quick: Cell::new(false),
            clock: Cell::new(START),
            in_shell: Cell::new(false),
            empty: Cell::new(false),
            volumes: Cell::new(""),
            gateway: Cell::new(Gateway::None),
            held: Arc::default(),
            open: RefCell::default(),
            here: RefCell::new("null".to_owned()),
            fetches: Cell::new(None),
            built: RefCell::default(),
            used: Cell::new("none"),
            labels: RefCell::default(),
            asked: RefCell::default(),
            sick_page: Cell::new(""),
        }
    }

    fn written_version(&self) -> String {
        let files = self.files.borrow();
        let env = files.get(Path::new("/srv/shop/.env")).unwrap();
        env.lines()
            .next()
            .unwrap()
            .rsplit([':', '='])
            .next()
            .unwrap()
            .to_owned()
    }

    fn up(&self) {
        self.done.borrow_mut().push("up".to_owned());
        self.empty.set(false);
        *self.running.borrow_mut() = self.written_version();
    }

    /// Writes down what runs while the gateway could join a network.
    fn note(&self, line: &str) {
        if !self.held.load(Ordering::Relaxed) {
            self.open.borrow_mut().push(line.to_owned());
        }
    }

    fn did(&self) -> String {
        self.done.borrow().join(", ")
    }

    /// Answers about the image of the app, and fetches it.
    fn image(&self, line: &str) -> Option<Output> {
        if line.contains("config --format") {
            return Some(Output {
                success: true,
                stdout: format!(
                    r#"{{"name":"shop","services":{{"app":{{"image":"shop:{}"{}}}}}}}"#,
                    self.written_version(),
                    if self.checked.get() {
                        r#","healthcheck":{"test":["CMD","ok"]}"#
                    } else {
                        ""
                    }
                ),
                stderr: String::new(),
            });
        }
        if line == format!("docker image ls --format {{{{.Tag}}}} {CODE}") {
            return Some(Output {
                success: true,
                stdout: self.built.borrow().join("\n") + "\n<none>\n",
                stderr: String::new(),
            });
        }
        if let Some(image) = line.strip_prefix("docker image rm ") {
            let version = image.strip_prefix(&format!("{CODE}:")).unwrap();
            if version == self.used.get() {
                return Some(refused("image is being used by running container 1"));
            }
            self.built.borrow_mut().retain(|one| one != version);
            return Some(Output {
                success: true,
                stdout: String::new(),
                stderr: String::new(),
            });
        }
        if line.starts_with("docker image inspect")
            && line.contains("io.github.faridlab.orcargo.source")
        {
            return Some(refused("image inspection failed"));
        }
        if line.starts_with("docker image inspect")
            && line.contains("io.github.faridlab.orcargo.app")
        {
            let version = line.rsplit_once(':').unwrap().1;
            self.asked.borrow_mut().push(format!("label {version}"));
            let label = self.labels.borrow().get(version).copied();
            return Some(Output {
                success: true,
                stdout: label
                    .map_or_else(String::new, |label| serde_json::json!(label).to_string()),
                stderr: String::new(),
            });
        }
        if line.starts_with("docker image inspect") {
            assert!(line.ends_with(&self.written_version()), "{line}");
            return Some(Output {
                success: true,
                stdout: self.here.borrow().clone(),
                stderr: String::new(),
            });
        }
        if !line.ends_with("pull --quiet app") {
            return None;
        }
        self.done.borrow_mut().push("fetch".to_owned());
        if let Some(brings) = self.fetches.get() {
            *self.here.borrow_mut() = format!(r#"["shop@{brings}"]"#);
        }
        Some(Output {
            success: self.fetches.get().is_some(),
            stdout: String::new(),
            stderr: "no answer for topsecret".to_owned(),
        })
    }

    fn inspect_gateway(&self) -> Output {
        let left = self.done.borrow().iter().any(|one| one == "leave");
        let networks = if left && !matches!(self.gateway.get(), Gateway::Stuck | Gateway::Unsure) {
            "orcargo-gateway,"
        } else {
            "orcargo-gateway,shop_default,"
        };
        Output {
            success: self.gateway.get() != Gateway::None,
            stdout: format!(
                "{}\t{networks}\n",
                if self.gateway.get() == Gateway::Foreign {
                    "\"\""
                } else {
                    "\"/srv/data\""
                }
            ),
            stderr: String::new(),
        }
    }

    fn diagnosis(&self, line: &str) -> Option<Output> {
        let stdout = if line.contains("{{json .State}}") {
            self.why.set(self.why.get() + 1);
            r#"{"State":{"Status":"running","ExitCode":0,"OOMKilled":false,"Health":{"Status":"unhealthy","Log":[{"ExitCode":1,"Output":"connection refused"}]}},"RestartCount":0}"#
        } else if line.starts_with("docker logs --timestamps --tail 10") {
            self.why_logs.set(self.why_logs.get() + 1);
            "01 startup failed\n"
        } else {
            return None;
        };
        Some(Output {
            success: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        })
    }

    /// Answers how often the app was started again, and the command that asks the app itself.
    fn health_of_the_app(&self, line: &str) -> Option<Output> {
        if line == "sh -c ask-page" {
            return Some(refused("404"));
        }
        if line.starts_with("sh -c set -eu") && line.contains("wget -q -T 5") {
            let (_, page) = line.rsplit_once("):").unwrap();
            let page = page.split('"').next().unwrap();
            self.asked
                .borrow_mut()
                .push(format!("page {} {page}", self.written_version()));
            return if page == self.sick_page.get() {
                Some(refused("404"))
            } else {
                Some(Output {
                    success: true,
                    ..Output::default()
                })
            };
        }
        line.starts_with("docker inspect --format {{.RestartCount}}")
            .then(|| Output {
                success: true,
                stdout: format!("{} /app\n", if self.crashes.get() { self.now() } else { 0 }),
                stderr: String::new(),
            })
    }

    fn history(&self) -> History {
        History::read(&stack(), self).unwrap()
    }
}

fn refused(why: &str) -> Output {
    Output {
        success: false,
        stdout: String::new(),
        stderr: why.to_owned(),
    }
}

impl Machine for Server {
    fn hold(&self, path: &Path, _: Duration) -> std::io::Result<Option<Held>> {
        assert!(path.ends_with("step.lock"), "{}", path.display());
        self.held.store(true, Ordering::Relaxed);
        Ok(Some(Box::new(Hold(Arc::clone(&self.held)))))
    }
    fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
        let line = format!("{program} {}", args.join(" "));
        let running = self.running.borrow().clone();
        if let Some(output) = self
            .health_of_the_app(&line)
            .or_else(|| self.diagnosis(&line))
        {
            return Ok(output);
        }
        let good = |stdout: String| {
            Ok(Output {
                success: true,
                stdout,
                stderr: String::new(),
            })
        };
        if line.starts_with("docker inspect --type container") {
            return Ok(self.inspect_gateway());
        }
        if line.starts_with("docker network ls") {
            return good("shop_default\n".to_owned());
        }
        if line.contains("--dry-run up") {
            let pulled = self.done.borrow().iter().any(|one| one == "pull");
            let changed = match self.gateway.get() {
                Gateway::Unsure => {
                    return Ok(refused("no answer"));
                }
                Gateway::Joined => false,
                Gateway::Pulled => pulled,
                _ => true,
            };
            return good(if changed {
                " Container app Stopping \n Network shop_default Removing \n".to_owned()
            } else {
                " Container app Running \n".to_owned()
            });
        }
        if line.starts_with("docker network disconnect") {
            assert!(line.ends_with("shop_default orcargo-gateway"), "{line}");
            self.done.borrow_mut().push("leave".to_owned());
            return Ok(Output {
                success: !matches!(
                    self.gateway.get(),
                    Gateway::Stuck | Gateway::Unsure | Gateway::Outrun
                ),
                stdout: String::new(),
                stderr: "cannot".to_owned(),
            });
        }
        if let Some(output) = self.image(&line) {
            return Ok(output);
        }
        if line.contains("docker info") {
            good(r#"{"ServerVersion":"27","MemTotal":1,"DockerRootDir":"/"}"#.to_owned())
        } else if line.contains("volume ls") {
            assert!(
                line.ends_with("label=com.docker.compose.project=shop"),
                "{line}"
            );
            good(self.volumes.get().to_owned())
        } else if line.contains("ps -a") && self.empty.get() {
            good(String::new())
        } else if line.contains("ps -a") {
            let (state, health) = match running.as_str() {
                "" => ("exited", ""),
                version if version == *self.sick.borrow() => ("running", "unhealthy"),
                _ => ("running", self.health.get()),
            };
            good(format!(
                r#"{{"Name":"app","Service":"app","Image":"shop:{running}","State":"{state}","Health":"{health}"}}"#
            ))
        } else if line.ends_with("up -d") {
            self.note(&line);
            self.up();
            good(String::new())
        } else if line.contains("df -Pk") {
            good("head\n/dev/a 100 41 59 41% /\n".to_owned())
        } else if line == "sh -c list-backups" {
            good(self.listed.borrow().clone())
        } else if line.contains("last-backup") {
            good(self.backup.get().to_string())
        } else {
            panic!("unexpected: {line}")
        }
    }

    fn step(
        &self,
        line: &str,
        variables: &[(&str, &str)],
        show: &mut dyn FnMut(&str),
    ) -> Result<bool, RunError> {
        if !self.quick.get() {
            self.clock.set(self.clock.get() + 60);
        }
        self.note(line);
        self.done.borrow_mut().push(line.to_owned());
        show("working with topsecret, made for 1.0.0");
        if line.contains(*self.breaks.borrow()) {
            show("it broke");
            for _ in 0..5 {
                show("  ");
            }
            return Ok(false);
        }
        match line {
            "stop" => self.running.borrow_mut().clear(),
            "backup" | "safety" => {
                let now = self.clock.get();
                self.backup.set(now);
                if self.overwrites.get() {
                    self.listed.borrow_mut().clear();
                }
                let line = format!("{now} {line}-{now}.sql\n");
                // As a script does that finds a file of this name.
                if !self.listed.borrow().contains(&line) {
                    self.listed.borrow_mut().push_str(&line);
                }
            }
            "put-back" => {
                let given = |wanted: &str| {
                    let found = variables.iter().find(|(name, _)| *name == wanted);
                    found.unwrap().1.to_owned()
                };
                // It is no update, and a script that asks for one must notice.
                assert_eq!(given("ORCARGO_UPDATE"), "");
                self.done
                    .borrow_mut()
                    .push(format!("from {}", given("ORCARGO_BACKUP")));
            }
            "start" => {
                self.done.borrow_mut().pop();
                self.up();
            }
            "docker compose up -d app" => {
                self.empty.set(false);
                self.up();
            }
            "restore" => {
                let before = variables
                    .iter()
                    .find(|(name, _)| *name == "ORCARGO_BEFORE")
                    .unwrap()
                    .1;
                self.done.borrow_mut().push(format!("to {before}"));
            }
            _ => {}
        }
        Ok(true)
    }

    fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
        unreachable!("only watch sends messages")
    }
    fn locked(&self, _: &Path) -> bool {
        unreachable!("only watch looks at the lock")
    }
    fn read(&self, path: &Path) -> std::io::Result<String> {
        self.files
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }
    fn replace(&self, path: &Path, text: &str) -> std::io::Result<()> {
        self.files
            .borrow_mut()
            .insert(path.to_path_buf(), text.to_owned());
        Ok(())
    }
    fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!("only init makes a file")
    }
    fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
        unreachable!("only init lists a folder")
    }
    fn append(&self, path: &Path, line: &str) -> std::io::Result<()> {
        let mut files = self.files.borrow_mut();
        let file = files.entry(path.to_path_buf()).or_default();
        file.push_str(line);
        file.push('\n');
        Ok(())
    }
    fn has_variable(&self, name: &str) -> bool {
        name == "IMAGE" && self.in_shell.get()
    }
    fn variable(&self, name: &str) -> Option<String> {
        let told = self.deployment.get();
        (name == "ORCARGO_DEPLOYMENT" && !told.is_empty()).then(|| told.to_owned())
    }
    fn wait(&self, time: Duration) {
        self.clock.set(self.clock.get() + time.as_secs());
    }
    fn exists(&self, _: &Path) -> bool {
        false
    }
    fn port_in_use(&self, _: &str, _: u16) -> bool {
        false
    }
    fn now(&self) -> u64 {
        self.clock.get()
    }
}

struct Someone {
    says_yes: bool,
    saw: String,
}

impl Person for Someone {
    fn show(&mut self, line: &str) {
        self.saw.push_str(line);
        self.saw.push('\n');
    }
    fn agrees(&mut self, question: &str) -> bool {
        self.show(question);
        self.says_yes
    }
}

fn stack() -> Stack {
    stack_from("
version: 1
name: shop
environments:
  production:
    compose_file: compose.yaml
    env_file: .env
    version_setting: IMAGE
    backup: {max_age: 26h, last_backup_command: ./last-backup.sh, command: safety, list_command: list-backups, restore: [stop, put-back]}
    update:
      before_migrate: [pull, stop, backup]
      migrate: [migrate]
      after_migrate: [start]
    rollback: {restore_database: [stop, restore]}
    install: [database, migrate, start]
")
}

fn stack_from(text: &str) -> Stack {
    let folder =
        std::env::temp_dir().join(format!("orcargo-update-{:?}", std::thread::current().id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(config::FILE_NAME);
    std::fs::write(&path, text).unwrap();
    let mut stack = config::load(&path, None).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    stack.folder = "/srv/shop".into();
    stack
}

fn yes() -> Someone {
    Someone {
        says_yes: true,
        saw: String::new(),
    }
}

fn expecting(expected: &[update::Expected]) -> update::Release<'_> {
    update::Release {
        expected,
        ..update::Release::default()
    }
}

fn update_to(server: &Server, version: &str) -> Result<(), UpdateError> {
    update::update(&stack(), server, &mut yes(), &version.parse().unwrap())
}

fn go_back(server: &Server, database: Option<Database>) -> Result<(), UpdateError> {
    update::rollback(&stack(), server, &mut yes(), database)
}

fn last_ending(server: &Server) -> Option<Ending> {
    server.history().attempts.last().unwrap().ending
}

#[test]
fn a_good_update_follows_the_order() {
    let server = Server::new();
    update_to(&server, "1.1").unwrap();
    assert_eq!(server.did(), "pull, stop, backup, migrate, up");
    assert_eq!(*server.running.borrow(), "1.1");
    assert_eq!(last_ending(&server), Some(Ending::Succeeded));
}

#[test]
fn a_version_that_only_runs_is_not_written_down_as_one_that_works() {
    for (health, proven, words) in [
        ("healthy", true, "its health was verified"),
        ("", false, "its health was not verified"),
    ] {
        let server = Server::new();
        server.health.set(health);
        server.checked.set(proven);
        let mut person = yes();
        update::update(&stack(), &server, &mut person, &"1.1".parse().unwrap()).unwrap();
        let told = person.saw.contains("NOT verified that 1.1 works");
        assert_eq!(told, !proven, "{}", person.saw);
        let history = server.history();
        let last = history.attempts.last().unwrap();
        assert_eq!(last.proven, Some(proven));
        assert!(last.sentence().ends_with(words), "{}", last.sentence());
        // Going back is never held up by it.
        go_back(&server, Some(Database::Keep)).unwrap();
        let history = server.history();
        assert_eq!(history.attempts.last().unwrap().proven, Some(proven));
    }
}

#[test]
fn a_change_that_must_be_proven_needs_a_check_and_its_answer() {
    let number: DeploymentId = "0123456789abcdef0123456789abcdef"
        .to_owned()
        .try_into()
        .unwrap();
    let go = |server: &Server, required: Option<bool>, files: Option<&DeploymentId>| {
        let mut stack = stack();
        stack.settings.health.required = required;
        let expected = &[];
        let release = update::Release {
            expected,
            files,
            ..update::Release::default()
        };
        update::update_to(&stack, server, &mut yes(), &"1.1".parse().unwrap(), release)
    };
    // A deployment needs one unless it is told otherwise, and any change does when it is told so.
    for (required, files) in [(None, Some(&number)), (Some(true), None)] {
        let server = Server::new();
        server.health.set("");
        server.checked.set(false);
        let error = go(&server, required, files).unwrap_err();
        assert!(matches!(error, UpdateError::Unproven), "{error}");
        assert_eq!(server.did(), "");
        assert_eq!(server.history().attempts.last(), None);

        // There is a check, and it never says anything.
        server.checked.set(true);
        let error = go(&server, required, files).unwrap_err().to_string();
        assert!(error.contains("nothing shows that it works"), "{error}");
        assert_eq!(last_ending(&server), Some(Ending::Failed));
        assert_eq!(server.history().attempts.last().unwrap().proven, None);
    }
    let server = Server::new();
    server.health.set("");
    server.checked.set(false);
    go(&server, Some(false), Some(&number)).unwrap();
    assert_eq!(
        server.history().attempts.last().unwrap().proven,
        Some(false)
    );
}

#[test]
fn an_update_writes_down_the_number_of_its_deployment_and_nothing_else_as_one() {
    let number = "0123456789abcdef0123456789abcdef";
    for (told, written) in [
        (number, Some(number)),
        ("", None),
        ("0123456789abcdef0123456789abcde", None),
        ("0123456789abcdef0123456789abcdeg", None),
        ("$(id)\n", None),
    ] {
        let server = Server::new();
        server.deployment.set(told);
        update_to(&server, "1.1").unwrap();
        let history = server.history();
        let last = history.attempts.last().unwrap();
        let kept = last.deployment.as_ref().map(DeploymentId::as_str);
        assert_eq!(kept, written, "{told}");
        // Going back is not a part of that deployment.
        go_back(&server, Some(Database::Keep)).unwrap();
        let history = server.history();
        assert_eq!(history.attempts.last().unwrap().deployment, None);
    }
}

#[test]
fn every_failure_before_the_migration_starts_the_old_version_again() {
    for step in ["pull", "stop", "backup"] {
        let server = Server::new();
        *server.breaks.borrow_mut() = step;
        let error = update_to(&server, "1.1").unwrap_err();
        assert!(
            matches!(error, UpdateError::Restored { .. }),
            "{step}: {error}"
        );
        assert!(!server.did().contains("migrate"));
        assert_eq!(*server.running.borrow(), "1.0", "{step}");
        assert_eq!(server.written_version(), "1.0", "{step}");
        assert_eq!(last_ending(&server), Some(Ending::Restored));
    }
}

/// Presses Ctrl-C during a step, of which the word arrives only after the step has ended.
struct Hasty {
    step_failed: bool,
    asked: u32,
}

impl Person for Hasty {
    fn show(&mut self, line: &str) {
        self.step_failed |= line.contains("it broke");
    }
    fn agrees(&mut self, _: &str) -> bool {
        true
    }
    fn stopped(&mut self) -> bool {
        self.asked += u32::from(self.step_failed);
        self.asked == 3
    }
}

#[test]
fn a_step_that_ends_before_the_word_of_ctrl_c_was_still_stopped_by_it() {
    for (step, ending) in [("backup", Ending::Restored), ("migrate", Ending::Failed)] {
        let server = Server::new();
        *server.breaks.borrow_mut() = step;
        let mut person = Hasty {
            step_failed: false,
            asked: 0,
        };
        let error =
            update::update(&stack(), &server, &mut person, &"1.1".parse().unwrap()).unwrap_err();
        assert!(
            error.to_string().contains("was stopped with Ctrl-C"),
            "{step}: {error}"
        );
        assert_eq!(last_ending(&server), Some(ending), "{step}");
    }
}

const REVIEWED: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
const OTHER: &str = "sha256:3333333333333333333333333333333333333333333333333333333333333333";

#[test]
fn only_the_reviewed_image_reaches_the_migration() {
    let expected = [format!("app={REVIEWED}").parse().unwrap()];
    let version = "1.1".parse().unwrap();
    for (here, fetches, did) in [
        (REVIEWED, None, "pull, stop, backup, migrate, up"),
        (
            OTHER,
            Some(REVIEWED),
            "pull, stop, backup, fetch, migrate, up",
        ),
    ] {
        let server = Server::new();
        *server.here.borrow_mut() = format!(r#"["shop@{here}"]"#);
        server.fetches.set(fetches);
        update::update_to(
            &stack(),
            &server,
            &mut yes(),
            &version,
            expecting(&expected),
        )
        .unwrap();
        assert_eq!(server.did(), did);
    }
    // Another image, one that cannot be fetched, and one that no registry gave, such as a built one.
    for (here, fetches) in [(OTHER, Some(OTHER)), (OTHER, None), ("", None)] {
        let server = Server::new();
        if !here.is_empty() {
            *server.here.borrow_mut() = format!(r#"["shop@{here}"]"#);
        }
        server.fetches.set(fetches);
        let error = update::update_to(
            &stack(),
            &server,
            &mut yes(),
            &version,
            expecting(&expected),
        )
        .unwrap_err();
        assert!(matches!(error, UpdateError::Restored { .. }), "{error}");
        let said = error.to_string();
        assert!(said.contains("not the reviewed one"), "{said}");
        assert!(!said.contains("topsecret"), "{said}");
        assert_eq!(server.did(), "pull, stop, backup, fetch, up");
        assert_eq!(*server.running.borrow(), "1.0");
        assert_eq!(server.written_version(), "1.0");
        assert_eq!(last_ending(&server), Some(Ending::Restored));
    }
}

#[test]
fn a_first_start_compares_the_images_before_its_first_step() {
    let server = Server::new();
    server.empty.set(true);
    server.fetches.set(Some(OTHER));
    let expected = [format!("app={REVIEWED}").parse().unwrap()];
    let error = update::install_of(
        &stack(),
        &server,
        &mut yes(),
        &"1.1".parse().unwrap(),
        expecting(&expected),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("not the reviewed one"),
        "{error}"
    );
    assert_eq!(server.did(), "fetch");
}

#[test]
fn an_expected_digest_has_one_form() {
    for text in ["app", "app=1", "=sha256:1", "app=sha256:12", "app=md5:1"] {
        assert!(text.parse::<update::Expected>().is_err(), "{text}");
    }
}

#[test]
fn a_backup_that_was_not_made_stops_before_the_migration() {
    let server = Server::new();
    let mut stack = stack();
    stack.settings.update.as_mut().unwrap().before_migrate.pop();
    let error = update::update(&stack, &server, &mut yes(), &"1.1".parse().unwrap()).unwrap_err();
    assert!(error.to_string().contains("no new backup"), "{error}");
    assert!(!server.did().contains("migrate"));
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn a_failed_migration_or_start_is_left_for_a_person() {
    for (step, sick) in [
        ("migrate", "nothing"),
        ("start", "nothing"),
        ("nothing", "1.1"),
    ] {
        let server = Server::new();
        *server.breaks.borrow_mut() = step;
        *server.sick.borrow_mut() = sick;
        let error = update_to(&server, "1.1").unwrap_err();
        assert!(matches!(error, UpdateError::Failed(_)), "{error}");
        assert!(error.to_string().contains("--database restore"), "{error}");
        assert_eq!(
            error.to_string().contains("it broke"),
            sick == "nothing",
            "{error}"
        );
        assert_eq!(server.written_version(), "1.1");
        assert_eq!(last_ending(&server), Some(Ending::Failed));
    }
}

fn by_itself(restore: bool) -> Stack {
    let mut stack = stack();
    stack.settings.rollback.automatic = true;
    if !restore {
        stack.settings.rollback.restore_database.clear();
    }
    stack
}

fn try_by_itself(server: &Server, restore: bool, version: &str) -> (UpdateError, String) {
    let mut person = yes();
    let version = version.parse().unwrap();
    let error = update::update(&by_itself(restore), server, &mut person, &version).unwrap_err();
    (error, person.saw)
}

#[test]
fn a_stack_that_asks_for_it_goes_back_by_itself_with_the_data_of_its_backup() {
    for (step, sick, tried) in [
        ("migrate", "nothing", "migrate"),
        ("start", "nothing", "migrate, start"),
        ("nothing", "1.1", "migrate, up"),
    ] {
        let server = Server::new();
        *server.breaks.borrow_mut() = step;
        *server.sick.borrow_mut() = sick;
        let (error, saw) = try_by_itself(&server, true, "1.1");
        assert!(matches!(error, UpdateError::TakenBack { .. }), "{error}");
        assert!(error.to_string().ends_with("Version 1.0 runs again."));
        assert!(saw.contains("\nIt goes back by itself. Starting 1.0 again.\n"));
        let before = server.history().attempts.first().unwrap().before;
        let moment = orcargo::time::utc(before.unwrap());
        assert_eq!(
            server.did(),
            format!("pull, stop, backup, {tried}, stop, restore, to {moment}, up")
        );
        assert_eq!(*server.running.borrow(), "1.0");
        assert_eq!(server.written_version(), "1.0");
        let history = server.history();
        let endings: Vec<_> = history
            .attempts
            .iter()
            .map(|one| (one.to.to_string(), one.ending.unwrap()))
            .collect();
        assert_eq!(
            endings,
            [
                ("1.1".to_owned(), Ending::Failed),
                ("1.0".to_owned(), Ending::Succeeded)
            ]
        );
        // The stack is settled, so the next version is an update like any other.
        *server.breaks.borrow_mut() = "nothing";
        update_to(&server, "1.2").unwrap();
    }
}

#[test]
fn an_update_that_gives_up_explains_the_service_once() {
    let server = Server::new();
    *server.sick.borrow_mut() = "1.1";
    let mut person = yes();
    let error =
        update::update(&stack(), &server, &mut person, &"1.1".parse().unwrap()).unwrap_err();
    assert!(
        error.to_string().contains(
            "1.1 did not become healthy: app is not well: It runs, but its health check fails."
        ),
        "{error}"
    );
    assert!(
        person
            .saw
            .contains("The health check said: connection refused\n"),
        "{}",
        person.saw
    );
    assert!(person.saw.contains("startup failed\n"), "{}", person.saw);
    assert_eq!(server.why.get(), 1);
    assert_eq!(server.why_logs.get(), 1);
}

#[test]
fn a_version_that_docker_starts_again_and_again_is_not_healthy() {
    let server = Server::new();
    server.crashes.set(true);
    let error = update_to(&server, "1.1").unwrap_err();
    assert!(error.to_string().contains("it crashed"), "{error}");
}

#[test]
fn going_back_by_itself_without_restore_steps_says_that_the_data_stays() {
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    let (error, _) = try_by_itself(&server, false, "1.1");
    assert!(error.to_string().contains("The data was not put back"));
    assert_eq!(server.did(), "pull, stop, backup, migrate, up");
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn going_back_by_itself_that_fails_leaves_the_choice_to_a_person() {
    let server = Server::new();
    *server.sick.borrow_mut() = "1.1";
    *server.breaks.borrow_mut() = "restore";
    let (error, _) = try_by_itself(&server, true, "1.1");
    assert!(matches!(error, UpdateError::Failed(_)), "{error}");
    assert!(error.to_string().contains("did not become healthy"));
    assert!(error.to_string().contains("rollback --database restore"));
    assert_eq!(last_ending(&server), Some(Ending::Failed));
    // People can have used the stack since then, so the next failure does not put old data back by itself.
    *server.breaks.borrow_mut() = "migrate";
    server.done.borrow_mut().clear();
    let (error, saw) = try_by_itself(&server, true, "1.2");
    assert!(saw.contains("will not start by itself"), "{saw}");
    assert!(error.to_string().contains("--database restore"), "{error}");
    assert!(!server.did().contains("restore"), "{}", server.did());
}

#[test]
fn an_interrupted_way_back_goes_on_from_where_the_history_ends() {
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    try_by_itself(&server, true, "1.1");
    let path = server
        .files
        .borrow()
        .iter()
        .find(|(_, text)| text.contains("\"rollback\""))
        .map(|(path, _)| path.clone())
        .unwrap();
    // As if the computer went off just before the last line.
    let text = server.files.borrow()[&path].clone();
    let cut = text.trim_end().rfind('\n').unwrap();
    let cut = text.get(..=cut).unwrap().to_owned();
    server.files.borrow_mut().insert(path, cut);
    assert_eq!(last_ending(&server), None);
    *server.breaks.borrow_mut() = "nothing";
    go_back(&server, Some(RESTORE)).unwrap();
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn an_old_version_that_runs_is_taken_even_when_its_health_command_says_no() {
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    let mut stack = by_itself(true);
    // The new version brought the page that this asks for.
    stack.settings.health.command = Some("ask-page".to_owned());
    let version = "1.1".parse().unwrap();
    let error = update::update(&stack, &server, &mut yes(), &version).unwrap_err();
    assert!(matches!(error, UpdateError::TakenBack { .. }), "{error}");
    let last = server.history().attempts.last().unwrap().clone();
    assert_eq!(
        (last.ending, last.proven),
        (Some(Ending::Succeeded), Some(false))
    );

    // One that only looks as if it runs, as Docker starts it again after each crash, is not taken.
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    server.crashes.set(true);
    let error = update::update(&stack, &server, &mut yes(), &version).unwrap_err();
    assert!(matches!(error, UpdateError::Failed(_)), "{error}");
    assert_eq!(last_ending(&server), Some(Ending::Failed));

    // And a person can finish it, although the page is only in the new version.
    server.crashes.set(false);
    update::rollback(&stack, &server, &mut yes(), Some(RESTORE)).unwrap();
}

#[test]
fn going_back_after_a_migration_needs_a_choice_about_the_database() {
    let server = Server::new();
    update_to(&server, "1.1").unwrap();
    let error = go_back(&server, None).unwrap_err().to_string();
    assert!(
        error.contains("--database keep") && error.contains("lost"),
        "{error}"
    );
    assert_eq!(*server.running.borrow(), "1.1");

    go_back(&server, Some(RESTORE)).unwrap();
    // Three steps of a minute came first: what was written while they ran is not lost.
    assert!(
        server
            .did()
            .ends_with("safety, stop, restore, to 2027-01-15 08:03:00+00, up"),
        "{}",
        server.did()
    );
    assert_eq!(*server.running.borrow(), "1.0");
    let error = go_back(&server, Some(Database::Keep)).unwrap_err();
    assert!(matches!(error, UpdateError::NothingBefore(_)), "{error}");
}

#[test]
fn a_retry_remembers_the_last_good_version_and_the_touched_database() {
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    update_to(&server, "1.1").unwrap_err();
    // The retry fails before its own migration, but the first one may have changed the database.
    *server.breaks.borrow_mut() = "pull";
    let error = update_to(&server, "1.2").unwrap_err();
    assert!(matches!(error, UpdateError::Failed(_)), "{error}");
    assert_eq!(*server.running.borrow(), "");
    let last = server.history().attempts.pop().unwrap();
    assert_eq!(last.from.to_string(), "1.0");
    assert_eq!((last.first, last.before), (START, Some(START + 180)));

    *server.breaks.borrow_mut() = "nothing";
    go_back(&server, Some(Database::Keep)).unwrap();
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn a_version_that_only_ends_like_the_new_one_is_not_the_new_one() {
    let server = Server::new();
    "11.1".clone_into(&mut server.running.borrow_mut());
    let mut stack = stack();
    let steps = stack.settings.update.as_mut().unwrap();
    steps.before_migrate = vec!["backup".to_owned()];
    steps.after_migrate = vec!["other".to_owned()];
    let error = update::update(&stack, &server, &mut yes(), &"1.1".parse().unwrap()).unwrap_err();
    assert!(
        error.to_string().contains("no service runs version 1.1"),
        "{error}"
    );
}

#[test]
fn a_retry_after_a_failed_migration_accepts_the_first_backup() {
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    update_to(&server, "1.1").unwrap_err();
    *server.breaks.borrow_mut() = "nothing";
    let mut stack = stack();
    stack.settings.update.as_mut().unwrap().before_migrate.pop();
    update::update(&stack, &server, &mut yes(), &"1.2".parse().unwrap()).unwrap();
    assert_eq!(*server.running.borrow(), "1.2");
}

#[test]
fn an_interrupted_update_can_be_run_again_or_taken_back() {
    let interrupted = || {
        let server = Server::new();
        let line = r#"{"event":"started","time":1,"kind":"update","from":"1.0","to":"1.1","first":1,"before":null}"#;
        server
            .append(
                Path::new("/srv/shop/.orcargo/production/history.jsonl"),
                line,
            )
            .unwrap();
        server
            .replace(
                Path::new("/srv/shop/.env"),
                "IMAGE=shop:1.1\nKEY=topsecret\n",
            )
            .unwrap();
        server
    };
    let server = interrupted();
    update_to(&server, "1.1").unwrap();
    assert_eq!(*server.running.borrow(), "1.1");

    let server = interrupted();
    go_back(&server, None).unwrap();
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn a_rollback_that_failed_can_go_on() {
    let server = Server::new();
    update_to(&server, "1.1").unwrap();
    *server.breaks.borrow_mut() = "restore";
    go_back(&server, Some(RESTORE)).unwrap_err();
    assert_eq!(last_ending(&server), Some(Ending::Failed));
    *server.breaks.borrow_mut() = "nothing";
    go_back(&server, Some(RESTORE)).unwrap();
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn a_restore_keeps_first_what_it_is_about_to_lose() {
    let server = Server::new();
    update_to(&server, "1.1").unwrap();
    let before = server.did();
    let same = |server: &Server, error: &UpdateError, why: &str| {
        assert!(matches!(error, UpdateError::NoBackup(_)), "{error}");
        assert!(error.to_string().contains(why), "{error}");
        assert_eq!(*server.running.borrow(), "1.1");
        assert_eq!(server.written_version(), "1.1");
        // No change began, so the update counts as good as before.
        assert_eq!(server.history().attempts.len(), 1);
    };
    // The backup fails, or says that it worked and made none.
    *server.breaks.borrow_mut() = "safety";
    let error = go_back(&server, Some(RESTORE)).unwrap_err();
    same(&server, &error, "the backup command failed");
    *server.breaks.borrow_mut() = "nothing";
    let mut stack = stack();
    stack.settings.backup.as_mut().unwrap().command = Some("pretends".to_owned());
    let error = update::rollback(&stack, &server, &mut yes(), Some(RESTORE)).unwrap_err();
    same(&server, &error, "could not be verified");
    // There is no command: nothing is run and nobody is asked.
    stack.settings.backup.as_mut().unwrap().command = None;
    let mut someone = yes();
    let error = update::rollback(&stack, &server, &mut someone, Some(RESTORE)).unwrap_err();
    same(&server, &error, "backup.command");
    assert!(!someone.saw.contains("Go on?"), "{}", someone.saw);
    assert_eq!(server.did(), format!("{before}, safety, pretends"));

    // Only the person can accept that nothing is kept, and the question says so.
    let without = Database::Restore {
        without_backup: true,
    };
    update::rollback(&stack, &server, &mut someone, Some(without)).unwrap();
    assert!(someone.saw.contains("NO backup"), "{}", someone.saw);
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn nothing_changes_without_a_yes() {
    let server = Server::new();
    let mut someone = Someone {
        says_yes: false,
        saw: String::new(),
    };
    let error =
        update::update(&stack(), &server, &mut someone, &"1.1".parse().unwrap()).unwrap_err();
    assert!(matches!(error, UpdateError::Refused), "{error}");
    assert_eq!(
        (server.did(), server.written_version()),
        (String::new(), "1.0".to_owned())
    );
    assert_eq!(server.history().attempts, []);
}

#[test]
fn losing_data_is_asked_even_where_other_changes_are_not() {
    let server = Server::new();
    let mut stack = stack();
    stack.settings.confirm = false;
    let mut someone = Someone {
        says_yes: false,
        saw: String::new(),
    };
    update::update(&stack, &server, &mut someone, &"1.1".parse().unwrap()).unwrap();
    let error = update::rollback(&stack, &server, &mut someone, Some(RESTORE)).unwrap_err();
    assert!(matches!(error, UpdateError::Refused), "{error}");
    assert_eq!(*server.running.borrow(), "1.1");
}

#[test]
fn refuses_what_would_do_nothing() {
    let server = Server::new();
    assert!(matches!(
        update_to(&server, "1.0"),
        Err(UpdateError::Same(_))
    ));
    assert!(matches!(
        go_back(&server, None),
        Err(UpdateError::NothingBefore(_))
    ));
    server.in_shell.set(true);
    assert!(matches!(
        update_to(&server, "1.1"),
        Err(UpdateError::Shell(_))
    ));
    assert_eq!(server.did(), "");
}

#[test]
fn neither_the_screen_nor_the_history_holds_the_value_of_a_setting() {
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    let mut someone = yes();
    let error =
        update::update(&stack(), &server, &mut someone, &"1.1".parse().unwrap()).unwrap_err();
    let history = serde_json::to_string(&server.history()).unwrap();
    let all = format!("{}{error}{history}", someone.saw);
    assert!(
        all.contains("[hidden]") && !all.contains("topsecret"),
        "{all}"
    );
}

#[test]
fn a_setting_that_is_only_a_version_is_not_hidden() {
    let server = Server::new();
    server.files.borrow_mut().insert(
        "/srv/shop/.env".into(),
        "IMAGE=1.0.0\nKEY=topsecret\n".to_owned(),
    );
    *server.running.borrow_mut() = "1.0.0".to_owned();
    let mut someone = yes();
    update::update(&stack(), &server, &mut someone, &"1.1.0".parse().unwrap()).unwrap();
    assert!(
        someone.saw.contains("made for 1.0.0") && !someone.saw.contains("topsecret"),
        "{}",
        someone.saw
    );
}

fn install(server: &Server, version: &str) -> Result<(), UpdateError> {
    update::install(&stack(), server, &mut yes(), &version.parse().unwrap())
}

fn new_server() -> Server {
    let server = Server::new();
    server.empty.set(true);
    server.running.borrow_mut().clear();
    server
}

#[test]
fn a_first_start_runs_its_steps_and_can_be_updated_later() {
    let server = new_server();
    install(&server, "1.0").unwrap();
    assert_eq!(server.did(), "database, migrate, up");
    assert_eq!(last_ending(&server), Some(Ending::Succeeded));
    let error = go_back(&server, None).unwrap_err().to_string();
    assert!(error.contains("no version to go back to"), "{error}");
    update_to(&server, "1.1").unwrap();
    assert_eq!(*server.running.borrow(), "1.1");
}

#[test]
fn a_first_start_never_runs_on_what_exists() {
    let running = Server::new();
    let stopped = new_server();
    stopped.volumes.set("shop_database\n");
    let updated = Server::new();
    update_to(&updated, "1.1").unwrap();
    updated.empty.set(true);
    updated.done.borrow_mut().clear();
    for server in [&running, &stopped, &updated] {
        let error = install(server, "1.0").unwrap_err();
        assert!(matches!(error, UpdateError::Exists(_)), "{error}");
        assert_eq!(server.did(), "");
    }
}

#[test]
fn a_first_start_that_failed_can_be_tried_again_but_not_updated() {
    let server = new_server();
    *server.breaks.borrow_mut() = "migrate";
    assert!(matches!(
        install(&server, "1.0").unwrap_err(),
        UpdateError::Failed(_)
    ));
    server.volumes.set("shop_database\n");
    assert!(matches!(
        update_to(&server, "1.1").unwrap_err(),
        UpdateError::Nothing
    ));
    *server.breaks.borrow_mut() = "nothing";
    install(&server, "1.0").unwrap();
    assert_eq!(*server.running.borrow(), "1.0");
}

#[test]
fn an_update_needs_something_that_runs() {
    let server = new_server();
    assert!(matches!(
        update_to(&server, "1.1").unwrap_err(),
        UpdateError::Nothing
    ));
    assert_eq!(server.did(), "");
}

#[test]
fn the_gateway_leaves_a_network_compose_has_to_make_anew_before_anything_changes() {
    let server = Server::new();
    server.gateway.set(Gateway::InTheWay);
    update_to(&server, "1.1").unwrap();
    assert!(server.did().starts_with("leave, "), "{}", server.did());

    // One the file leaves alone stays joined.
    let server = Server::new();
    server.gateway.set(Gateway::Joined);
    update_to(&server, "1.1").unwrap();
    assert!(!server.did().contains("leave"), "{}", server.did());

    // When it cannot leave, `up` would stop the app and fail: so nothing is started at all.
    let server = Server::new();
    server.gateway.set(Gateway::Stuck);
    let error = update_to(&server, "1.1").unwrap_err();
    assert!(
        error.to_string().ends_with("nothing was changed"),
        "{error}"
    );
    assert_eq!(server.did(), "leave");
    assert_eq!(server.written_version(), "1.0");
}

#[test]
fn a_network_that_a_step_changed_is_left_before_the_next_step() {
    let server = Server::new();
    server.gateway.set(Gateway::Pulled);
    update_to(&server, "1.1").unwrap();
    assert!(
        server.did().starts_with("pull, leave, stop, "),
        "{}",
        server.did()
    );
}

#[test]
fn a_network_that_somebody_else_left_first_does_not_fail_an_update() {
    let server = Server::new();
    server.gateway.set(Gateway::Outrun);
    update_to(&server, "1.1").unwrap();
    assert_eq!(server.written_version(), "1.1");
}

#[test]
fn the_gateway_is_kept_out_while_a_step_runs_and_let_in_to_ask_for_health() {
    let server = Server::new();
    server.gateway.set(Gateway::Pulled);
    update_to(&server, "1.1").unwrap();
    assert_eq!(*server.open.borrow(), [""; 0]);
    // Health may be asked by a name that the gateway serves.
    assert!(!server.held.load(Ordering::Relaxed));

    // The same for `up` without a step of its own, as after a failure.
    let server = Server::new();
    *server.breaks.borrow_mut() = "backup";
    update_to(&server, "1.1").unwrap_err();
    assert_eq!(*server.open.borrow(), [""; 0]);
}

#[test]
fn a_step_that_fails_with_the_gateway_in_the_stack_says_how_to_repair_it() {
    let server = Server::new();
    server.gateway.set(Gateway::Joined);
    *server.breaks.borrow_mut() = "migrate";
    let error = update_to(&server, "1.1").unwrap_err().to_string();
    assert!(error.contains("`docker compose down`"), "{error}");

    // Without a gateway there is nothing of the kind to say.
    let server = Server::new();
    *server.breaks.borrow_mut() = "migrate";
    let error = update_to(&server, "1.1").unwrap_err().to_string();
    assert!(!error.contains("docker compose down"), "{error}");
}

#[test]
fn a_question_compose_cannot_answer_does_not_fail_an_update() {
    let server = Server::new();
    server.gateway.set(Gateway::Unsure);
    update_to(&server, "1.1").unwrap();
    assert_eq!(server.written_version(), "1.1");
}

#[test]
fn a_container_of_the_gateways_name_that_is_not_ours_is_left_where_it_is() {
    let server = Server::new();
    server.gateway.set(Gateway::Foreign);
    update_to(&server, "1.1").unwrap();
    assert!(!server.did().contains("leave"), "{}", server.did());
}

/// A stack whose settings name no backup and no steps that put data back.
fn without_restore() -> Stack {
    let mut stack = stack();
    stack.settings.backup = None;
    stack.settings.rollback.restore_database.clear();
    stack
}

#[test]
fn a_stack_without_restore_steps_is_never_offered_a_restore() {
    let stack = without_restore();
    let server = Server::new();
    *server.sick.borrow_mut() = "1.1";
    let to = "1.1".parse().unwrap();
    let error = update::update(&stack, &server, &mut yes(), &to).unwrap_err();
    let error = error.to_string();
    assert!(error.contains("--database keep"), "{error}");
    assert!(!error.contains("--database restore"), "{error}");
    assert!(error.contains("cannot put the data back"), "{error}");

    let error = update::rollback(&stack, &server, &mut yes(), None).unwrap_err();
    let error = error.to_string();
    assert!(error.contains("--database keep"), "{error}");
    assert!(!error.contains("--database restore"), "{error}");
    let error = update::rollback(&stack, &server, &mut yes(), Some(RESTORE)).unwrap_err();
    assert!(matches!(error, UpdateError::NothingBefore(_)), "{error}");
    assert_eq!(*server.running.borrow(), "1.1");

    update::rollback(&stack, &server, &mut yes(), Some(Database::Keep)).unwrap();
    assert_eq!(*server.running.borrow(), "1.0");
    assert!(!server.did().contains("restore"), "{}", server.did());
}

#[test]
fn a_hold_that_begins_while_the_question_waits_still_counts() {
    /// Agrees, and somebody else holds releases in the meantime.
    struct Slow<'a>(&'a Server);
    impl Person for Slow<'_> {
        fn show(&mut self, _: &str) {}
        fn agrees(&mut self, _: &str) -> bool {
            let event = Event::HoldStarted {
                time: START,
                by: None,
                reason: "stock count".parse().unwrap(),
            };
            history::write(&stack(), self.0, &event).unwrap();
            true
        }
    }
    let server = Server::new();
    let refused = update::update(
        &stack(),
        &server,
        &mut Slow(&server),
        &"1.1".parse().unwrap(),
    );
    assert!(matches!(refused, Err(UpdateError::Held(_))), "{refused:?}");
    assert_eq!(
        (server.did(), server.history().attempts.len()),
        (String::new(), 0)
    );

    // With a reason it goes on, and both are written down.
    let reason = "the shop is down".parse().unwrap();
    let release = update::Release {
        despite: Some(&reason),
        ..update::Release::default()
    };
    update::update_to(
        &stack(),
        &server,
        &mut yes(),
        &"1.1".parse().unwrap(),
        release,
    )
    .unwrap();
    let history = server.history();
    let passed = history.attempts[0].let_through.as_ref().unwrap();
    assert_eq!(passed.reason, "the shop is down");
    assert!(passed.refusals[0].contains("stock count"));
    assert!(history.hold().is_some(), "it stays for the next one");
    // Without anything against it the reason is not written down.
    history::write(
        &stack(),
        &server,
        &Event::HoldEnded {
            time: START,
            by: None,
        },
    )
    .unwrap();
    update::update_to(
        &stack(),
        &server,
        &mut yes(),
        &"1.2".parse().unwrap(),
        release,
    )
    .unwrap();
    assert!(server.history().attempts[1].let_through.is_none());
}

fn wish(backup: &BackupName) -> Wish<'_> {
    Wish {
        backup,
        made: None,
        typed: None,
        without_backup: false,
    }
}

fn put_back(server: &Server, backup: &str, person: &mut Someone) -> Result<(), UpdateError> {
    update::restore_to(&stack(), server, person, &wish(&backup.parse().unwrap()))
}

/// A server on 1.1 with a backup made there, and what was done before forgotten. Answers with its name.
fn with_a_backup() -> (Server, String) {
    let server = Server::new();
    update_to(&server, "1.1").unwrap();
    server.wait(Duration::from_mins(10));
    // `backup::run` takes a real lock, so its two lines are written here.
    let note = |event: &Event| history::write(&stack(), &server, event).unwrap();
    note(&Event::BackupStarted {
        time: server.now(),
        by: None,
        version: Some("1.1".parse().unwrap()),
    });
    server.step("safety", &[], &mut |_| {}).unwrap();
    note(&Event::BackupFinished {
        time: server.now(),
        succeeded: true,
    });
    server.wait(Duration::from_mins(10));
    server.done.borrow_mut().clear();
    let name = format!("safety-{}.sql", server.backup.get());
    (server, name)
}

#[test]
fn a_restore_backs_up_first_and_puts_back_the_backup_that_was_asked_for() {
    let (server, name) = with_a_backup();
    let mut person = yes();
    put_back(&server, &name, &mut person).unwrap();
    assert_eq!(
        server.did(),
        format!("safety, stop, put-back, from {name}, up")
    );
    assert_eq!(*server.running.borrow(), "1.1");
    let history = server.history();
    let last = history.restores.last().unwrap();
    assert_eq!((last.succeeded, last.proven), (Some(true), Some(true)));
    assert_eq!(&*last.backup, name);
    // The backup of what is lost is the newest one, and it is in the history with the restore.
    assert_eq!(last.kept, Some(server.backup.get()));
    assert!(history.restore_open().is_none());
    assert_eq!(history.attempts.len(), 1, "it is no change of the version");
    assert!(person.saw.contains("will be LOST"), "{}", person.saw);
    assert!(history.text().contains("data put back to"));
}

#[test]
fn a_backup_of_another_version_or_an_unknown_one_is_refused_before_anything_happens() {
    let (server, _) = with_a_backup();
    let of_update = server.listed.borrow();
    let of_update = of_update.split_whitespace().nth(1).unwrap().to_owned();
    for (name, words) in [
        (
            of_update.as_str(),
            "it was made with 1.0, and 1.1 is in use",
        ),
        (of_update.as_str(), "orcargo rollback --database restore"),
        ("other.sql", "there is no backup with the name other.sql"),
    ] {
        let error = put_back(&server, name, &mut yes()).unwrap_err().to_string();
        assert!(error.contains(words), "{error}");
        assert!(error.ends_with("Nothing was changed"), "{error}");
    }
    assert_eq!(server.did(), "");
    assert_eq!(server.history().restores, Vec::new());
}

#[test]
fn nothing_is_put_back_while_the_last_change_is_not_settled() {
    let (server, name) = with_a_backup();
    *server.breaks.borrow_mut() = "migrate";
    update_to(&server, "1.2").unwrap_err();
    server.done.borrow_mut().clear();
    let error = put_back(&server, &name, &mut yes()).unwrap_err();
    assert!(error.to_string().contains("is not settled"), "{error}");
    assert_eq!(server.did(), "");
}

#[test]
fn a_restore_needs_a_yes_and_a_backup_that_can_be_made() {
    let (server, name) = with_a_backup();
    let mut person = yes();
    person.says_yes = false;
    let refused = put_back(&server, &name, &mut person);
    assert!(matches!(refused, Err(UpdateError::Refused)));
    assert_eq!(server.did(), "");

    *server.breaks.borrow_mut() = "safety";
    let failed = put_back(&server, &name, &mut yes());
    assert!(matches!(failed, Err(UpdateError::NoBackup(_))));
    assert_eq!(server.did(), "safety");
    assert_eq!(server.history().restores, Vec::new());

    // A person can go without, when the data is too broken for a backup.
    server.done.borrow_mut().clear();
    let backup = name.parse().unwrap();
    let without = Wish {
        without_backup: true,
        ..wish(&backup)
    };
    let mut person = yes();
    update::restore_to(&stack(), &server, &mut person, &without).unwrap();
    assert!(person.saw.contains("NO backup of it is made"));
    assert_eq!(server.did(), format!("stop, put-back, from {name}, up"));
    assert_eq!(server.history().restores.last().unwrap().kept, None);
}

/// A command that names its files by the second makes no second one within it, and what it reports then is
/// the time of the first.
#[test]
fn a_backup_made_this_very_second_is_not_taken_for_the_one_that_keeps_what_is_lost() {
    let (server, name) = with_a_backup();
    server.clock.set(server.backup.get());
    server.quick.set(true);
    put_back(&server, &name, &mut yes()).unwrap();
    let history = server.history();
    let last = history.restores.last().unwrap();
    assert!(last.kept.unwrap() > last.made, "{last:?}");
}

#[test]
fn a_backup_that_the_new_one_wrote_over_is_noticed() {
    let (server, name) = with_a_backup();
    server.overwrites.set(true);
    let error = put_back(&server, &name, &mut yes()).unwrap_err();
    assert!(error.to_string().contains("Nothing was changed"), "{error}");
    assert_eq!(server.did(), "safety");
    assert_eq!(server.history().restores, Vec::new());
}

#[test]
fn what_the_page_showed_and_what_the_person_typed_must_still_be_so() {
    let (server, name) = with_a_backup();
    let backup = name.parse().unwrap();
    for wrong in [
        Wish {
            made: Some(START),
            typed: Some("shop"),
            ..wish(&backup)
        },
        Wish {
            typed: Some("shoppe"),
            ..wish(&backup)
        },
    ] {
        let refused = update::restore_to(&stack(), &server, &mut yes(), &wrong);
        assert!(matches!(refused, Err(UpdateError::NotRestored(_))));
    }
    assert_eq!(server.did(), "");
    // The name was typed on the page already, so nobody is asked again.
    let right = Wish {
        made: Some(server.backup.get()),
        typed: Some("shop"),
        ..wish(&backup)
    };
    let mut person = yes();
    person.says_yes = false;
    update::restore_to(&stack(), &server, &mut person, &right).unwrap();
}

#[test]
fn a_restore_that_failed_stops_new_versions_until_one_succeeds() {
    let (server, name) = with_a_backup();
    *server.breaks.borrow_mut() = "put-back";
    let error = put_back(&server, &name, &mut yes()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("The data from before is in the backup of"),
        "{error}"
    );
    let half = format!("safety-{}.sql", server.backup.get());
    let status = status::run(&stack(), &server);
    let finding = status
        .findings
        .iter()
        .find(|finding| finding.label == "last restore");
    assert_eq!(finding.unwrap().outcome, Outcome::Fail);

    *server.breaks.borrow_mut() = "nothing";
    server.done.borrow_mut().clear();
    let held = update_to(&server, "1.2").unwrap_err();
    assert!(matches!(held, UpdateError::Held(_)), "{held}");
    assert!(held.to_string().contains("the last restore did not finish"));
    assert_eq!(server.did(), "");

    server.wait(Duration::from_mins(1));
    put_back(&server, &name, &mut yes()).unwrap();
    // The first of the two backups holds the good data from before; the second one what the failure left.
    put_back(&server, &half, &mut yes()).unwrap();
    let second = server.history().restores.get(1).unwrap().kept.unwrap();
    let error = put_back(&server, &format!("safety-{second}.sql"), &mut yes()).unwrap_err();
    assert!(error.to_string().contains("only partly there"), "{error}");
    update_to(&server, "1.2").unwrap();
}

/// An app from code of which every version up to this one ran, each a day after the one before.
fn from_code(last: u8) -> Server {
    let server = Server::new();
    let env = format!("IMAGE=shop:{}\nKEY=topsecret\nAPP_IMAGE={CODE}\n", day(1));
    server
        .files
        .borrow_mut()
        .insert("/srv/shop/.env".into(), env);
    *server.running.borrow_mut() = day(1);
    server.built.borrow_mut().push(day(1));
    for next in 2..=last {
        server.built.borrow_mut().push(day(next));
        update_code(&server, next).unwrap();
    }
    server.done.borrow_mut().clear();
    server
}

fn day(number: u8) -> String {
    format!("202612{number:02}-100000")
}

fn update_code(server: &Server, to: u8) -> Result<String, UpdateError> {
    let mut person = yes();
    let to = day(to).parse().unwrap();
    update::update(&by_itself(true), server, &mut person, &to).map(|()| person.saw)
}

/// Goes back to a version, and answers with the error and what the person saw.
fn back_to(server: &Server, to: &str, database: Option<Database>) -> (Option<UpdateError>, String) {
    let wish = Back {
        version: &to.parse().unwrap(),
        database,
        made: None,
        agreed: false,
    };
    let mut person = yes();
    let error = update::rollback_to(&by_itself(true), server, &mut person, &wish).err();
    (error, person.saw)
}

fn earlier(server: &Server) -> Vec<String> {
    let list = versions::list(&by_itself(true), server).unwrap();
    list.earlier
        .iter()
        .map(|one| one.version.to_string())
        .collect()
}

#[test]
fn an_app_goes_back_several_versions_on_the_data_of_now_without_a_build_or_a_migration() {
    let server = from_code(4);
    let list = versions::list(&by_itself(true), &server).unwrap();
    assert!(list.source.is_none());
    assert!(list.earlier.iter().all(|one| one.source.is_none()));
    assert_eq!(earlier(&server), [day(3), day(2), day(1)]);
    let (error, saw) = back_to(&server, &day(2), Some(Database::Keep));
    assert!(error.is_none(), "{error:?}");
    assert!(saw.contains("on the data as it is now"), "{saw}");
    assert_eq!(server.did(), "up");
    assert_eq!(*server.running.borrow(), day(2));
    assert_eq!(last_ending(&server), Some(Ending::Succeeded));
    // The way forward is the same.
    assert_eq!(earlier(&server), [day(4), day(3), day(1)]);
}

#[test]
fn a_person_who_agreed_on_the_page_is_not_asked_again_and_gets_the_backup_they_saw() {
    let server = from_code(4);
    let list = versions::list(&by_itself(true), &server).unwrap();
    let seen = list.earlier[1].backup.unwrap();
    let to = day(2).parse().unwrap();
    let back = |made| {
        let wish = Back {
            version: &to,
            database: Some(RESTORE),
            made: Some(made),
            agreed: true,
        };
        let mut says_no = Someone {
            says_yes: false,
            saw: String::new(),
        };
        update::rollback_to(&by_itself(true), &server, &mut says_no, &wish)
    };
    let error = back(seen + 1).unwrap_err().to_string();
    assert!(error.contains("is another one now"), "{error}");
    assert_eq!(server.did(), "");
    back(seen).unwrap();
    assert_eq!(*server.running.borrow(), day(2));
}

#[test]
fn an_app_goes_back_with_the_data_that_the_version_left_and_keeps_the_data_of_now() {
    let server = from_code(4);
    let (error, saw) = back_to(&server, &day(2), Some(RESTORE));
    assert!(error.is_none(), "{error:?}");
    assert!(saw.contains("A backup is made first"), "{saw}");
    // The backup that the update from the second to the third version made.
    let history = server.history();
    let left = history
        .attempts
        .iter()
        .find(|one| one.to.to_string() == day(3));
    let name = history.attempts.last().unwrap().backup.clone().unwrap();
    let made: u64 = name
        .strip_prefix("backup-")
        .and_then(|name| name.strip_suffix(".sql"))
        .unwrap()
        .parse()
        .unwrap();
    let left = left.unwrap();
    assert!(left.started < made && made < left.finished.unwrap());
    assert_eq!(
        server.did(),
        format!("safety, stop, put-back, from {name}, up")
    );
    assert_eq!(*server.running.borrow(), day(2));
}

#[test]
fn a_person_chooses_the_data_and_nothing_changes_before() {
    let server = from_code(3);
    let (error, _) = back_to(&server, &day(1), None);
    let error = error.unwrap().to_string();
    assert!(
        error.contains("--database keep") && error.contains("--database restore"),
        "{error}"
    );
    for (to, why) in [
        (day(3), "already the version in use"),
        (day(9), "not one of the last versions"),
    ] {
        let (error, _) = back_to(&server, &to, Some(Database::Keep));
        assert!(error.unwrap().to_string().contains(why));
    }
    server.built.borrow_mut().remove(0);
    let (error, _) = back_to(&server, &day(1), Some(Database::Keep));
    assert!(error.unwrap().to_string().contains("built again"));
    // Without a backup of its data only the data of now is left.
    server.listed.borrow_mut().clear();
    let (error, _) = back_to(&server, &day(2), Some(RESTORE));
    assert!(error
        .unwrap()
        .to_string()
        .contains("no backup with the data"));
    assert_eq!(server.did(), "");
    assert_eq!(server.written_version(), day(3));
}

#[test]
fn a_version_that_does_not_work_on_the_data_of_now_makes_room_again() {
    let server = from_code(3);
    *server.sick.borrow_mut() = "20261201-100000";
    let (error, _) = back_to(&server, &day(1), Some(Database::Keep));
    let error = error.unwrap().to_string();
    assert!(
        error.ends_with(&format!("Version {} runs again.", day(3))),
        "{error}"
    );
    assert_eq!(*server.running.borrow(), day(3));
    assert_eq!(last_ending(&server), Some(Ending::Restored));
    // It is settled, and there is nothing that plain going back could finish.
    let again = update::rollback(&by_itself(true), &server, &mut yes(), None).unwrap_err();
    assert!(again.to_string().contains("taken back already"), "{again}");
    assert_eq!(earlier(&server), [day(2), day(1)]);
}

#[test]
fn a_way_back_with_data_that_was_cut_off_goes_on_with_the_same_backup() {
    let server = from_code(4);
    *server.breaks.borrow_mut() = "put-back";
    let (error, _) = back_to(&server, &day(2), Some(RESTORE));
    let error = error.unwrap().to_string();
    assert!(error.contains("rollback --database restore"), "{error}");
    let name = server.history().attempts.last().unwrap().backup.clone();
    // Nobody jumps elsewhere from data that may be only partly there.
    let (error, _) = back_to(&server, &day(1), Some(Database::Keep));
    assert!(error.unwrap().to_string().contains("not settled"));
    *server.breaks.borrow_mut() = "nothing";
    server.done.borrow_mut().clear();
    update::rollback(&by_itself(true), &server, &mut yes(), Some(RESTORE)).unwrap();
    let name = name.unwrap();
    assert_eq!(
        server.did(),
        format!("safety, stop, put-back, from {name}, up")
    );
    assert_eq!(server.history().attempts.last().unwrap().backup, Some(name));
    assert_eq!(*server.running.borrow(), day(2));
}

#[test]
fn after_a_way_back_that_failed_the_version_of_before_can_come_back_with_its_data() {
    let server = from_code(3);
    *server.breaks.borrow_mut() = "put-back";
    back_to(&server, &day(1), Some(RESTORE)).0.unwrap();
    *server.breaks.borrow_mut() = "nothing";
    let safety = server.listed.borrow().lines().last().unwrap().to_owned();
    let safety = safety.split_once(' ').unwrap().1.parse().unwrap();
    update_code(&server, 3).unwrap();
    let stack = by_itself(true);
    update::restore_to(&stack, &server, &mut yes(), &wish(&safety)).unwrap();
    assert_eq!(*server.running.borrow(), day(3));
}

#[test]
fn only_the_images_of_the_last_versions_stay_after_an_update() {
    let server = from_code(6);
    assert_eq!(server.built.borrow().len(), 6);
    server.built.borrow_mut().extend([day(7), day(9)]);
    server.used.set("20261201-100000");
    let saw = update_code(&server, 7).unwrap();
    assert!(
        saw.contains("could not be removed: image is being used"),
        "{saw}"
    );
    server.used.set("none");
    server.built.borrow_mut().push(day(8));
    let saw = update_code(&server, 8).unwrap();
    assert!(saw.contains("Removed 2 older images"), "{saw}");
    // The one that waits for its start stays too.
    let mut built = server.built.borrow().clone();
    built.sort();
    assert_eq!(built, (3..=9).map(day).collect::<Vec<_>>());
    assert_eq!(earlier(&server), (3..=7).rev().map(day).collect::<Vec<_>>());
}

#[test]
fn a_stack_that_was_not_made_in_the_panel_goes_back_one_version_only() {
    let server = Server::new();
    update_to(&server, "1.1").unwrap();
    server.done.borrow_mut().clear();
    let (error, _) = back_to(&server, "1.0", Some(Database::Keep));
    assert!(error.unwrap().to_string().contains("made in the panel"));
    assert_eq!(server.did(), "");
}

const OWNER_FILES: &str = include_str!("fixtures/code-app.yaml");
const CODE_COMPOSE: &str = "services:\n  app:\n    image: \"${APP_IMAGE:?}:${APP_VERSION:?}\"\n    pull_policy: never\n    restart: unless-stopped\n    env_file: .env\n";

fn code_with_settings() -> (Server, Stack) {
    let server = Server::new();
    let mut stack = stack_from(OWNER_FILES);
    stack.file = stack.folder.join(config::FILE_NAME);
    let env = format!("APP_VERSION=1.0\nAPP_IMAGE={CODE}\n");
    server.files.borrow_mut().extend([
        (stack.file.clone(), OWNER_FILES.to_owned()),
        (stack.folder.join("compose.yaml"), CODE_COMPOSE.to_owned()),
        (stack.folder.join(".env"), env),
    ]);
    server
        .built
        .borrow_mut()
        .extend(["1.0".to_owned(), "2.0".to_owned()]);
    server.checked.set(false);
    server.health.set("");
    (server, stack)
}

const NEW_LABEL: &str = r#"{"port":3000,"health":"3000/ready","before":"./new-migrate"}"#;
const OLD_LABEL: &str = r#"{"port":80,"health":"80/old","before":"./old-migrate"}"#;

#[test]
fn an_update_uses_the_new_images_command_and_health_page() {
    let (server, stack) = code_with_settings();
    server
        .labels
        .borrow_mut()
        .insert("2.0".to_owned(), NEW_LABEL);
    server
        .labels
        .borrow_mut()
        .insert("1.0".to_owned(), "unreadable current image");
    update::update(&stack, &server, &mut yes(), &"2.0".parse().unwrap()).unwrap();
    let did = server.did();
    assert!(
        did.contains("pull busybox:1.37") && did.contains("./new-migrate"),
        "{did}"
    );
    assert!(!did.contains("./owner-migrate"), "{did}");
    let asked = server.asked.borrow();
    assert!(asked.iter().any(|one| one == "page 2.0 3000/ready"));
    assert!(!asked.iter().any(|one| one.contains("/owner")));
}

#[test]
fn a_failed_update_asks_the_returned_versions_page_without_its_before_command() {
    let (server, stack) = code_with_settings();
    server
        .labels
        .borrow_mut()
        .extend([("1.0".to_owned(), OLD_LABEL), ("2.0".to_owned(), NEW_LABEL)]);
    server.sick_page.set("3000/ready");
    let error = update::update(&stack, &server, &mut yes(), &"2.0".parse().unwrap()).unwrap_err();
    assert!(matches!(error, UpdateError::TakenBack { .. }), "{error}");
    assert_eq!(server.written_version(), "1.0");
    let asked = server.asked.borrow();
    let failed = asked
        .iter()
        .position(|one| one == "page 2.0 3000/ready")
        .unwrap();
    let came_back = asked
        .iter()
        .position(|one| one == "page 1.0 80/old")
        .unwrap();
    assert!(failed < came_back);
    assert!(!server.did().contains("./old-migrate"));
}

#[test]
fn rollback_to_asks_the_earlier_versions_page() {
    let (server, stack) = code_with_settings();
    server
        .labels
        .borrow_mut()
        .extend([("1.0".to_owned(), OLD_LABEL), ("2.0".to_owned(), NEW_LABEL)]);
    update::update(&stack, &server, &mut yes(), &"2.0".parse().unwrap()).unwrap();
    server
        .labels
        .borrow_mut()
        .insert("2.0".to_owned(), "unreadable current image");
    server.done.borrow_mut().clear();
    server.asked.borrow_mut().clear();
    update::rollback_to(
        &stack,
        &server,
        &mut yes(),
        &Back {
            version: &"1.0".parse().unwrap(),
            database: Some(Database::Keep),
            made: None,
            agreed: true,
        },
    )
    .unwrap();
    assert!(server
        .asked
        .borrow()
        .iter()
        .any(|one| one == "page 1.0 80/old"));
    assert!(!server.did().contains("-migrate"));
    server
        .labels
        .borrow_mut()
        .insert("2.0".to_owned(), NEW_LABEL);
    server.sick_page.set("3000/ready");
    let error = update::rollback_to(
        &stack,
        &server,
        &mut yes(),
        &Back {
            version: &"2.0".parse().unwrap(),
            database: Some(Database::Keep),
            made: None,
            agreed: true,
        },
    )
    .unwrap_err();
    assert!(matches!(error, UpdateError::TakenBack { .. }), "{error}");
    assert_eq!(server.written_version(), "1.0");
}

#[test]
fn first_start_uses_code_before_and_the_owner_page_when_the_label_has_no_page() {
    let (server, stack) = code_with_settings();
    server.empty.set(true);
    server.running.borrow_mut().clear();
    server
        .labels
        .borrow_mut()
        .insert("2.0".to_owned(), r#"{"before":"./new-migrate"}"#);
    update::install(&stack, &server, &mut yes(), &"2.0".parse().unwrap()).unwrap();
    assert!(server.did().contains("./new-migrate"));
    assert!(!server.did().contains("./owner-migrate"));
    assert!(server
        .asked
        .borrow()
        .iter()
        .any(|one| one == "page 2.0 80/owner"));
}

#[test]
fn a_bad_label_refuses_an_update_and_is_unknown_in_status() {
    let (server, stack) = code_with_settings();
    server
        .labels
        .borrow_mut()
        .insert("2.0".to_owned(), "broken label");
    let before = server.files.borrow().clone();
    let error = update::update(&stack, &server, &mut yes(), &"2.0".parse().unwrap()).unwrap_err();
    assert!(matches!(error, UpdateError::CodeLabel(_)), "{error}");
    assert_eq!(*server.files.borrow(), before);
    assert_eq!(server.did(), "");
    server.labels.borrow_mut().insert("1.0".to_owned(), "");
    let seen = status::quick(&stack, &server);
    let application = seen
        .findings
        .iter()
        .find(|finding| finding.label == "application")
        .unwrap();
    assert_eq!(application.outcome, Outcome::Unknown);
    assert!(!application.no_check);
    assert!(!server
        .asked
        .borrow()
        .iter()
        .any(|one| one.starts_with("page ")));
}

#[test]
fn inspecting_a_label_requires_our_image_and_the_files_we_made() {
    for (image, hand_edited, read_label) in [
        (CODE, false, true),
        (CODE, true, false),
        ("shop", false, false),
    ] {
        let (server, stack) = code_with_settings();
        server
            .labels
            .borrow_mut()
            .insert("1.0".to_owned(), OLD_LABEL);
        let mut files = server.files.borrow_mut();
        files.insert(
            stack.folder.join(".env"),
            format!("APP_VERSION=1.0\nAPP_IMAGE={image}\n"),
        );
        if hand_edited {
            files.insert(
                stack.folder.join("compose.yaml"),
                format!("{CODE_COMPOSE}# Local change\n"),
            );
        }
        drop(files);
        let seen = status::quick(&stack, &server);
        assert!(seen.findings.iter().any(|one| one.label == "application"));
        let asked = server.asked.borrow();
        assert_eq!(
            asked.iter().any(|one| one.starts_with("label ")),
            read_label
        );
        let page = if read_label { "80/old" } else { "80/owner" };
        assert!(asked.iter().any(|one| one == &format!("page 1.0 {page}")));
    }
}
