//! `watch` against a pretend server and a pretend chat.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a panic here is the failure report"
)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use orcargo::config::{self, Stack};
use orcargo::follow::Seen;
use orcargo::machine::{Machine, Output, RunError};
use orcargo::report::{Finding, Outcome};
use orcargo::watch::{WatchError, Watcher};

const START: u64 = 1_800_000_000;
const TOKEN: &str = "123:bot-secret";
const HOOK: &str = "https://hooks.example.com/invented-path";
const SIGN: &str = "whsec_ZXhhbXBsZS1zaWduaW5nLWtleQ==";
const MAIL_USER: &str = "invented-user";
const MAIL_PASSWORD: &str = "invented-password";
const ALL: &str = "    watch:
      telegram: {token_setting: BOT, chat_setting: CHAT}
      webhook: {url_setting: HOOK, secret_setting: SIGN}
      email: {server_setting: SMTP, user_setting: MAIL_USER, password_setting: MAIL_PASSWORD, from_setting: FROM, to_setting: TO}
";
const MEMORY: &str = "/srv/shop/.orcargo/production/watch.json";

struct EndingDuringRead {
    reads: u8,
    history: String,
    job: PathBuf,
    events: String,
}

struct Server {
    files: RefCell<HashMap<PathBuf, String>>,
    ending_during_read: RefCell<Option<EndingDuringRead>>,
    docker: Cell<bool>,
    state: Cell<&'static str>,
    restarts: Cell<u64>,
    backup_age: Cell<u64>,
    /// What `df` says.
    disk: Cell<&'static str>,
    backup_questions: Cell<u32>,
    certificate: Cell<&'static str>,
    /// The state of the gateway's container; empty when there is none.
    gateway: Cell<&'static str>,
    updating: Cell<bool>,
    lock_path: PathBuf,
    disk_full: Cell<bool>,
    online: Cell<bool>,
    clock: Cell<u64>,
    chat: RefCell<Vec<String>>,
    webhook_status: Cell<u16>,
    webhooks: RefCell<Vec<serde_json::Value>>,
    webhook_attempts: RefCell<Vec<serde_json::Value>>,
    mail_online: Cell<bool>,
    mail: RefCell<Vec<String>>,
    mail_attempts: RefCell<Vec<String>>,
    break_after_webhook: Cell<bool>,
    /// Every text that was written into a file, in order.
    written: RefCell<Vec<String>>,
}

impl Server {
    fn new() -> Self {
        Self {
            files: RefCell::new(HashMap::from([(
                "/srv/shop/.env".into(),
                format!("BOT={TOKEN}\nCHAT=-42\nHOOK={HOOK}\nSIGN={SIGN}\nSMTP=smtps://mail.example.com\nMAIL_USER={MAIL_USER}\nMAIL_PASSWORD={MAIL_PASSWORD}\nFROM=alerts@example.com\nTO=ann@example.com\n"),
            )])),
            ending_during_read: RefCell::default(),
            docker: Cell::new(true),
            state: Cell::new("running"),
            restarts: Cell::new(0),
            backup_age: Cell::new(3_600),
            disk: Cell::new("head\n/dev/a 100 41 59 41% /\n"),
            backup_questions: Cell::new(0),
            certificate: Cell::new("Jan  1 00:00:00 2030 GMT"),
            gateway: Cell::new(""),
            updating: Cell::new(false),
            lock_path: PathBuf::from("/srv/shop/.orcargo/production/lock"),
            disk_full: Cell::new(false),
            online: Cell::new(true),
            clock: Cell::new(START),
            chat: RefCell::default(),
            webhook_status: Cell::new(200),
            webhooks: RefCell::default(),
            webhook_attempts: RefCell::default(),
            mail_online: Cell::new(true),
            mail: RefCell::default(),
            mail_attempts: RefCell::default(),
            break_after_webhook: Cell::new(false),
            written: RefCell::default(),
        }
    }

    /// Looks a number of times, one minute apart, and gives what arrived in the chat.
    fn look(&self, watcher: &mut Watcher<'_>, times: u32) -> Vec<String> {
        for _ in 0..times {
            self.clock.set(self.clock.get() + 60);
            for line in watcher.look() {
                assert!(!line.contains("bot-secret"), "{line}");
            }
        }
        self.chat.take()
    }

    fn stays_silent(&self, watcher: &mut Watcher<'_>, times: u32) {
        assert_eq!(self.look(watcher, times), Vec::<String>::new());
    }
}

impl Server {
    fn webhook(&self, args: &[&str], input: &str) -> Output {
        assert!(input.contains(HOOK));
        let body = config_value(input, "data-binary").unwrap();
        let prefix = |key: &str| format!("header = \"{key}: ");
        let header = |key: &str| {
            let prefix = prefix(key);
            input
                .lines()
                .find_map(|line| line.strip_prefix(prefix.as_str())?.strip_suffix('"'))
        };
        let signature = header("webhook-signature").unwrap();
        assert!(args.iter().all(|arg| !arg.contains(signature)));
        let secret: orcargo::secret::Secret = SIGN.as_bytes().to_vec().into();
        let mut check =
            orcargo::webhook::signature::Check::begin(&secret, header, self.clock.get()).unwrap();
        check.read(body.as_bytes());
        assert!(check.is_right());
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["id"].as_str(), header("webhook-id"));
        self.webhook_attempts.borrow_mut().push(json.clone());
        let status = self.webhook_status.get();
        if (200..300).contains(&status) {
            self.webhooks.borrow_mut().push(json);
        }
        assert!(!self.break_after_webhook.get(), "delivery interrupted");
        good(status.to_string())
    }
}

fn config_value(input: &str, name: &str) -> Option<String> {
    let prefix = format!("{name} = \"");
    let mut chars = input
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str())?.strip_suffix('"'))?
        .chars();
    let mut value = String::new();
    while let Some(ch) = chars.next() {
        value.push(if ch == '\\' {
            match chars.next()? {
                'n' => '\n',
                'r' => '\r',
                other => other,
            }
        } else {
            ch
        });
    }
    Some(value)
}

fn good(stdout: impl Into<String>) -> Output {
    Output {
        success: true,
        stdout: stdout.into(),
        stderr: String::new(),
    }
}

impl Machine for Server {
    fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
        let line = format!("{program} {}", args.join(" "));
        if line.contains("docker info") && !self.docker.get() {
            return Err(RunError::Missing("docker".to_owned()));
        }
        Ok(if line.contains("docker info") {
            good(r#"{"ServerVersion":"27","MemTotal":1,"DockerRootDir":"/"}"#)
        } else if line.contains("config --format") {
            good(r#"{"services":{"app":{}}}"#)
        } else if line.contains("{{json .Names}}") {
            let state = self.gateway.get();
            let fields = [
                "orcargo-gateway",
                "g1",
                state,
                "orcargo-gateway",
                "",
                "",
                "",
                "",
                "/srv/data",
                "443",
                "caddy",
                "10.213.217.2",
                "",
                "443",
                "yes",
            ];
            let row: Vec<String> = fields.iter().map(|one| format!("\"{one}\"")).collect();
            good(if state.is_empty() {
                String::new()
            } else {
                row.join("\t")
            })
        } else if line.contains("ps -a") {
            good(format!(
                r#"{{"Name":"shop-app-1","Service":"app","Image":"shop:1.0","State":"{}","Status":"since a moment"}}"#,
                self.state.get()
            ))
        } else if line.contains("{{json .State}}") {
            good(format!(
                r#"{{"State":{{"Status":"{}","ExitCode":1,"OOMKilled":false,"Health":{{"Log":[{{"ExitCode":1,"Output":"operator-only output"}}]}}}},"RestartCount":{}}}"#,
                self.state.get(),
                self.restarts.get()
            ))
        } else if line.contains("docker inspect") {
            good(format!("{} /shop-app-1\n", self.restarts.get()))
        } else if line.contains("df -Pk") {
            good(self.disk.get())
        } else if line.contains("last-backup") {
            self.backup_questions.set(self.backup_questions.get() + 1);
            good((self.clock.get() - self.backup_age.get()).to_string())
        } else if line.contains("--verbose") {
            Output {
                success: true,
                stdout: String::new(),
                stderr: format!("*  expire date: {}\n", self.certificate.get()),
            }
        } else if line.contains("curl") {
            good("200")
        } else {
            panic!("unexpected: {line}")
        })
    }

    fn feed(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        _: Duration,
    ) -> Result<Output, RunError> {
        assert_eq!(program, "curl");
        assert_eq!(args.first(), Some(&"--disable"));
        for secret in [
            TOKEN,
            "bot-secret",
            HOOK,
            SIGN,
            MAIL_USER,
            MAIL_PASSWORD,
            "alerts@example.com",
            "ann@example.com",
            "smtps://mail.example.com",
        ] {
            assert!(args.iter().all(|arg| !arg.contains(secret)));
        }
        if input.contains("mail-from = ") {
            self.mail_attempts.borrow_mut().push(input.to_owned());
            if self.mail_online.get() {
                self.mail.borrow_mut().push(input.to_owned());
                return Ok(good(""));
            }
            return Ok(Output {
                stderr: "curl: (67) invented reply".to_owned(),
                ..Output::default()
            });
        }
        if !input.contains("https://api.telegram.org/bot") {
            return Ok(self.webhook(args, input));
        }
        assert!(input.contains(&format!("https://api.telegram.org/bot{TOKEN}/sendMessage")));
        assert!(input.contains("chat_id=-42"), "{input}");
        if !self.online.get() {
            return Ok(Output {
                success: false,
                stdout: String::new(),
                stderr: format!("curl: no way to bot{TOKEN}"),
            });
        }
        let text = input.split_once("text=").unwrap().1.trim_end();
        self.chat
            .borrow_mut()
            .push(text.trim_end_matches('"').replace("\\n", "\n"));
        Ok(good(r#"{"ok":true}"#))
    }

    fn step(&self, _: &str, _: &[(&str, &str)], _: &mut dyn FnMut(&str)) -> Result<bool, RunError> {
        unreachable!("watch changes nothing")
    }

    fn read(&self, path: &Path) -> std::io::Result<String> {
        let text = self.files.borrow().get(path).cloned();
        if path.ends_with("history.jsonl") {
            let mut ending = self.ending_during_read.borrow_mut();
            if let Some(pending) = ending.as_mut() {
                pending.reads -= 1;
                if pending.reads == 0 {
                    let ready = ending.take().unwrap();
                    self.files
                        .borrow_mut()
                        .insert(path.to_owned(), ready.history);
                    std::fs::write(ready.job, ready.events).unwrap();
                }
            }
        }
        text.ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }

    fn replace(&self, path: &Path, text: &str) -> std::io::Result<()> {
        self.written.borrow_mut().push(text.to_owned());
        if self.disk_full.get() {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        self.files
            .borrow_mut()
            .insert(path.to_owned(), text.to_owned());
        Ok(())
    }

    fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!("only init makes a file")
    }
    fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
        unreachable!("only init lists a folder")
    }
    fn append(&self, path: &Path, line: &str) -> std::io::Result<()> {
        self.replace(path, line)
    }

    fn has_variable(&self, _: &str) -> bool {
        false
    }

    fn locked(&self, path: &Path) -> bool {
        assert_eq!(path, self.lock_path.as_path());
        self.updating.get()
    }

    fn wait(&self, _: Duration) {}

    fn exists(&self, path: &Path) -> bool {
        path == Path::new("/") || self.files.borrow().contains_key(path)
    }

    fn port_in_use(&self, _: &str, _: u16) -> bool {
        false
    }

    fn now(&self) -> u64 {
        self.clock.get()
    }
}

fn stack_with(watch: &str) -> Stack {
    let folder =
        std::env::temp_dir().join(format!("orcargo-watch-{:?}", std::thread::current().id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(config::FILE_NAME);
    let text = format!(
        "
version: 1
name: shop
environments:
  production:
    compose_file: compose.yaml
    env_file: .env
    health: {{url: 'https://shop.example.com/up'}}
    backup: {{max_age: 26h, last_backup_command: ./last-backup.sh}}
{watch}"
    );
    std::fs::write(&path, text).unwrap();
    let mut stack = config::load(&path, None).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    stack.folder = "/srv/shop".into();
    stack
}

fn stack() -> Stack {
    stack_with("    watch: {telegram: {token_setting: BOT, chat_setting: CHAT}}\n")
}

#[test]
fn a_healthy_stack_is_silent() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.stays_silent(&mut watcher, 60);
}

#[test]
fn a_stopped_service_is_told_once_and_once_more_when_it_is_over() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.state.set("exited");
    server.stays_silent(&mut watcher, 1);
    let told = server.look(&mut watcher, 30);
    assert_eq!(told, ["shop production\n🔴 app: exited: since a moment; It ended with an error (exit code 1)."]);
    server.state.set("running");
    let told = server.look(&mut watcher, 30);
    assert_eq!(
        told,
        ["shop production\n🟢 app: over after 32 minutes; runs; it has no health check"]
    );
}

#[test]
fn one_bad_minute_is_not_told() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    for state in ["exited", "running", "exited", "running", "running"] {
        server.state.set(state);
        server.stays_silent(&mut watcher, 1);
    }
}

#[test]
fn an_old_backup_is_told_once_and_once_more_when_there_is_a_new_one() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.look(&mut watcher, 1);
    server.backup_age.set(27 * 3_600);
    let told = server.look(&mut watcher, 60);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("🔴 backup: 27 hours ago"), "{told:?}");
    server.backup_age.set(60);
    let told = server.look(&mut watcher, 60);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("🟢 backup: over after"), "{told:?}");
}

#[test]
fn a_disk_that_cannot_be_looked_at_is_no_good_news() {
    let (server, stack) = (Server::new(), stack());
    server.disk.set("head\n/dev/a 100 97 3 97% /\n");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    let told = server.look(&mut watcher, 10);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("🔴 disk"), "{told:?}");
    // Nobody knows how full it is now: the problem is neither over nor new.
    server.disk.set("");
    server.stays_silent(&mut watcher, 60);
    server.disk.set("head\n/dev/a 100 41 59 41% /\n");
    let told = server.look(&mut watcher, 60);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("🟢 disk: over after"), "{told:?}");
}

#[test]
fn a_problem_ends_when_its_setting_is_taken_away() {
    let (server, mut stack) = (Server::new(), stack());
    server.backup_age.set(27 * 3_600);
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    assert_eq!(server.look(&mut watcher, 10).len(), 1);
    stack.settings.backup = None;
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    let told = server.look(&mut watcher, 10);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("🟢 backup: over after"), "{told:?}");
}

#[test]
fn a_good_backup_is_not_asked_for_every_minute() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.look(&mut watcher, 60);
    assert_eq!(server.backup_questions.get(), 4);
}

#[test]
fn a_service_that_keeps_restarting_is_told_although_it_runs() {
    let (server, stack) = (Server::new(), stack());
    // Restarts from before the watching are old news.
    server.restarts.set(40);
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.look(&mut watcher, 5);
    let mut told = Vec::new();
    for count in 41..46 {
        server.restarts.set(count);
        told.extend(server.look(&mut watcher, 1));
    }
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("🔴 app: restarted 3 times or more")
            && told[0].contains("; It runs now. Docker started it again 44 times."),
        "{told:?}"
    );
    let told = server.look(&mut watcher, 30);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("🟢 app"), "{told:?}");
}

#[test]
fn a_certificate_that_ends_soon_is_told() {
    let (server, stack) = (Server::new(), stack());
    // START is 15 January 2027.
    server.certificate.set("Jan 20 08:00:00 2027 GMT");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    let told = server.look(&mut watcher, 10);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("🔴 certificate: valid for 4 days more"),
        "{told:?}"
    );
}

#[test]
fn an_update_is_not_a_problem() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.look(&mut watcher, 2);
    server.updating.set(true);
    server.state.set("exited");
    server.stays_silent(&mut watcher, 20);
    server.updating.set(false);
    server.state.set("running");
    server.stays_silent(&mut watcher, 20);
}

#[test]
fn what_cannot_be_sent_arrives_later_with_its_time() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.online.set(false);
    server.state.set("exited");
    server.stays_silent(&mut watcher, 10);
    server.state.set("running");
    server.stays_silent(&mut watcher, 10);
    server.online.set(true);
    let told = server.look(&mut watcher, 10);
    assert_eq!(told.len(), 1, "{told:?}");
    let lines: Vec<&str> = told[0].lines().collect();
    assert_eq!(lines.len(), 3, "{told:?}");
    assert!(lines[1].starts_with("🔴 app") && lines[1].ends_with("(2027-01-15 08:02:00+00)"));
    assert!(lines[2].starts_with("🟢 app"), "{told:?}");
}

#[test]
fn a_stack_without_a_watch_part_is_watched_and_tells_only_a_chat_that_is_given() {
    let (server, stack) = (Server::new(), stack_with(""));
    let mut watcher = Watcher::of_app(&stack, &server);
    assert!(watcher.test().is_err(), "there is nobody to test");
    server.state.set("exited");
    // Seen and remembered, told to nobody, and not kept for later.
    server.stays_silent(&mut watcher, 30);
    assert_eq!(orcargo::watch::alerts(&stack, &server).problems.len(), 1);
    assert_eq!(orcargo::watch::alerts(&stack, &server).waiting, 0);
    let chat = || orcargo::telegram::Chat::direct(TOKEN.to_owned(), "-42".to_owned());
    watcher.tell_through(orcargo::destinations::Destinations::chat(chat()));
    server.stays_silent(&mut watcher, 5);
    server.state.set("running");
    let told = server.look(&mut watcher, 5);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("shop production\n🟢 app: over after"));
    // Telegram cannot be reached: what it says back holds the token, and the log does not.
    server.online.set(false);
    server.state.set("exited");
    server.stays_silent(&mut watcher, 5);
    assert_eq!(orcargo::watch::alerts(&stack, &server).waiting, 1);
    // Taken away again: nobody is told, and nothing waits for whoever comes next.
    watcher.tell_through(orcargo::destinations::Destinations::default());
    server.online.set(true);
    server.stays_silent(&mut watcher, 5);
    assert_eq!(orcargo::watch::alerts(&stack, &server).waiting, 0);
}

/// It would be sent to a chat that is set after a crash, however old it is then.
#[test]
fn without_a_chat_no_message_is_written_down_as_waiting() {
    let server = Server::new();
    let stack = stack();
    let mut watcher = Watcher::of_app(&stack, &server);
    server.state.set("exited");
    server.look(&mut watcher, 3);
    let written = server.written.take();
    assert!(written.iter().any(|text| text.contains("exited")));
    for text in written {
        assert!(text.contains(r#""waiting":[]"#), "{text}");
    }
}

#[test]
fn a_restarted_watcher_remembers_what_it_told() {
    let (server, stack) = (Server::new(), stack());
    server.state.set("exited");
    let mut count = 0;
    // As `watch --once` from a scheduler: every look is a new program.
    for _ in 0..10 {
        let mut watcher = Watcher::new(&stack, &server).unwrap();
        count += server.look(&mut watcher, 1).len();
    }
    assert_eq!(count, 1);
}

#[test]
fn without_docker_there_is_one_problem_and_none_is_over() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.state.set("exited");
    assert_eq!(server.look(&mut watcher, 3).len(), 1);
    server.docker.set(false);
    let told = server.look(&mut watcher, 10);
    assert_eq!(
        told,
        ["shop production\n🔴 docker: `docker` is not installed"]
    );
    server.docker.set(true);
    let told = server.look(&mut watcher, 10);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("🟢 docker") && !told[0].contains("app"),
        "{told:?}"
    );
}

#[test]
fn a_full_disk_does_not_stop_the_alert() {
    let (server, stack) = (Server::new(), stack());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.disk_full.set(true);
    server.state.set("exited");
    assert_eq!(server.look(&mut watcher, 10).len(), 1);
}

#[test]
fn watching_needs_its_settings() {
    let server = Server::new();
    let nothing = stack_with("");
    assert!(matches!(
        Watcher::new(&nothing, &server),
        Err(WatchError::NotSet(_))
    ));
    let other = stack_with("    watch: {telegram: {token_setting: NOPE, chat_setting: CHAT}}\n");
    let error = Watcher::new(&other, &server).err().unwrap().to_string();
    assert!(error.contains("`NOPE`"), "{error}");
}

#[test]
fn a_certificate_that_cannot_be_looked_at_is_no_good_news() {
    let (server, stack) = (Server::new(), stack());
    server.certificate.set("Jan 20 08:00:00 2027 GMT");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    assert_eq!(server.look(&mut watcher, 10).len(), 1);
    // Nothing answers, so no end date is read: the problem is neither over nor new.
    server.certificate.set("");
    server.stays_silent(&mut watcher, 60);
    server.certificate.set("Jan  1 00:00:00 2030 GMT");
    let told = server.look(&mut watcher, 60);
    assert!(
        told[0].contains("\u{1f7e2} certificate: over after"),
        "{told:?}"
    );
}

const GATEWAY: &str = "/srv/data/gateway.json";

/// The file of a public gateway that serves one name of the stack, given to Caddy this long ago.
fn a_public_name(server: &Server, ago: u64) {
    let file = format!(
        r#"{{"installed":true,"port":80,"public":true,"https_port":443,"names":[{{"name":"shop.example.com",
        "stack":"shop","environment":"production","folder":"/srv/shop","certificate":true,"given":{}}}]}}"#,
        START - ago
    );
    server.files.borrow_mut().insert(GATEWAY.into(), file);
}

#[test]
fn a_file_of_the_gateway_that_breaks_ends_no_problem() {
    let (server, stack) = (Server::new(), stack());
    a_public_name(&server, 0);
    server.gateway.set("exited");
    let mut watcher = Watcher::new(&stack, &server)
        .unwrap()
        .names_in("/srv/data".into());
    // Everything else is good, so the slow answers are kept from before the file breaks.
    let told = server.look(&mut watcher, 5);
    assert!(told[0].contains("gateway of names"), "{told:?}");
    server
        .files
        .borrow_mut()
        .insert(GATEWAY.into(), "{".to_owned());
    server.stays_silent(&mut watcher, 60);
}

#[test]
fn a_certificate_problem_stays_while_the_file_of_the_gateway_is_broken() {
    let (server, stack) = (Server::new(), stack());
    a_public_name(&server, 0);
    server.gateway.set("running");
    server.certificate.set("Jan 20 08:00:00 2027 GMT");
    let mut watcher = Watcher::new(&stack, &server)
        .unwrap()
        .names_in("/srv/data".into());
    let told = server.look(&mut watcher, 5);
    assert!(told[0].contains("certificate shop.example.com"), "{told:?}");
    server
        .files
        .borrow_mut()
        .insert(GATEWAY.into(), "{".to_owned());
    server.stays_silent(&mut watcher, 60);
}

#[test]
fn a_certificate_problem_ends_when_the_settings_no_longer_name_an_address() {
    let mut stack = stack();
    stack.settings.health.certificate = Some(config::CertificateConfig {
        address_setting: "APP_URL".to_owned(),
    });
    let server = Server::new();
    let env = |address: &str| {
        let text = format!("BOT={TOKEN}\nCHAT=-42\n{address}");
        server
            .files
            .borrow_mut()
            .insert("/srv/shop/.env".into(), text);
    };
    env("APP_URL=https://shop.example.com\n");
    server.certificate.set("Jan 20 08:00:00 2027 GMT");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    assert_eq!(server.look(&mut watcher, 5).len(), 1);
    for gone in ["APP_URL=\n", "", "APP_URL=http://shop.example.com\n"] {
        env("APP_URL=https://shop.example.com\n");
        server.look(&mut watcher, 20);
        env(gone);
        let told = server.look(&mut watcher, 20);
        assert!(
            told[0].contains("certificate: over after"),
            "{gone}: {told:?}"
        );
    }
}

#[test]
fn a_name_that_has_no_certificate_after_a_day_is_told() {
    let (server, stack) = (Server::new(), stack());
    server.gateway.set("running");
    server.certificate.set("");
    // Asked for a moment ago: that is no problem yet.
    a_public_name(&server, 0);
    let mut watcher = Watcher::new(&stack, &server)
        .unwrap()
        .names_in("/srv/data".into());
    server.stays_silent(&mut watcher, 30);
    a_public_name(&server, 90_000);
    let mut watcher = Watcher::new(&stack, &server)
        .unwrap()
        .names_in("/srv/data".into());
    let told = server.look(&mut watcher, 30);
    assert!(
        told[0].contains("certificate shop.example.com: no certificate"),
        "{told:?}"
    );
}

const HISTORY: &str = "/srv/shop/.orcargo/production/history.jsonl";

/// A stack whose backup is due 10 minutes after [`START`], at 08:10.
fn stack_with_a_schedule() -> Stack {
    let mut stack = stack();
    let backup = stack.settings.backup.as_mut().unwrap();
    backup.command = Some("./backup.sh".to_owned());
    let times = vec!["08:10".parse().unwrap()];
    backup.schedule = Some(times.try_into().unwrap());
    stack
}

impl Server {
    /// Writes a backup that begins now, and how it ended when it did.
    fn backs_up(&self, succeeded: Option<bool>) {
        let now = self.clock.get();
        let begun = format!(r#"{{"event":"backup_started","time":{now},"by":null}}"#);
        let ended = succeeded.map_or_else(String::new, |good| {
            format!(r#"{{"event":"backup_finished","time":{now},"succeeded":{good}}}"#)
        });
        let text = format!("{begun}\n{ended}\n");
        self.files
            .borrow_mut()
            .entry(HISTORY.into())
            .or_default()
            .push_str(&text);
    }

    fn schedule_says(&self, stack: &Stack) -> (Outcome, String) {
        let finding = orcargo::status::run(stack, self)
            .findings
            .into_iter()
            .find(|finding| finding.label == "backup schedule")
            .unwrap();
        (finding.outcome, finding.detail.into_string())
    }
}

#[test]
fn a_backup_is_started_once_at_its_time_and_again_the_next_day() {
    let (server, stack) = (Server::new(), stack_with_a_schedule());
    let started = Cell::new(0);
    let start = || {
        started.set(started.get() + 1);
        Ok(true)
    };
    let watcher = || Watcher::new(&stack, &server).unwrap().backing_up(&start);
    let mut first = watcher();
    server.stays_silent(&mut first, 9);
    assert_eq!(started.get(), 0);
    server.stays_silent(&mut first, 1);
    assert_eq!(started.get(), 1);
    // It has not written anything yet, and the program that watches starts again.
    server.stays_silent(&mut first, 2);
    let mut second = watcher();
    server.stays_silent(&mut second, 2);
    assert_eq!(started.get(), 1);
    server.backs_up(Some(true));
    server.stays_silent(&mut second, 60);
    assert_eq!(server.schedule_says(&stack).0, Outcome::Ok);
    server.clock.set(START + 86_400);
    server.stays_silent(&mut second, 10);
    assert_eq!(started.get(), 2);
}

#[test]
fn a_time_that_came_before_the_first_look_at_a_new_schedule_counts() {
    let server = Server::new();
    // Looked at until 08:09 without a schedule, which is set before the next look.
    let before = stack();
    server.stays_silent(&mut Watcher::new(&before, &server).unwrap(), 9);
    server.clock.set(server.clock.get() + 30);
    let (stack, started) = (stack_with_a_schedule(), Cell::new(0));
    let start = || {
        started.set(started.get() + 1);
        Ok(true)
    };
    let mut watcher = Watcher::new(&stack, &server).unwrap().backing_up(&start);
    server.stays_silent(&mut watcher, 1);
    assert_eq!(started.get(), 1);

    // After a long time without a look, nobody knows when it was set.
    let server = Server::new();
    server.stays_silent(&mut Watcher::new(&before, &server).unwrap(), 1);
    server.clock.set(START + 30 * 60);
    let mut watcher = Watcher::new(&stack, &server).unwrap().backing_up(&start);
    server.stays_silent(&mut watcher, 60);
    assert_eq!(started.get(), 1);
}

#[test]
fn a_backup_waits_for_a_change_that_runs() {
    let (server, stack) = (Server::new(), stack_with_a_schedule());
    let (asked, free) = (Cell::new(0), Cell::new(false));
    let start = || {
        asked.set(asked.get() + 1);
        Ok(free.get())
    };
    let mut watcher = Watcher::new(&stack, &server).unwrap().backing_up(&start);
    server.stays_silent(&mut watcher, 1);
    server.updating.set(true);
    server.stays_silent(&mut watcher, 20);
    assert_eq!(asked.get(), 0);
    // A change that was ordered and does not hold the stack yet.
    server.updating.set(false);
    server.stays_silent(&mut watcher, 2);
    assert_eq!(asked.get(), 2);
    free.set(true);
    server.stays_silent(&mut watcher, 5);
    assert_eq!(asked.get(), 3);
}

#[test]
fn a_backup_that_failed_or_was_missed_is_told_until_one_is_made() {
    let (server, stack) = (Server::new(), stack_with_a_schedule());
    let start = || Err(std::io::ErrorKind::OutOfMemory.into());
    let mut watcher = Watcher::new(&stack, &server).unwrap().backing_up(&start);
    server.stays_silent(&mut watcher, 60);
    let told = server.look(&mut watcher, 20);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("🔴 backup schedule: the one of 2027-01-15 08:10:00+00 was missed"),
        "{told:?}"
    );
    assert_eq!(server.schedule_says(&stack).0, Outcome::Fail);
    server.backs_up(Some(true));
    let told = server.look(&mut watcher, 5);
    assert!(told[0].contains("🟢 backup schedule: over"), "{told:?}");
    server.backs_up(Some(false));
    let told = server.look(&mut watcher, 5);
    assert_eq!(told, ["shop production\n❌ backup failed"]);
}

#[test]
fn a_schedule_that_nobody_follows_is_no_good_news() {
    let (server, mut stack) = (Server::new(), stack_with_a_schedule());
    let (outcome, why) = server.schedule_says(&stack);
    assert_eq!(outcome, Outcome::Fail);
    assert!(why.contains("nothing makes these backups now"), "{why}");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.stays_silent(&mut watcher, 1);
    assert_eq!(server.schedule_says(&stack).0, Outcome::Ok);
    // Other times, which the program that watches has not read.
    let times = vec!["22:00".parse().unwrap()];
    stack.settings.backup.as_mut().unwrap().schedule = Some(times.try_into().unwrap());
    let (outcome, why) = server.schedule_says(&stack);
    assert_eq!(outcome, Outcome::Warn);
    assert!(why.contains("not followed yet"), "{why}");
    server.clock.set(START + 3_600);
    assert_eq!(server.schedule_says(&stack).0, Outcome::Fail);
}

#[test]
fn a_schedule_is_only_taken_with_a_command_and_somebody_who_watches() {
    let load = |backup: &str, watch: &str| {
        let text = format!(
            "version: 1\nname: shop\nenvironments:\n  production:\n    compose_file: c.yaml\n    env_file: .env\n    backup: {{max_age: 26h, last_backup_command: ./last.sh, {backup}}}\n{watch}"
        );
        let config = config::parse(&text, Path::new("orcargo.yaml"));
        config.and_then(|config| {
            let (name, environment) = config.environments().next().unwrap();
            environment.verify(name)
        })
    };
    let watch = "    watch: {telegram: {token_setting: BOT, chat_setting: CHAT}}\n";
    let command = "command: ./backup.sh";
    // With and without quotes.
    load(&format!("{command}, schedule: ['02:30', \"14:00\"]"), watch).unwrap();
    load(&format!("{command}, schedule: [02:30]"), watch).unwrap();
    for (backup, watch, why) in [
        (
            "schedule: ['02:30']".to_owned(),
            watch,
            "`backup.command` is missing",
        ),
        (
            format!("{command}, schedule: ['02:30']"),
            "",
            "`watch` is missing",
        ),
        (
            format!("{command}, schedule: ['2:30']"),
            watch,
            "not a time of the day",
        ),
        (format!("{command}, schedule: []"), watch, "1 to 24 times"),
    ] {
        let error = load(&backup, watch).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
}

#[test]
fn a_commit_that_does_not_go_live_is_told_until_the_next_one_does() {
    let (server, stack) = (Server::new(), stack());
    let outcome = Cell::new(Outcome::Fail);
    let asked = Cell::new(0);
    let follow = || {
        asked.set(asked.get() + 1);
        Seen {
            begun: None,
            finding: Some(Finding::new("new commits", outcome.get(), "commit 1111111")),
        }
    };
    let watcher = || Watcher::new(&stack, &server).unwrap().following(&follow);
    let mut first = watcher();
    // Two looks in a row have to see it, and each look tells what the one before was answered.
    server.stays_silent(&mut first, 2);
    let told = server.look(&mut first, 1);
    assert!(
        told[0].contains("🔴 new commits: commit 1111111"),
        "{told:?}"
    );
    // The program that watches starts again and knows nothing yet: that ends no problem.
    let mut second = watcher();
    server.stays_silent(&mut second, 3);
    outcome.set(Outcome::Unknown);
    server.stays_silent(&mut second, 3);
    outcome.set(Outcome::Ok);
    let told = server.look(&mut second, 3);
    assert!(told[0].contains("🟢 new commits: over"), "{told:?}");
    // While the stack is changed the server is left alone.
    let before = asked.get();
    server.updating.set(true);
    server.stays_silent(&mut second, 2);
    assert_eq!(asked.get(), before);
}

#[test]
fn each_commit_that_does_not_go_live_is_told_of_its_own() {
    let (server, stack) = (Server::new(), stack());
    let begun = Cell::new(false);
    let (outcome, commit) = (Cell::new(Outcome::Fail), Cell::new("commit 1111111"));
    let follow = || Seen {
        begun: begun.take().then(|| format!("{} is built", commit.get())),
        finding: Some(Finding::new("new commits", outcome.get(), commit.get())),
    };
    let watcher = || Watcher::new(&stack, &server).unwrap().following(&follow);
    let mut first = watcher();
    let told = server.look(&mut first, 3);
    assert!(
        told[0].contains("🔴 new commits: commit 1111111"),
        "{told:?}"
    );
    // The commit that should have mended it fails too, and the program starts again while it is built.
    begun.set(true);
    outcome.set(Outcome::Unknown);
    commit.set("commit 2222222");
    server.stays_silent(&mut first, 1);
    let mut second = watcher();
    server.stays_silent(&mut second, 1);
    outcome.set(Outcome::Fail);
    server.stays_silent(&mut second, 2);
    let told = server.look(&mut second, 1);
    assert!(
        told[0].contains("🔴 new commits: commit 2222222"),
        "{told:?}"
    );
    server.stays_silent(&mut second, 3);
    // One that works ends it, however many were tried before.
    begun.set(true);
    outcome.set(Outcome::Ok);
    let told = server.look(&mut second, 3);
    assert!(told[0].contains("🟢 new commits: over"), "{told:?}");
    server.stays_silent(&mut second, 3);
}

const STOPPED: &str = "🔴 app: exited: since a moment; It ended with an error (exit code 1).";

fn mail_lines(mail: &str) -> Vec<String> {
    let body = config_value(mail, "form-string").unwrap();
    let mut lines: Vec<_> = body.split("\r\n").map(str::to_owned).collect();
    assert_eq!(lines.remove(0), "=shop production");
    assert_eq!(
        lines.pop().unwrap(),
        "orcargo status, or the page of the panel, says why."
    );
    assert_eq!(lines.pop().unwrap(), "");
    lines
}

fn assert_new(server: &Server, messages: &[String], chat: &[&str], plain: &[&str]) {
    let chat_lines: Vec<_> = messages
        .iter()
        .flat_map(|message| {
            let mut lines = message.lines();
            assert_eq!(lines.next(), Some("shop production"));
            lines
        })
        .collect();
    assert_eq!(chat_lines, chat);
    let sent = server.webhooks.take();
    let bodies: Vec<_> = sent
        .iter()
        .map(|body| body["text"].as_str().unwrap())
        .collect();
    let expected: Vec<_> = plain
        .iter()
        .map(|line| format!("shop production: {line}"))
        .collect();
    assert_eq!(bodies, expected);
    let sent = server.mail.take();
    let mailed: Vec<_> = sent.iter().flat_map(|mail| mail_lines(mail)).collect();
    assert_eq!(mailed, plain);
}

fn check_looks(
    server: &Server,
    watcher: &mut Watcher<'_>,
    times: u32,
    chat: &[&str],
    plain: &[&str],
) {
    assert_new(server, &server.look(watcher, times), chat, plain);
}

#[test]
fn all_three_receive_the_problem_and_only_chat_receives_its_detail() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.state.set("exited");
    check_looks(&server, &mut watcher, 5, &[STOPPED], &["Problem: app"]);
    assert_eq!(server.mail_attempts.borrow().len(), 1);
    assert_eq!(server.webhook_attempts.borrow().len(), 1);
}

#[test]
fn only_the_failed_destination_retries_its_line() {
    for status in [302, 500] {
        let (server, stack) = (Server::new(), stack_with(ALL));
        let mut watcher = Watcher::new(&stack, &server).unwrap();
        server.webhook_status.set(status);
        server.state.set("exited");
        assert_eq!(
            server.look(&mut watcher, 2),
            [format!("shop production\n{STOPPED}")]
        );
        assert_eq!(mail_lines(&server.mail.take()[0]), ["Problem: app"]);
        assert!(server.webhooks.borrow().is_empty());
        assert_eq!(orcargo::watch::alerts(&stack, &server).waiting, 1);
        let state: serde_json::Value =
            serde_json::from_str(&server.read(Path::new(MEMORY)).unwrap()).unwrap();
        assert_eq!(state["waiting"][0]["webhook"], true);
        assert_eq!(state["waiting"][0]["chat"], false);
        assert_eq!(state["waiting"][0]["email"], false);
        server.webhook_status.set(200);
        server.stays_silent(&mut watcher, 3);
        assert!(server.mail.borrow().is_empty());
        let received = server.webhooks.take();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0]["text"], "shop production: Problem: app");
        assert_eq!(server.webhook_attempts.borrow()[0]["id"], received[0]["id"]);
        assert_eq!(orcargo::watch::alerts(&stack, &server).waiting, 0);
    }
}

#[test]
fn a_failed_mail_retries_the_identical_request() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.mail_online.set(false);
    server.state.set("exited");
    assert_eq!(
        server.look(&mut watcher, 2),
        [format!("shop production\n{STOPPED}")]
    );
    let first = server.mail_attempts.take().pop().unwrap();
    assert_eq!(server.webhooks.take().len(), 1);
    server.clock.set(server.clock.get() + 600);
    server.mail_online.set(true);
    server.stays_silent(&mut watcher, 2);
    let arrived = server.mail.take();
    assert_eq!(arrived, [first]);
    assert!(server.webhooks.borrow().is_empty());
}

#[test]
fn a_saved_webhook_replays_with_its_original_id_after_a_restart() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.state.set("exited");
    server.stays_silent(&mut watcher, 1);
    server.break_after_webhook.set(true);
    let before = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watcher.look()));
    assert!(before.is_err());
    let first = server.webhooks.take();
    assert_eq!(first.len(), 1);
    server.break_after_webhook.set(false);
    let mut restarted = Watcher::new(&stack, &server).unwrap();
    server.look(&mut restarted, 2);
    let replay = server.webhooks.take();
    assert_eq!(replay, first);
    assert_eq!(orcargo::watch::alerts(&stack, &server).waiting, 0);
}

#[test]
fn a_waiting_line_written_by_an_older_watcher_goes_to_chat_only() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    server.files.borrow_mut().insert(MEMORY.into(), format!(
        r#"{{"problems":{{}},"restarts":{{}},"waiting":[{{"time":{START},"text":"🔴 app: an older detail"}}],"looked":{START}}}"#,
    ));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    let chat = server.look(&mut watcher, 2);
    assert_eq!(chat, ["shop production\n🔴 app: an older detail"]);
    assert!(server.webhook_attempts.borrow().is_empty());
    assert!(server.mail_attempts.borrow().is_empty());
}

impl Server {
    fn history_line(&self, line: &str) {
        let mut files = self.files.borrow_mut();
        let text = files.entry(HISTORY.into()).or_default();
        text.push('\n');
        text.push_str(line);
    }

    fn starts_update(&self, by: &str, at: u64) {
        self.history_line(&format!(r#"{{"event":"started","kind":"update","time":{at},"first":{at},"from":"1.0","to":"1.1","before":null,"by":{by}}}"#));
    }

    fn ends_update(&self, ending: &str, at: u64) {
        self.history_line(&format!(
            r#"{{"event":"finished","time":{at},"ending":"{ending}","message":"example output"}}"#
        ));
    }

    fn ends_restore(&self, succeeded: bool) {
        let at = self.clock.get();
        self.history_line(&format!(r#"{{"event":"restore_started","time":{at},"backup":"sample.sql","made":1,"version":"1.1","kept":null}}"#));
        self.history_line(&format!(r#"{{"event":"restore_finished","time":{at},"succeeded":{succeeded},"message":"example output"}}"#));
    }
}

#[test]
fn five_waiting_webhooks_stop_at_the_first_failure_and_arrive_in_order() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.stays_silent(&mut watcher, 1);
    let at = server.clock.get();
    for offset in 0..5 {
        server.starts_update("null", at + offset);
        server.ends_update("succeeded", at + offset);
    }
    server.webhook_status.set(500);
    let line = "✅ update from 1.0 to 1.1";
    assert_eq!(
        server.look(&mut watcher, 1),
        [format!("shop production{}", format!("\n{line}").repeat(5))]
    );
    let expected = ["OK: update from 1.0 to 1.1"; 5];
    assert_eq!(mail_lines(&server.mail.take()[0]), expected);
    let first = server.webhook_attempts.take();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["finished"], at);
    server.webhook_status.set(200);
    server.stays_silent(&mut watcher, 1);
    let arrived = server.webhooks.take();
    assert_eq!(arrived.len(), 5);
    assert_eq!(arrived[0], first[0]);
    for (offset, body) in (0..5_u64).zip(&arrived) {
        assert_eq!(body["finished"], at + offset);
        assert_eq!(body["text"], "shop production: OK: update from 1.0 to 1.1");
    }
    assert_ne!(arrived[0]["id"], arrived[1]["id"]);
    assert!(server.mail.borrow().is_empty());
}

#[test]
fn history_cursor_survives_the_same_second_a_clock_reset_and_truncation() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    server.starts_update("null", START - 100);
    server.ends_update("succeeded", START - 100);
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    let at = server.clock.get();
    server.updating.set(true);
    server.starts_update("null", at);
    server.ends_update("succeeded", at);
    assert_eq!(watcher.look(), [] as [String; 0]);
    server.updating.set(false);
    server.clock.set(at - 3_600);
    let chat = "✅ update from 1.0 to 1.1";
    let plain = "OK: update from 1.0 to 1.1";
    check_looks(&server, &mut watcher, 2, &[chat], &[plain]);
    server.files.borrow_mut().remove(Path::new(HISTORY));
    check_looks(&server, &mut watcher, 2, &[], &[]);
    let now = server.clock.get();
    server.starts_update("null", now);
    server.ends_update("succeeded", now);
    check_looks(&server, &mut watcher, 2, &[chat], &[plain]);
}

const UPDATED: &str = "✅ update from 1.0 to 1.1";
const UPDATE_OK: &str = "OK: update from 1.0 to 1.1";
const UPDATE_FAILED: &str =
    "❌ update from 1.0 to 1.1 failed; a person must decide: orcargo status says how things stand";
const UPDATE_BAD: &str = "FAILED: update from 1.0 to 1.1 failed; a person must decide: orcargo status says how things stand";

#[test]
fn version_endings_stand_in_for_the_last_update_problem() {
    for (ending, chat, plain) in [
        ("failed", UPDATE_FAILED, UPDATE_BAD),
        (
            "restored",
            "⚠️ update from 1.0 to 1.1 failed; 1.0 runs again",
            "WARNING: update from 1.0 to 1.1 failed; 1.0 runs again",
        ),
    ] {
        let (server, stack) = (Server::new(), stack_with(ALL));
        let mut watcher = Watcher::new(&stack, &server).unwrap();
        check_looks(&server, &mut watcher, 1, &[], &[]);
        server.starts_update("null", server.clock.get());
        server.ends_update(ending, server.clock.get());
        check_looks(&server, &mut watcher, 3, &[chat], &[plain]);
        server.starts_update("null", server.clock.get());
        server.ends_update("succeeded", server.clock.get());
        check_looks(&server, &mut watcher, 3, &[UPDATED], &[UPDATE_OK]);
    }
}

#[test]
fn interrupted_and_expired_updates_still_appear_as_problems() {
    for (ending, at, chat) in [
        (None, START + 60, "🔴 last update: update from 1.0 to 1.1 was interrupted, or still runs, 2027-01-15 08:01:00+00"),
        (Some("failed"), START - 25 * 3_600, "🔴 last update: update from 1.0 to 1.1 failed, 2027-01-14 07:00:00+00: example output"),
    ] {
        let (server, stack) = (Server::new(), stack_with(ALL));
        let mut watcher = Watcher::new(&stack, &server).unwrap();
        check_looks(&server, &mut watcher, 1, &[], &[]);
        server.starts_update("null", at);
        if let Some(ending) = ending {
            server.ends_update(ending, at);
        }
        check_looks(&server, &mut watcher, 3, &[chat], &["Problem: last update"]);
        server.starts_update("null", server.clock.get());
        server.ends_update("succeeded", server.clock.get());
        check_looks(&server, &mut watcher, 3, &[UPDATED], &[UPDATE_OK]);
    }
}

#[test]
fn switching_off_change_alerts_keeps_the_original_problem_and_recovery() {
    let (server, stack) = (
        Server::new(),
        stack_with(&format!("{ALL}      changes: false\n")),
    );
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    server.starts_update("null", server.clock.get());
    server.ends_update("failed", server.clock.get());
    check_looks(
        &server,
        &mut watcher,
        3,
        &["🔴 last update: update from 1.0 to 1.1 failed, 2027-01-15 08:01:00+00: example output"],
        &["Problem: last update"],
    );
    server.starts_update("null", server.clock.get());
    server.ends_update("succeeded", server.clock.get());
    check_looks(
        &server,
        &mut watcher,
        3,
        &["🟢 last update: over after 4 minutes; update from 1.0 to 1.1, 2027-01-15 08:04:00+00"],
        &["Over after 4 minutes: last update"],
    );
}

#[test]
fn restore_endings_stand_in_for_the_last_restore_problem() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    server.ends_restore(false);
    check_looks(
        &server,
        &mut watcher,
        4,
        &["❌ putting the data back failed: orcargo status says how things stand"],
        &["FAILED: putting the data back failed: orcargo status says how things stand"],
    );
    server.ends_restore(true);
    check_looks(
        &server,
        &mut watcher,
        4,
        &["✅ the data was put back to a backup"],
        &["OK: the data was put back to a backup"],
    );
}

fn all_with_schedule() -> Stack {
    let mut stack = stack_with(ALL);
    stack.settings.backup = stack_with_a_schedule().settings.backup;
    stack
}

fn backup_end(server: &Server, succeeded: bool, by: &str) {
    let at = server.clock.get();
    server.history_line(&format!(
        r#"{{"event":"backup_started","time":{at},"by":{by}}}"#
    ));
    server.history_line(&format!(
        r#"{{"event":"backup_finished","time":{at},"succeeded":{succeeded}}}"#
    ));
}

#[test]
fn backup_failures_stand_in_for_the_schedule_and_success_ends_its_problem() {
    for (by, chat, plain) in [
        (
            r#"{"kind":"schedule"}"#,
            "❌ backup failed (by the schedule)",
            "FAILED: backup failed (by the schedule)",
        ),
        (
            r#"{"kind":"person","id":1,"name":"example person"}"#,
            "❌ backup failed (asked by a person)",
            "FAILED: backup failed (asked by a person)",
        ),
    ] {
        let (server, stack) = (Server::new(), all_with_schedule());
        let mut watcher = Watcher::new(&stack, &server).unwrap();
        check_looks(&server, &mut watcher, 10, &[], &[]);
        backup_end(&server, false, by);
        check_looks(&server, &mut watcher, 2, &[chat], &[plain]);
        backup_end(&server, true, by);
        check_looks(&server, &mut watcher, 4,
            &["🟢 backup schedule: over after 4 minutes; made 2027-01-15 08:12:00+00; the next one is at 2027-01-16 08:10:00+00"],
            &["Over after 4 minutes: backup schedule"]);
    }
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    backup_end(
        &server,
        false,
        r#"{"kind":"person","id":1,"name":"example person"}"#,
    );
    check_looks(
        &server,
        &mut watcher,
        5,
        &["❌ backup failed (asked by a person)"],
        &["FAILED: backup failed (asked by a person)"],
    );
    backup_end(&server, true, "null");
    check_looks(&server, &mut watcher, 4, &[], &[]);
}

#[test]
fn a_missed_backup_still_opens_and_ends_a_schedule_problem() {
    let (server, stack) = (Server::new(), all_with_schedule());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 70, &[], &[]);
    check_looks(&server, &mut watcher, 2,
        &["🔴 backup schedule: the one of 2027-01-15 08:10:00+00 was missed; the next one is at 2027-01-16 08:10:00+00"],
        &["Problem: backup schedule"]);
    backup_end(&server, true, "null");
    check_looks(&server, &mut watcher, 2,
        &["🟢 backup schedule: over after 3 minutes; made 2027-01-15 09:12:00+00; the next one is at 2027-01-16 08:10:00+00"],
        &["Over after 3 minutes: backup schedule"]);
}

#[test]
fn a_schedule_waiting_for_a_person_is_a_separate_problem() {
    let (server, stack) = (Server::new(), all_with_schedule());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 7, &[], &[]);
    server.starts_update("null", server.clock.get());
    server.ends_update("failed", server.clock.get());
    check_looks(&server, &mut watcher, 2, &[UPDATE_FAILED], &[UPDATE_BAD]);
    check_looks(&server, &mut watcher, 2,
        &["🔴 backup schedule: the one of 2027-01-15 08:10:00+00 waits for a person: the last change of the version, or the last restore, did not end well"],
        &["Problem: backup schedule"]);
}

#[test]
fn a_failed_commit_update_stands_in_for_both_problems() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let outcome = Cell::new(Outcome::Ok);
    let follow = || Seen {
        begun: None,
        finding: Some(Finding::new("new commits", outcome.get(), "commit 1111111")),
    };
    let mut watcher = Watcher::new(&stack, &server).unwrap().following(&follow);
    check_looks(&server, &mut watcher, 1, &[], &[]);
    outcome.set(Outcome::Fail);
    server.starts_update(r#"{"kind":"commit"}"#, server.clock.get());
    server.ends_update("failed", server.clock.get());
    check_looks(
        &server,
        &mut watcher,
        4,
        &[&format!("{UPDATE_FAILED} (by a new commit)")],
        &[&format!("{UPDATE_BAD} (by a new commit)")],
    );
    outcome.set(Outcome::Ok);
    server.starts_update(r#"{"kind":"commit"}"#, server.clock.get());
    server.ends_update("succeeded", server.clock.get());
    check_looks(
        &server,
        &mut watcher,
        4,
        &["✅ update from 1.0 to 1.1 (by a new commit)"],
        &["OK: update from 1.0 to 1.1 (by a new commit)"],
    );
}

#[test]
fn failed_builds_use_the_job_and_a_commit_build_stands_in_for_new_commits() {
    for (by, origin, asked) in [
        (r#"{"kind":"commit"}"#, "commit", "by a new commit"),
        (
            r#"{"kind":"person","id":1,"name":"example person"}"#,
            "panel",
            "asked by a person",
        ),
    ] {
        let (mut server, mut stack) = (Server::new(), stack_with(ALL));
        let directory = std::env::temp_dir().join(format!(
            "orcargo-watch-jobs-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        stack.folder = directory.clone();
        server.lock_path = orcargo::history::folder(&stack).join("lock");
        let jobs = orcargo::history::folder(&stack).join("jobs");
        std::fs::create_dir_all(&jobs).unwrap();
        let env = server.read(Path::new("/srv/shop/.env")).unwrap();
        server
            .files
            .borrow_mut()
            .insert(directory.join(".env"), env);
        let outcome = Cell::new(Outcome::Ok);
        let follow = || Seen {
            begun: None,
            finding: Some(Finding::new("new commits", outcome.get(), "commit 1111111")),
        };
        let mut watcher = Watcher::new(&stack, &server).unwrap().following(&follow);
        check_looks(&server, &mut watcher, 1, &[], &[]);
        if origin == "commit" {
            outcome.set(Outcome::Fail);
        }
        let at = server.clock.get();
        std::fs::write(jobs.join("1.jsonl"), format!(
            "{{\"event\":\"started\",\"time\":{at},\"title\":\"Build 1.1\",\"by\":{by},\"origin\":\"{origin}\"}}\n{{\"event\":\"ended\",\"time\":{at},\"problem\":\"example output\"}}\n"
        )).unwrap();
        check_looks(
            &server,
            &mut watcher,
            4,
            &[&format!(
                "❌ build of 1.1 failed; what ran before still runs ({asked})"
            )],
            &[&format!(
                "FAILED: build of 1.1 failed; what ran before still runs ({asked})"
            )],
        );
        if origin == "commit" {
            outcome.set(Outcome::Ok);
            let at = server.clock.get();
            let temp_history = orcargo::history::folder(&stack).join("history.jsonl");
            server.starts_update(by, at);
            server.ends_update("succeeded", at);
            let history = server.read(Path::new(HISTORY)).unwrap();
            server.files.borrow_mut().insert(temp_history, history);
            check_looks(
                &server,
                &mut watcher,
                4,
                &["✅ update from 1.0 to 1.1 (by a new commit)"],
                &["OK: update from 1.0 to 1.1 (by a new commit)"],
            );
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn older_change_endings_give_the_finish_time_to_every_destination() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    server.starts_update("null", START - 600);
    server.ends_update("succeeded", START - 600);
    check_looks(
        &server,
        &mut watcher,
        1,
        &["✅ update from 1.0 to 1.1 (2027-01-15 07:50:00+00)"],
        &["OK: update from 1.0 to 1.1 (2027-01-15 07:50:00+00)"],
    );
}

#[test]
fn destination_test_attempts_them_all_even_when_one_fails() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    server.webhook_status.set(401);
    let watcher = Watcher::new(&stack, &server).unwrap();
    let results = watcher.test().unwrap();
    let text: Vec<_> = results.iter().map(ToString::to_string).collect();
    assert_eq!(
        text,
        [
            "chat: sent",
            "webhook: not sent: refused (status 401)",
            "email: sent"
        ]
    );
    assert_eq!(results.iter().filter(|result| result.sent()).count(), 2);
    assert_eq!(
        server.chat.take(),
        ["shop production\nThis is a test. Alerts arrive here."]
    );
    assert_eq!(server.webhook_attempts.borrow().len(), 1);
    let sent = server.mail.take();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        mail_lines(&sent[0]),
        ["This is a test. Alerts arrive here."]
    );
}

#[test]
fn destination_setting_errors_name_settings_without_repeating_values() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let path = Path::new("/srv/shop/.env");
    let original = server.read(path).unwrap();
    let bad = "whsec_invented-invalid-signing-value!";
    for (text, name, value) in [
        (
            original.replace(&format!("SIGN={SIGN}"), &format!("SIGN=\"{bad}\"")),
            "SIGN",
            bad,
        ),
        (
            original.replace(&format!("MAIL_PASSWORD={MAIL_PASSWORD}"), "MAIL_PASSWORD="),
            "MAIL_PASSWORD",
            MAIL_PASSWORD,
        ),
    ] {
        server.files.borrow_mut().insert(path.to_owned(), text);
        let error = Watcher::new(&stack, &server).err().unwrap().to_string();
        assert!(error.contains(name));
        assert!(!error.contains(value));
    }
}

#[test]
fn only_an_observed_problem_opened_by_a_change_appears_in_alerts() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    backup_end(
        &server,
        false,
        r#"{"kind":"person","id":1,"name":"example person"}"#,
    );
    check_looks(
        &server,
        &mut watcher,
        1,
        &["❌ backup failed (asked by a person)"],
        &["FAILED: backup failed (asked by a person)"],
    );
    assert!(orcargo::watch::alerts(&stack, &server).problems.is_empty());
    server.starts_update("null", server.clock.get());
    server.ends_update("failed", server.clock.get());
    check_looks(&server, &mut watcher, 1, &[UPDATE_FAILED], &[UPDATE_BAD]);
    let seen = orcargo::watch::alerts(&stack, &server).problems;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].label, "last update");
}

#[test]
fn unreadable_jobs_do_not_hide_history_endings_or_prevent_the_first_cursor() {
    let (mut server, mut stack) = (Server::new(), stack_with(ALL));
    let directory = std::env::temp_dir().join(format!(
        "orcargo-watch-unreadable-jobs-{}",
        std::process::id()
    ));
    stack.folder = directory.clone();
    let folder = orcargo::history::folder(&stack);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("jobs"), "").unwrap();
    server.lock_path = folder.join("lock");
    let env = server.read(Path::new("/srv/shop/.env")).unwrap();
    server
        .files
        .borrow_mut()
        .insert(directory.join(".env"), env);
    server.starts_update("null", START - 1);
    server.ends_update("succeeded", START - 1);
    let original = server.read(Path::new(HISTORY)).unwrap();
    server
        .files
        .borrow_mut()
        .insert(folder.join("history.jsonl"), original);
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    let at = server.clock.get();
    server.starts_update("null", at);
    server.ends_update("succeeded", at);
    let text = server.read(Path::new(HISTORY)).unwrap();
    server
        .files
        .borrow_mut()
        .insert(folder.join("history.jsonl"), text);
    check_looks(&server, &mut watcher, 1, &[UPDATED], &[UPDATE_OK]);
    std::fs::remove_dir_all(directory).unwrap();
}

fn stack_with_job_folder(server: &mut Server, test: &str) -> (Stack, PathBuf) {
    let mut stack = stack_with(ALL);
    stack.folder =
        std::env::temp_dir().join(format!("orcargo-watch-{}-{test}", std::process::id()));
    let history = orcargo::history::folder(&stack);
    let jobs = history.join("jobs");
    std::fs::create_dir_all(&jobs).unwrap();
    server.lock_path = history.join("lock");
    let env = server.read(Path::new("/srv/shop/.env")).unwrap();
    server
        .files
        .borrow_mut()
        .insert(stack.folder.join(".env"), env);
    (stack, jobs)
}

fn build_started(at: u64) -> String {
    format!("{{\"event\":\"started\",\"time\":{at},\"title\":\"Build 1.1\",\"by\":null}}\n")
}

fn build_failed(at: u64) -> String {
    format!("{{\"event\":\"ended\",\"time\":{at},\"problem\":\"example output\"}}\n")
}

#[test]
fn a_first_build_failure_is_told_after_a_look_while_it_was_running() {
    use std::io::Write as _;

    let mut server = Server::new();
    let (stack, jobs) = stack_with_job_folder(&mut server, "first-build");
    let old = START - 100;
    std::fs::write(
        jobs.join("1.jsonl"),
        build_started(old) + &build_failed(old),
    )
    .unwrap();
    let mut running = std::fs::File::create(jobs.join("2.jsonl")).unwrap();
    running.lock().unwrap();
    running.write_all(build_started(START).as_bytes()).unwrap();
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    running
        .write_all(build_failed(START + 60).as_bytes())
        .unwrap();
    drop(running);
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(
        &server,
        &mut watcher,
        2,
        &["❌ build of 1.1 failed; what ran before still runs"],
        &["FAILED: build of 1.1 failed; what ran before still runs"],
    );
    std::fs::remove_dir_all(stack.folder).unwrap();
}

#[test]
fn an_attempt_written_during_a_look_is_not_also_told_as_a_failed_build() {
    let mut server = Server::new();
    let (stack, jobs) = stack_with_job_folder(&mut server, "ending-during-read");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    let at = server.clock.get();
    server.starts_update("null", at);
    server.ends_update("failed", at);
    let history = server.read(Path::new(HISTORY)).unwrap();
    *server.ending_during_read.borrow_mut() = Some(EndingDuringRead {
        // Status reads the last update and restore before the watcher reads the endings.
        reads: 3,
        history,
        job: jobs.join("1.jsonl"),
        events: build_started(at) + &build_failed(at),
    });
    check_looks(&server, &mut watcher, 1, &[], &[]);
    check_looks(&server, &mut watcher, 2, &[UPDATE_FAILED], &[UPDATE_BAD]);
    std::fs::remove_dir_all(stack.folder).unwrap();
}

#[test]
fn queued_and_test_ids_differ_between_identical_stacks_and_survive_a_retry() {
    let stack = stack_with(ALL);
    let servers = [Server::new(), Server::new()];
    let mut first_ids = Vec::new();
    let mut mail_ids = Vec::new();
    for server in &servers {
        server.webhook_status.set(500);
        server.mail_online.set(false);
        server.state.set("exited");
        let mut watcher = Watcher::new(&stack, server).unwrap();
        assert_eq!(
            server.look(&mut watcher, 2),
            [format!("shop production\n{STOPPED}")]
        );
        let id = server.webhook_attempts.borrow()[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let saved: serde_json::Value =
            serde_json::from_str(&server.read(Path::new(MEMORY)).unwrap()).unwrap();
        assert_eq!(saved["waiting"][0]["id"], id);
        let first_mail = server.mail_attempts.take();
        mail_ids.push(
            first_mail[0]
                .lines()
                .find(|line| line.contains("Message-ID:"))
                .unwrap()
                .to_owned(),
        );
        server.webhook_status.set(200);
        server.mail_online.set(true);
        let mut watcher = Watcher::new(&stack, server).unwrap();
        server.stays_silent(&mut watcher, 1);
        assert_eq!(server.webhooks.take()[0]["id"], id);
        assert_eq!(server.mail.take(), first_mail);
        first_ids.push(id);
    }
    assert_ne!(first_ids[0], first_ids[1]);
    assert_ne!(mail_ids[0], mail_ids[1]);

    let server = &servers[0];
    let watcher = Watcher::new(&stack, server).unwrap();
    for _ in 0..2 {
        assert!(watcher
            .test()
            .unwrap()
            .iter()
            .all(orcargo::watch::TestDelivery::sent));
    }
    let tests = server.webhooks.take();
    assert_eq!(tests.len(), 2);
    assert_ne!(tests[0]["id"], tests[1]["id"]);
    let tests = server.mail.take();
    let ids: Vec<_> = tests
        .iter()
        .map(|mail| {
            mail.lines()
                .find(|line| line.contains("Message-ID:"))
                .unwrap()
        })
        .collect();
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn explicitly_named_alert_settings_are_hidden_from_program_output() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    server.files.borrow_mut().insert("/srv/shop/.env".into(),
        "HOOK=receiver-address\nSIGN=shallow-water\nMAIL_PASSWORD=oak\nBOT=bot-value\nOTHER=normal\n".to_owned());
    let settings = orcargo::probe::settings(&stack, &server).unwrap();
    assert_eq!(
        orcargo::probe::message_of(
            &settings,
            "receiver-address shallow-water oak bot-value normal"
        ),
        "[hidden] [hidden] [hidden] [hidden] normal"
    );
}

#[test]
fn a_failed_backup_does_not_hide_the_recovery_of_a_missed_backup() {
    let (server, stack) = (Server::new(), all_with_schedule());
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 70, &[], &[]);
    check_looks(&server, &mut watcher, 2,
        &["🔴 backup schedule: the one of 2027-01-15 08:10:00+00 was missed; the next one is at 2027-01-16 08:10:00+00"],
        &["Problem: backup schedule"]);
    backup_end(&server, false, "null");
    backup_end(&server, true, "null");
    check_looks(&server, &mut watcher, 2,
        &["❌ backup failed", "🟢 backup schedule: over after 3 minutes; made 2027-01-15 09:12:00+00; the next one is at 2027-01-16 08:10:00+00"],
        &["FAILED: backup failed", "Over after 3 minutes: backup schedule"]);
}

#[test]
fn two_identical_endings_in_one_look_have_different_ids() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    check_looks(&server, &mut watcher, 1, &[], &[]);
    for _ in 0..2 {
        let at = server.clock.get();
        server.starts_update("null", at);
        server.ends_update("succeeded", at);
    }
    assert_eq!(
        server.look(&mut watcher, 1),
        [format!("shop production\n{UPDATED}\n{UPDATED}")]
    );
    let bodies = server.webhooks.take();
    assert_eq!(bodies.len(), 2);
    assert_ne!(bodies[0]["id"], bodies[1]["id"]);
}

#[test]
fn queued_notices_written_without_an_id_can_still_retry() {
    let (server, stack) = (Server::new(), stack_with(ALL));
    server.webhook_status.set(500);
    server.state.set("exited");
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    assert_eq!(
        server.look(&mut watcher, 2),
        [format!("shop production\n{STOPPED}")]
    );
    let mut saved: serde_json::Value =
        serde_json::from_str(&server.read(Path::new(MEMORY)).unwrap()).unwrap();
    saved["waiting"][0].as_object_mut().unwrap().remove("id");
    server
        .replace(Path::new(MEMORY), &saved.to_string())
        .unwrap();
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.stays_silent(&mut watcher, 1);
    let first = server.webhook_attempts.take();
    assert_eq!(first.len(), 2);
    server.webhook_status.set(200);
    let mut watcher = Watcher::new(&stack, &server).unwrap();
    server.stays_silent(&mut watcher, 1);
    assert_eq!(server.webhooks.take(), [first[1].clone()]);
}
