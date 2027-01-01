//! Whom the panel tells of problems in the apps it made: the addresses, what never leaves them, and
//! `serve` watching such an app. Telegram is a pretend one; no message leaves this machine.

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{send, Member, Messenger, Telegram, World, PASSWORD, T};
use crate::accounts::Accounts;
use crate::asker::Role::{Admin, Operator, Viewer};
use crate::config::Stack;
use crate::machine::{Machine, Output, RunError};
use crate::people::Gate;
use crate::serve;
use crate::store;

/// Invented, in the shape of a real one: the number of the bot, a colon, and its secret.
const SECRET: &str = "AAinvented_Secret-Half0123456789";
const CHAT: &str = "-1001234509876";

fn token() -> String {
    format!("7000000001:{SECRET}")
}

fn destination() -> Value {
    json!({ "token": token(), "chat": CHAT })
}

/// Whether a text holds the token, its secret half, or the chat.
fn tells(text: &str) -> bool {
    text.contains(SECRET) || text.contains(&token()) || text.contains(CHAT)
}

fn test(world: &World, who: &Member) -> Value {
    world.ok("POST", "alerts/test", who, &Value::Null)
}

#[test]
fn an_owner_sets_tests_and_removes_the_destination_and_nothing_gives_it_back() {
    let world = World::empty();
    let ann = world.owner("ann");
    let vic = world.add(&ann, "vic", Viewer);
    let adam = world.add(&ann, "adam", Admin);
    assert_eq!(
        world.ok("GET", "alerts", &vic, &Value::Null),
        json!({ "set": false })
    );
    assert_eq!(
        test(&world, &ann)["reason"],
        "not_set",
        "nothing is sent while nothing is set"
    );
    assert_eq!(world.telegram.calls().len(), 0);

    assert_eq!(world.ok("POST", "alerts", &ann, &destination()), json!({}));
    let state = json!({ "set": true, "kind": "telegram", "since": T, "readable": true });
    for who in [&ann, &adam, &vic] {
        assert_eq!(world.ok("GET", "alerts", who, &Value::Null), state);
    }
    assert_eq!(test(&world, &ann), json!({ "sent": true }));

    // The token goes to `curl` as its input, never as an argument that others can read.
    let calls = world.telegram.calls();
    let (args, input) = &calls[0];
    assert_eq!(calls.len(), 1);
    assert!(!args.iter().any(|one| tells(one)), "{args:?}");
    let address = format!("https://api.telegram.org/bot{}/sendMessage", token());
    assert!(input.contains(&address) && input.contains(&format!("chat_id={CHAT}")));
    assert!(input.contains("This is a test"), "{input}");

    assert_eq!(world.ok("DELETE", "alerts", &ann, &Value::Null), json!({}));
    assert_eq!(
        world.ok("GET", "alerts", &ann, &Value::Null),
        json!({ "set": false })
    );
    // Taking away what is not there is no change to write down.
    world.ok("DELETE", "alerts", &ann, &Value::Null);

    // Every change is in the activity, with who and without what was set.
    let seen = world.ok("GET", "activity", &adam, &Value::Null);
    let ours: Vec<(&str, &str, &str)> = seen["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| {
            entry["what"]
                .as_str()
                .is_some_and(|what| what.starts_with("alerts_"))
        })
        .map(|entry| {
            let field = |name: &str| entry[name].as_str().unwrap();
            (
                field("what"),
                field("about"),
                entry["by"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ours,
        [
            ("alerts_removed", "telegram", "ann"),
            ("alerts_tested", "telegram", "ann"),
            ("alerts_set", "telegram", "ann"),
        ]
    );
    // Like the other changes to the panel itself, they are for admins and owners.
    let opal = world.add(&ann, "opal", Operator);
    let seen = world.ok("GET", "activity", &opal, &Value::Null).to_string();
    assert!(!seen.contains("alerts_"), "{seen}");
}

#[test]
fn no_answer_log_or_file_holds_the_token_or_the_chat() {
    let world = World::empty();
    let ann = world.owner("ann");
    world.ok("POST", "alerts", &ann, &destination());
    // Telegram and `curl` say the token back, as an address in a message would.
    let echo = format!(
        "https://api.telegram.org/bot{}/sendMessage for {CHAT}",
        token()
    );
    let refused =
        json!({ "ok": false, "error_code": 400, "description": format!("no: {echo}") }).to_string();
    for (success, stdout, stderr) in [
        (true, refused.as_str(), ""),
        (false, "", echo.as_str()),
        (true, "not json at all", echo.as_str()),
    ] {
        world.telegram.answers(success, stdout, stderr);
        let reply = world.send("POST", "alerts/test", Some(&ann.token), "");
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert!(!tells(&reply.body), "{}", reply.body);
        assert_eq!(reply.json()["sent"], false);
        // What goes to the log of the panel is this text of the failure.
        let chat = world.accounts.alert_chat().unwrap().unwrap();
        let error = chat
            .send(
                &Messenger::new(
                    world.telegram.clone(),
                    world.restic.clone(),
                    world.image_label.clone(),
                ),
                "x",
            )
            .unwrap_err()
            .to_string();
        assert!(!tells(&error), "{error}");
        world.pass(store::ALERT_TEST_EVERY);
    }
    // Nothing that the page can ask for, as anybody.
    let adam = world.add(&ann, "adam", Admin);
    for who in [&ann, &adam] {
        for path in ["alerts", "activity", "problems", "settings", "stacks", "me"] {
            let reply = world.send("GET", path, Some(&who.token), "");
            assert!(!tells(&reply.body), "{path}: {}", reply.body);
        }
    }
    // What does not fit is refused without saying it back.
    for body in [
        json!({ "token": format!("{} x", token()), "chat": CHAT }),
        json!({ "token": token(), "chat": format!("{CHAT}x") }),
        json!({ "token": token(), "chat": CHAT, "more": true }),
        json!({ "token": token() }),
        json!([token(), CHAT]),
    ] {
        let reply = world.send("POST", "alerts", Some(&ann.token), &body.to_string());
        assert_eq!(reply.status, 400, "{body}");
        assert!(!tells(&reply.body), "{}", reply.body);
    }
    // And the database holds it sealed: not as text, in the file or in its log.
    let data = world.folder.data();
    for name in [store::DATABASE, "orcargo.db-wal"] {
        // The log is there only while a change is not yet in the file.
        let bytes = std::fs::read(data.join(name)).unwrap_or_default();
        for text in [SECRET, CHAT] {
            let found = bytes.windows(text.len()).any(|at| at == text.as_bytes());
            assert!(!found, "{name} holds {text}");
        }
    }
}

#[test]
fn a_test_that_fails_says_what_to_do_next() {
    let world = World::empty();
    let ann = world.owner("ann");
    world.ok("POST", "alerts", &ann, &destination());
    let refused = |code: u16, description: &str| {
        json!({ "ok": false, "error_code": code, "description": description }).to_string()
    };
    let cases = [
        (refused(401, "Unauthorized"), "", "wrong_token", "BotFather"),
        (refused(404, "Not Found"), "", "wrong_token", "BotFather"),
        (
            refused(400, "Bad Request: chat not found"),
            "",
            "wrong_chat",
            "chat number",
        ),
        (
            refused(
                403,
                "Forbidden: bot can't initiate conversation with a user",
            ),
            "",
            "not_started",
            "press Start",
        ),
        (
            refused(403, "Forbidden: bot was blocked by the user"),
            "",
            "blocked",
            "Unblock",
        ),
        (
            refused(403, "Forbidden: bot is not a member of the supergroup chat"),
            "",
            "not_a_member",
            "Add it",
        ),
        (
            String::new(),
            "curl: (6) Could not resolve host: api.telegram.org",
            "no_network",
            "network",
        ),
        (
            String::new(),
            "curl: (28) Connection timed out after 15001 milliseconds",
            "no_network",
            "network",
        ),
        (
            refused(400, "Bad Request: something new"),
            "",
            "other",
            "log",
        ),
    ];
    for (stdout, stderr, reason, word) in cases {
        world.telegram.answers(stderr.is_empty(), &stdout, stderr);
        let answer = test(&world, &ann);
        assert_eq!(
            (&answer["sent"], &answer["reason"]),
            (&json!(false), &json!(reason))
        );
        let advice = answer["advice"].as_str().unwrap();
        assert!(advice.contains(word), "{reason}: {advice}");
        world.pass(store::ALERT_TEST_EVERY);
    }
    world.telegram.misses("curl");
    assert_eq!(test(&world, &ann)["reason"], "no_curl");
}

#[test]
fn a_test_is_sent_once_in_half_a_minute_also_after_setting_it_again() {
    let world = World::empty();
    let ann = world.owner("ann");
    world.ok("POST", "alerts", &ann, &destination());
    assert_eq!(test(&world, &ann), json!({ "sent": true }));
    world.pass(10);
    let early = world.send("POST", "alerts/test", Some(&ann.token), "");
    assert_eq!((early.status, early.retry_after()), (429, Some(20)));
    world.ok("POST", "alerts", &ann, &destination());
    let early = world.send("POST", "alerts/test", Some(&ann.token), "");
    assert_eq!((early.status, early.retry_after()), (429, Some(20)));
    assert_eq!(
        world.telegram.calls().len(),
        1,
        "a refused one sends nothing"
    );
    world.pass(20);
    assert_eq!(test(&world, &ann), json!({ "sent": true }));
    // A clock that went back holds nothing up.
    world.clock.store(T - 1_000, Ordering::SeqCst);
    world.ok("POST", "me/confirm", &ann, &json!({ "password": PASSWORD }));
    assert_eq!(test(&world, &ann), json!({ "sent": true }));
    assert_eq!(world.telegram.calls().len(), 3);
}

#[test]
fn a_destination_that_does_not_open_is_said_so_and_can_be_set_again() {
    let world = World::empty();
    let ann = world.owner("ann");
    world.ok("POST", "alerts", &ann, &destination());
    // As after a database that was changed by hand, or put back from another panel.
    let database = rusqlite::Connection::open(world.folder.data().join(store::DATABASE)).unwrap();
    database
        .execute_batch("UPDATE alert_destination SET sealed = x'01020304'")
        .unwrap();
    assert_eq!(
        world.ok("GET", "alerts", &ann, &Value::Null)["readable"],
        false
    );
    assert!(world.accounts.alert_chat().is_err());
    let answer = test(&world, &ann);
    assert_eq!(answer["reason"], "unreadable");
    assert!(answer["advice"]
        .as_str()
        .unwrap()
        .contains("Set them again"));
    assert_eq!(world.telegram.calls().len(), 0);
    world.ok("POST", "alerts", &ann, &destination());
    assert_eq!(
        world.ok("GET", "alerts", &ann, &Value::Null)["readable"],
        true
    );
    world.pass(store::ALERT_TEST_EVERY);
    assert_eq!(test(&world, &ann), json!({ "sent": true }));
}

#[test]
fn a_session_that_lost_its_role_sets_and_tests_nothing() {
    let world = World::empty();
    let ann = world.owner("ann");
    let olga = world.add(&ann, "olga", crate::asker::Role::Owner);
    world.ok("POST", "alerts", &ann, &destination());
    let path = format!("people/{}", olga.id);
    world.ok("PATCH", &path, &ann, &json!({ "role": "admin" }));
    for (method, path, body) in [
        ("POST", "alerts", destination().to_string()),
        ("DELETE", "alerts", String::new()),
        ("POST", "alerts/test", String::new()),
    ] {
        let reply = world.send(method, path, Some(&olga.token), &body);
        assert_eq!(reply.status, 403, "{method} {path}: {}", reply.body);
    }
    assert_eq!(world.telegram.calls().len(), 0);
    assert_eq!(world.ok("GET", "alerts", &olga, &Value::Null)["set"], true);
}

/// A machine with one app whose container is stopped or runs, and the pretend Telegram.
struct Host {
    running: Arc<AtomicBool>,
    telegram: Arc<Telegram>,
    files: Arc<Mutex<BTreeMap<PathBuf, String>>>,
}

impl Machine for Host {
    fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
        let line = format!("{program} {}", args.join(" "));
        let state = if self.running.load(Ordering::SeqCst) {
            r#"{"Name":"app-1","Service":"app","State":"running"}"#
        } else {
            r#"{"Name":"app-1","Service":"app","State":"exited","ExitCode":1}"#
        };
        let stdout = if line.contains("docker info") {
            r#"{"ServerVersion":"27","MemTotal":1,"DockerRootDir":"/"}"#
        } else if line.contains("config --format") {
            r#"{"services":{"app":{}}}"#
        } else if line.contains("ps -a") {
            state
        } else if line.contains("df -Pk") {
            "head\n/dev/a 100 41 59 41% /\n"
        } else {
            ""
        };
        Ok(Output {
            success: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        })
    }
    fn feed(
        &self,
        program: &str,
        args: &[&str],
        input: &str,
        _: Duration,
    ) -> Result<Output, RunError> {
        self.telegram.feed(program, args, input)
    }
    fn step(&self, _: &str, _: &[(&str, &str)], _: &mut dyn FnMut(&str)) -> Result<bool, RunError> {
        unreachable!("nothing is changed here")
    }
    fn read(&self, path: &Path) -> std::io::Result<String> {
        if path.ends_with(".env") {
            return Ok(String::new());
        }
        let files = self.files.lock().unwrap();
        files
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }
    fn replace(&self, path: &Path, text: &str) -> std::io::Result<()> {
        let mut files = self.files.lock().unwrap();
        files.insert(path.to_owned(), text.to_owned());
        Ok(())
    }
    fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!()
    }
    fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
        unreachable!()
    }
    fn append(&self, path: &Path, text: &str) -> std::io::Result<()> {
        self.replace(path, text)
    }
    fn has_variable(&self, _: &str) -> bool {
        false
    }
    fn locked(&self, path: &Path) -> bool {
        std::fs::File::open(path)
            .is_ok_and(|file| matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
    }
    fn wait(&self, _: Duration) {}
    fn exists(&self, path: &Path) -> bool {
        self.files.lock().unwrap().contains_key(path)
    }
    fn port_in_use(&self, _: &str, _: u16) -> bool {
        false
    }
    fn now(&self) -> u64 {
        T
    }
}

/// The whole `serve` over the data folder of the world, looking at its apps every few moments. It
/// goes on until the tests end.
fn serve_watching(world: &World, running: &Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let data = world.folder.data();
    let accounts = Arc::new(Accounts::with_gate(&data, port, Gate::cheap(), || T).unwrap());
    let options = serve::Options {
        addresses: None,
        gateway: None,
        data,
        reread: Duration::from_millis(50),
        launch: Box::new(|_, _, _, _| unreachable!()),
        // The system held the port, so who is signed in stays so.
        port: serve::Port::System,
        stopping: Box::new(|| {}),
        accounts: Some(accounts.clone()),
        apps_every: Duration::from_millis(50),
    };
    let (running, telegram) = (running.clone(), world.telegram.clone());
    let files = Arc::<Mutex<BTreeMap<PathBuf, String>>>::default();
    let machine = move |_: &Stack| Host {
        running: running.clone(),
        telegram: telegram.clone(),
        files: files.clone(),
    };
    std::thread::spawn(move || serve::run(listener, accounts, options, machine));
    port
}

/// Asks for the problems until the stack with this name is as wanted.
fn until(port: u16, who: &Member, name: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    let end = Instant::now() + Duration::from_secs(40);
    loop {
        let reply = send(port, "GET", "problems", Some(&who.token), "");
        let found = (reply.status == 200).then(|| {
            let all = reply.json();
            let one = all
                .as_array()
                .unwrap()
                .iter()
                .find(|one| one["name"] == name);
            one.cloned().unwrap_or(Value::Null)
        });
        if let Some(found) = found.filter(|found| wanted(found)) {
            return found;
        }
        assert!(Instant::now() < end, "{name}: {}", reply.body);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn an_app_made_in_the_panel_is_watched_and_told_once_a_chat_is_set() {
    let world = World::empty();
    let ann = world.owner("ann");
    world.ok(
        "POST",
        "apps/image",
        &ann,
        &json!({ "name": "site", "image": "nginx:1.28" }),
    );
    // A stack that was added in the terminal, without a `watch` part of its own.
    world.stack_with_addresses();
    let running = Arc::new(AtomicBool::new(false));
    let port = serve_watching(&world, &running);

    // Nobody set a chat: the app is watched all the same, and the answer says that nobody is told.
    let site = until(port, &ann, "site", |site| {
        site["problems"][0]["label"] == "app"
    });
    assert_eq!(
        (&site["watch"], &site["told"], &site["waiting"]),
        (&json!("on"), &json!(false), &json!(0)),
        "{site}"
    );
    assert_eq!(world.telegram.calls().len(), 0);
    // The other stack is left as it was: not watched, and no chat of the panel for it.
    let shop = until(port, &ann, "shop", |shop| !shop.is_null());
    assert_eq!(shop["watch"], "unset");
    assert!(shop.get("told").is_none(), "{shop}");

    // With a chat, the next thing that happens is told there.
    world.ok("POST", "alerts", &ann, &destination());
    until(port, &ann, "site", |site| site["told"] == true);
    assert_eq!(world.telegram.calls().len(), 0, "old news is not sent");
    running.store(true, Ordering::SeqCst);
    until(port, &ann, "site", |site| {
        site["problems"].as_array().unwrap().is_empty() && !world.telegram.calls().is_empty()
    });
    let calls = world.telegram.calls();
    let (args, input) = &calls[0];
    assert!(
        input.contains("site default") && input.contains("app: over after"),
        "{input}"
    );
    assert!(input.contains(&format!("bot{}/sendMessage", token())));
    assert!(!args.iter().any(|one| tells(one)), "{args:?}");

    // Without the chat it is watched on, and a new problem is seen and told to nobody.
    world.ok("DELETE", "alerts", &ann, &Value::Null);
    running.store(false, Ordering::SeqCst);
    let site = until(port, &ann, "site", |site| {
        site["told"] == false && site["problems"][0]["label"] == "app"
    });
    assert_eq!(site["waiting"], 0);
    assert_eq!(world.telegram.calls().len(), 1);
}
