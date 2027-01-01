//! What the web page asks and does, against a pretend stack.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a panic here is the failure report"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use orcargo::asker::{Asker, Caller, Role};
use orcargo::config::{self, Stack};
use orcargo::job;
use orcargo::machine::{Machine, Output, RunError};
use orcargo::panel::{Ask, Launch, Panel, Refusal};
use serde_json::{json, Value};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AfterRestart {
    #[default]
    Healthy,
    Starts,
    NoCheck,
    RestartsOnce,
    NoCount,
    Unhealthy,
    Exits,
    Crashes,
    Starting,
    NoAnswer,
}

impl AfterRestart {
    fn state(self, waited: u32) -> (&'static str, &'static str, i32) {
        match self {
            Self::Healthy => ("running", "healthy", 0),
            Self::Starts if waited >= 2 => ("running", "healthy", 0),
            Self::NoCheck | Self::RestartsOnce | Self::NoCount => ("running", "", 0),
            Self::Unhealthy => ("running", "unhealthy", 0),
            Self::Exits => ("exited", "", 1),
            Self::Crashes => ("restarting", "", 139),
            _ => ("running", "starting", 0),
        }
    }
}

#[derive(Default)]
struct Docker {
    /// Every command that changes something.
    did: Mutex<Vec<String>>,
    history: Mutex<String>,
    looks: AtomicU32,
    after_restart: AfterRestart,
    waited: AtomicU32,
    /// Docker refuses to restart.
    refuses: AtomicBool,
    /// This program fails in a way nobody planned.
    panics: AtomicBool,
    /// The steps of the settings file work.
    steps_work: AtomicBool,
    /// Every time a log was asked for.
    read_logs: Mutex<Vec<String>>,
    source_looks: Mutex<Vec<Vec<String>>>,
}

impl Docker {
    fn did(&self) -> Vec<String> {
        self.did.lock().unwrap().clone()
    }
    fn ps(&self) -> Output {
        let did = self.did.lock().unwrap();
        let restarted = did.iter().any(|line| line == "docker restart shop-app-1");
        let waited = self.waited.load(Ordering::Relaxed);
        let (state, health, code) = if restarted {
            if self.after_restart == AfterRestart::NoAnswer {
                return Output::default();
            }
            self.after_restart.state(waited)
        } else {
            AfterRestart::Healthy.state(0)
        };
        let all = did.iter().any(|line| line.ends_with("up -d"));
        let jobs = all || did.iter().any(|line| line == "docker start shop-jobs-1");
        let mail = all || did.iter().any(|line| line.ends_with("up -d mail"));
        let mut ps = vec![
            json!({"Name":"shop-app-1","Service":"app","Image":"shop:1.0","State":state,"Health":health,"ExitCode":code,
                   "Publishers":[{"PublishedPort":8080},{"PublishedPort":8080},{"PublishedPort":0}]}),
            json!({"Name":"shop-jobs-1","Service":"jobs","Image":"shop:1.0","State":"exited",
                   "ExitCode":i32::from(!jobs)}),
        ];
        if mail {
            ps.push(json!({"Name":"shop-mail-1","Service":"mail","Image":"shop:1.0","State":"running","Health":"healthy"}));
        }
        if all {
            ps.push(json!({"Name":"shop-tools-1","Service":"tools","State":"running","Health":"unhealthy"}));
        }
        good(
            &ps.iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    fn inspection(&self, line: &str, args: &[&str]) -> Option<Output> {
        if line.starts_with("docker inspect --format {{.RestartCount}}") {
            let waited = self.waited.load(Ordering::Relaxed);
            let count = match self.after_restart {
                AfterRestart::NoCount => return Some(Output::default()),
                AfterRestart::Crashes => waited / 2,
                AfterRestart::RestartsOnce => u32::from(waited >= 4),
                _ => 0,
            };
            let counts: Vec<_> = args[3..]
                .iter()
                .map(|name| format!("{count} /{name}"))
                .collect();
            return Some(good(&counts.join("\n")));
        }
        if line.contains("{{json .State}}") {
            let waited = self.waited.load(Ordering::Relaxed);
            let (state, health, code) = if line.ends_with("shop-jobs-1") {
                ("exited", "", 1)
            } else {
                self.after_restart.state(waited)
            };
            let restarts = if self.after_restart == AfterRestart::Crashes {
                waited / 2
            } else {
                0
            };
            return Some(good(&json!({
                "State":{"Status":state,"ExitCode":code,"OOMKilled":false,
                    "Health":{"Status":health,"Log":[{"ExitCode":1,"Output":"check used topsecret1"}]}},
                "RestartCount":restarts
            }).to_string()));
        }
        None
    }
}

fn good(stdout: &str) -> Output {
    Output {
        success: true,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

/// Lets a test keep the pretend Docker it gave to the panel.
#[derive(Clone)]
struct Shared(Arc<Docker>);

impl Machine for Shared {
    fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
        let line = format!("{program} {}", args.join(" "));
        if line.contains("docker info") {
            self.0.looks.fetch_add(1, Ordering::Relaxed);
            return Ok(good(
                r#"{"ServerVersion":"27","MemTotal":1,"DockerRootDir":"/"}"#,
            ));
        }
        if line.contains("config --format") {
            return Ok(good(
                r#"{"name":"shop","services":{"app":{},"jobs":{},"mail":{}}}"#,
            ));
        }
        if line.contains("ps -a") {
            return Ok(self.0.ps());
        }
        if let Some(answer) = self.0.inspection(&line, args) {
            return Ok(answer);
        }
        if line.starts_with("docker stats") {
            // One that does not run uses nothing, so it is not asked about.
            assert!(line.contains("{{json .}} shop-app-1"), "{line}");
            assert!(!line.contains("shop-jobs-1"), "{line}");
            if self.0.refuses.load(Ordering::Relaxed) {
                return Ok(Output {
                    stderr: "no such thing as topsecret1".to_owned(),
                    ..Output::default()
                });
            }
            return Ok(good(
                r#"{"Name":"shop-app-1","CPUPerc":"0.07%","MemUsage":"21MiB / 7.6GiB","PIDs":"3"}"#,
            ));
        }
        if line.starts_with("docker logs") {
            self.0.read_logs.lock().unwrap().push(line);
            return Ok(Output {
                success: true,
                stdout: "2026-12-25T10:00:01.000000000Z first\n2026-12-25T10:00:03.000000000Z key is topsecret1\n".to_owned(),
                stderr: "2026-12-25T10:00:02.000000000Z \u{1b}[31msecond\u{1b}[0m\n".to_owned(),
            });
        }
        if line.starts_with("docker image ls") {
            return Ok(good("2.0\n1.0\n"));
        }
        if args.starts_with(&["image", "inspect"])
            && args
                .iter()
                .any(|arg| arg.contains("io.github.faridlab.orcargo.source"))
        {
            let labels = args[4..]
                .iter()
                .map(|tag| {
                    let label = if tag.ends_with(":2.0") {
                        json!({"commit": "a".repeat(40), "title": "Add a page"})
                    } else {
                        json!({"file": "shop.zip"})
                    };
                    json!(label.to_string()).to_string()
                })
                .collect::<Vec<_>>();
            self.0
                .source_looks
                .lock()
                .unwrap()
                .push(args[4..].iter().map(|tag| (*tag).to_owned()).collect());
            return Ok(good(&labels.join("\n")));
        }
        if line == "sh -c ./list.sh" {
            return Ok(good("1799999000 daily.sql\n1799990000 older.sql\n"));
        }
        // The backup command of the settings file made one just now.
        if line == "sh -c ./last.sh" {
            return Ok(good("1800000000\n"));
        }
        if line.contains("df -Pk") {
            return Ok(good("head\n/dev/a 100 41 59 41% /\n"));
        }
        // Asked before an `up`, and changes nothing: this machine has no gateway.
        if line.starts_with("docker inspect --type container") {
            return Ok(Output::default());
        }
        assert!(
            !self.0.panics.load(Ordering::Relaxed),
            "planned by the test"
        );
        self.0.did.lock().unwrap().push(line);
        if self.0.refuses.load(Ordering::Relaxed) {
            return Ok(Output {
                stderr: "no such thing as topsecret1".to_owned(),
                ..Output::default()
            });
        }
        Ok(good(""))
    }
    fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
        unreachable!("the page sends no messages")
    }
    fn step(
        &self,
        line: &str,
        _: &[(&str, &str)],
        show: &mut dyn FnMut(&str),
    ) -> Result<bool, RunError> {
        show("working with topsecret1");
        self.0.did.lock().unwrap().push(line.to_owned());
        Ok(self.0.steps_work.load(Ordering::Relaxed))
    }
    fn read(&self, path: &Path) -> std::io::Result<String> {
        if path.ends_with(".env") && path.to_string_lossy().contains("-from-code") {
            Ok("IMAGE=2.0\nAPP_IMAGE=orcargo-code/0123456789abcdef\nKEY=topsecret1\n".to_owned())
        } else if path.ends_with(".env") {
            Ok("IMAGE=shop:1.0\nKEY=topsecret1\n".to_owned())
        } else if path.ends_with("history.jsonl") {
            Ok(self.0.history.lock().unwrap().clone())
        } else {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }
    fn replace(&self, _: &Path, _: &str) -> std::io::Result<()> {
        Ok(())
    }
    fn create(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!("only init makes a file")
    }
    fn list(&self, _: &Path) -> std::io::Result<Vec<String>> {
        unreachable!("only init lists a folder")
    }
    fn append(&self, _: &Path, line: &str) -> std::io::Result<()> {
        self.0.history.lock().unwrap().push_str(line);
        Ok(())
    }
    fn has_variable(&self, _: &str) -> bool {
        false
    }
    fn locked(&self, _: &Path) -> bool {
        false
    }
    fn wait(&self, pause: Duration) {
        self.0
            .waited
            .fetch_add(u32::try_from(pause.as_secs()).unwrap(), Ordering::Relaxed);
    }
    fn exists(&self, _: &Path) -> bool {
        false
    }
    fn port_in_use(&self, _: &str, _: u16) -> bool {
        false
    }
    fn now(&self) -> u64 {
        1_800_000_000
    }
}

fn stack(name: &str) -> Stack {
    let folder: PathBuf =
        std::env::temp_dir().join(format!("orcargo-panel-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join(config::FILE_NAME);
    // Only the stacks of the tests about backups can make one.
    let backup = if name.starts_with("backup") {
        "    backup: {max_age: 26h, last_backup_command: ./last.sh, command: ./backup.sh, list_command: ./list.sh, restore: [put-back]}\n"
    } else {
        ""
    };
    std::fs::write(
        &path,
        format!(
            "
version: 1
name: shop
environments:
  dev:
    compose_file: compose.yaml
    env_file: .env
    version_setting: IMAGE
    finishes: [jobs]
    update:
      before_migrate: [stop]
      migrate: [migrate]
      after_migrate: [start]
{backup}"
        ),
    )
    .unwrap();
    config::load(&path, None).unwrap()
}

/// Carries out an order as `orcargo job` does, in a thread in the place of a program.
fn launch(name: &str, docker: &Arc<Docker>) -> Launch {
    let (name, docker) = (name.to_owned(), docker.clone());
    Box::new(move |_, number, order, file| {
        let (stack, machine) = (stack(&name), Shared(docker.clone()));
        let order = serde_json::from_str(order)?;
        std::thread::spawn(move || job::work(&stack, &machine, number, &order, &file).unwrap());
        Ok(())
    })
}

fn web() -> Caller {
    Caller::new(Asker::WebKey, Role::Operator)
}

fn ask(panel: &Panel<Shared>, path: &str, body: Option<&str>) -> Result<Value, Refusal> {
    ask_as(&web(), panel, path, body)
}

fn ask_as(
    caller: &Caller,
    panel: &Panel<Shared>,
    path: &str,
    body: Option<&str>,
) -> Result<Value, Refusal> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    panel
        .answer(Ask {
            caller,
            method: if body.is_some() { "POST" } else { "GET" },
            path,
            query,
            body: body.unwrap_or_default(),
        })
        .map(|text| serde_json::from_str(&text).unwrap())
}

/// Runs a test with a page for one stack. The function it gets asks for a path, with a body to post.
fn with_page(
    name: &str,
    docker: &Arc<Docker>,
    test: impl FnOnce(&dyn Fn(&str, Option<&str>) -> Result<Value, Refusal>),
) {
    drop(std::fs::remove_dir_all(stack(name).folder));
    let panel = Panel::new(
        vec![(stack(name), Shared(docker.clone()))],
        launch(name, docker),
    );
    test(&|path, body| ask(&panel, path, body));
    drop(std::fs::remove_dir_all(stack(name).folder));
}

type Page<'a> = &'a dyn Fn(&str, Option<&str>) -> Result<Value, Refusal>;

/// Waits until the job is over or asks something.
fn job(page: Page) -> Value {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let job = page("stacks/0/job?after=0", None).unwrap();
        if job["running"] == false || !job["question"].is_null() {
            return job;
        }
        assert!(Instant::now() < until, "the job does not end: {job}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn act(page: Page, order: &str) -> Value {
    page("stacks/0/act", Some(order)).unwrap();
    job(page)
}

#[test]
fn shows_the_stacks_and_one_look_serves_every_page() {
    let docker = Arc::<Docker>::default();
    with_page("look", &docker, |page| {
        let all = page("stacks", None).unwrap();
        assert_eq!(all[0]["name"], "shop");
        assert_eq!(all[0]["version"], "1.0");
        assert_eq!(all[0]["can_update"], true);
        assert_eq!(all[0]["can_restore"], false);
        let status = page("stacks/0/status", None).unwrap();
        assert_eq!(status["services"][0]["ports"], serde_json::json!([8080]));
        assert!(status["services"][1].get("ports").is_none());
        page("stacks/0/status", None).unwrap();
        assert_eq!(docker.looks.load(Ordering::Relaxed), 1);
        let usage = page("stacks/0/usage", None).unwrap();
        assert_eq!(usage[0]["cpu"], "0.07%");
        assert_eq!(usage[0]["memory"], "21MiB / 7.6GiB");
        assert_eq!(docker.did(), Vec::<String>::new());
    });
}

#[test]
fn a_log_is_in_order_and_without_secrets() {
    let docker = Arc::<Docker>::default();
    with_page("logs", &docker, |page| {
        let lines = page("stacks/0/logs?name=shop-app-1", None).unwrap();
        let texts: Vec<&str> = lines
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line["text"].as_str().unwrap())
            .collect();
        assert_eq!(texts, ["first", "second", "key is [hidden]"]);
        for other in ["other-app-1", "--help", ""] {
            let refused = page(&format!("stacks/0/logs?name={other}"), None).unwrap_err();
            assert_eq!(refused.status, StatusCode::NOT_FOUND, "{other}");
        }
    });
}

#[test]
fn a_log_gives_as_many_lines_as_asked_within_a_bound() {
    let docker = Arc::<Docker>::default();
    with_page("log-lines", &docker, |page| {
        for more in ["", "&lines=1000", "&lines=2000"] {
            page(&format!("stacks/0/logs?name=shop-app-1{more}"), None).unwrap();
        }
        for wrong in ["0", "2001", "-1", "+500", "all", "", "99999999999999999999"] {
            let path = format!("stacks/0/logs?name=shop-app-1&lines={wrong}");
            let refused = page(&path, None).unwrap_err();
            assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{wrong}");
            assert_eq!(refused.message, "lines is a number from 1 to 2000");
        }
        let asked: Vec<String> = ["500", "1000", "2000"]
            .map(|lines| format!("docker logs --timestamps --tail {lines} shop-app-1"))
            .into();
        assert_eq!(*docker.read_logs.lock().unwrap(), asked);
    });
}

#[test]
fn starts_stops_and_restarts_only_what_belongs_to_the_stack() {
    let docker = Arc::<Docker>::default();
    with_page("act", &docker, |page| {
        for order in [
            r#"{"do":"restart","name":"shop-app-1"}"#,
            r#"{"do":"stop","name":"shop-app-1"}"#,
            r#"{"do":"start","name":"shop-jobs-1"}"#,
            r#"{"do":"start","name":"mail"}"#,
            r#"{"do":"start_all"}"#,
            r#"{"do":"stop_all"}"#,
        ] {
            assert_eq!(act(page, order)["problem"], Value::Null, "{order}");
        }
        let did = docker.did();
        assert_eq!(
            did.get(..3).unwrap(),
            [
                "docker restart shop-app-1",
                "docker stop shop-app-1",
                "docker start shop-jobs-1"
            ]
        );
        assert!(did[3].ends_with("up -d mail"), "{}", did[3]);
        assert!(did[4].ends_with("up -d"), "{}", did[4]);
        assert!(did[5].ends_with(" stop"), "{}", did[5]);
        for order in [
            r#"{"do":"stop","name":"other-app-1"}"#,
            r#"{"do":"stop","name":"mail"}"#,
            r#"{"do":"start","name":"--help"}"#,
        ] {
            let ended = act(page, order);
            assert!(
                ended["problem"].as_str().unwrap().contains("has no"),
                "{ended}"
            );
        }
        assert_eq!(docker.did().len(), 6);
        assert_eq!(docker.waited.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn a_restart_waits_until_the_service_is_healthy_or_says_why() {
    use AfterRestart::{
        Crashes, Exits, NoAnswer, NoCheck, NoCount, RestartsOnce, Starting, Starts, Unhealthy,
    };
    for (name, after_restart, waited, problem, last_line) in [
        ("healthy", Starts, 2, None, Some("shop-app-1 is healthy.")),
        ("no-check", NoCheck, 10, None, Some("shop-app-1 runs. It has no health check, so nothing shows that it works.")),
        ("restarts-once", RestartsOnce, 14, None, Some("shop-app-1 runs. It has no health check, so nothing shows that it works.")),
        ("no-count", NoCount, 120, Some("shop-app-1 is not healthy: Docker does not answer."), None),
        ("unhealthy", Unhealthy, 0, Some("shop-app-1 is not healthy: It runs, but its health check fails."), None),
        ("exits", Exits, 2, Some("shop-app-1 is not healthy: It ended with an error (exit code 1)."), None),
        ("crashes", Crashes, 6, Some("shop-app-1 is not healthy: It crashed (exit code 139). Docker started it again 3 times."), None),
        ("starting", Starting, 120, Some("shop-app-1 is not healthy: It runs, and its health check has not succeeded yet."), None),
        ("no-answer", NoAnswer, 120, Some("shop-app-1 is not healthy: Docker does not answer."), None),
    ] {
        let docker = Arc::new(Docker { after_restart, ..Docker::default() });
        with_page(name, &docker, |page| {
            let ended = act(page, r#"{"do":"restart","name":"shop-app-1"}"#);
            assert_eq!(ended["problem"].as_str(), problem, "{ended}");
            let lines = ended["lines"].as_array().unwrap();
            assert!(lines.contains(&json!("Waiting until shop-app-1 is healthy, at most 2 minutes.")), "{ended}");
            if let Some(line) = last_line {
                assert_eq!(lines.last(), Some(&json!(line)), "{ended}");
            }
            if after_restart == Unhealthy {
                for line in ["The health check said: check used [hidden]", "key is [hidden]"] {
                    assert!(lines.contains(&json!(line)), "{ended}");
                }
            }
            assert!(!ended.to_string().contains("topsecret1"), "{ended}");
            assert_eq!(docker.waited.load(Ordering::Relaxed), waited, "{name}");
        });
    }
}

#[test]
fn a_viewer_sees_the_reason_but_no_program_text() {
    let name = "why-viewer";
    let docker = Arc::<Docker>::default();
    let panel = Panel::new(
        vec![(stack(name), Shared(docker.clone()))],
        launch(name, &docker),
    );
    let status = |caller| ask_as(caller, &panel, "stacks/0/status", None).unwrap();
    let (operator, viewer) = (web(), viewer());
    let (operator, viewer) = (status(&operator), status(&viewer));
    let (operator, viewer) = (
        &operator["services"][1]["why"],
        &viewer["services"][1]["why"],
    );
    assert_eq!(viewer["reason"], "It ended with an error (exit code 1).");
    assert_eq!(viewer["reason"], operator["reason"]);
    assert_eq!(operator["check"], "check used [hidden]");
    assert_eq!(operator["lines"], "first\nsecond\nkey is [hidden]");
    for field in ["check", "lines"] {
        assert_eq!(viewer[field], "The details are for operators.");
    }
    drop(std::fs::remove_dir_all(stack(name).folder));
}

#[test]
fn a_look_after_a_change_is_a_new_one() {
    let docker = Arc::<Docker>::default();
    with_page("fresh", &docker, |page| {
        page("stacks/0/status", None).unwrap();
        act(page, r#"{"do":"restart","name":"shop-app-1"}"#);
        page("stacks/0/status", None).unwrap();
        assert_eq!(docker.looks.load(Ordering::Relaxed), 2);
    });
}

#[test]
fn what_is_not_an_order_is_refused() {
    let docker = Arc::<Docker>::default();
    with_page("orders", &docker, |page| {
        for order in [
            "",
            "{}",
            r#"{"do":"delete","name":"shop-app-1"}"#,
            r#"{"do":"update","version":"1.0; rm -rf /"}"#,
            r#"{"do":"rollback","database":"drop"}"#,
            r#"{"do":"rollback","database":"keep","without_backup":true}"#,
            r#"{"do":"restart"}"#,
        ] {
            let refused = page("stacks/0/act", Some(order)).unwrap_err();
            assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{order}");
        }
        for path in [
            "",
            "stacks/1/status",
            "stacks/x/status",
            "stacks/0",
            "stacks/0/act",
            "stacks/0/job/1",
        ] {
            assert_eq!(
                page(path, None).unwrap_err().status,
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }
    });
}

#[test]
fn a_failure_is_told_without_secrets() {
    let docker = Arc::<Docker>::default();
    docker.refuses.store(true, Ordering::Relaxed);
    with_page("refuses", &docker, |page| {
        let ended = act(page, r#"{"do":"restart","name":"shop-app-1"}"#);
        assert_eq!(
            ended["problem"],
            "Docker could not do it: no such thing as [hidden]"
        );
    });
}

#[test]
fn a_change_that_breaks_off_is_over_and_the_next_one_can_begin() {
    let docker = Arc::<Docker>::default();
    docker.panics.store(true, Ordering::Relaxed);
    with_page("panics", &docker, |page| {
        let ended = act(page, r#"{"do":"stop_all"}"#);
        assert!(ended["problem"].as_str().unwrap().contains("in the middle"));
        assert_eq!(ended["finished"], Value::Null);
        docker.panics.store(false, Ordering::Relaxed);
        assert_eq!(act(page, r#"{"do":"stop_all"}"#)["problem"], Value::Null);
        // Both are written down, the newest first.
        let all = page("stacks/0/jobs", None).unwrap();
        assert_eq!((&all[0]["id"], &all[1]["id"]), (&2.into(), &1.into()));
        assert_eq!(all[0]["finished"], 1_800_000_000);
        assert_eq!(all[1]["title"], "Stop everything");
        assert!(all[1]["problem"]
            .as_str()
            .unwrap()
            .contains("in the middle"));
        let old = page("stacks/0/job?id=1&after=0", None).unwrap();
        assert_eq!(old["lines"], serde_json::json!(["> docker compose stop"]));
        assert!(page("stacks/0/job?id=9", None).is_err());
    });
    assert_eq!(docker.did().len(), 1);
}

#[test]
fn a_page_that_comes_later_can_answer_the_question() {
    let docker = Arc::<Docker>::default();
    with_page("later", &docker, |page| {
        act(page, r#"{"do":"update","version":"1.1"}"#);
        let panel = Panel::new(
            vec![(stack("later"), Shared(docker.clone()))],
            Box::new(|_, _, _, _| panic!("nothing new begins")),
        );
        let later: Page = &|path, body| ask(&panel, path, body);
        assert_eq!(job(later)["question"]["number"], 1);
        let busy = later("stacks/0/act", Some(r#"{"do":"stop_all"}"#)).unwrap_err();
        assert_eq!(busy.status, StatusCode::CONFLICT);
        later(
            "stacks/0/reply",
            Some(r#"{"job":1,"question":1,"yes":false}"#),
        )
        .unwrap();
        assert_eq!(job(page)["problem"], "nothing was changed");
    });
}

#[test]
fn a_change_that_cannot_start_says_so_and_holds_nothing() {
    let docker = Arc::<Docker>::default();
    drop(std::fs::remove_dir_all(stack("launch").folder));
    let panel = Panel::new(
        vec![(stack("launch"), Shared(docker))],
        Box::new(|_, _, _, _| Err(std::io::ErrorKind::NotFound.into())),
    );
    for _ in 0..2 {
        let refused = ask(&panel, "stacks/0/act", Some(r#"{"do":"stop_all"}"#)).unwrap_err();
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    }
    let job = ask(&panel, "stacks/0/job", None).unwrap();
    assert_eq!((&job["id"], &job["running"]), (&2.into(), &false.into()));
    drop(std::fs::remove_dir_all(stack("launch").folder));
}

#[test]
fn an_update_asks_first_and_only_the_right_answer_counts() {
    let docker = Arc::<Docker>::default();
    with_page("asks", &docker, |page| {
        let asked = act(page, r#"{"do":"update","version":"1.1"}"#);
        assert_eq!(asked["question"]["number"], 1, "{asked}");
        // One change at a time, also while it waits.
        let busy = page("stacks/0/act", Some(r#"{"do":"stop_all"}"#)).unwrap_err();
        assert_eq!(busy.status, StatusCode::CONFLICT);
        for old in [
            r#"{"job":0,"question":1,"yes":true}"#,
            r#"{"job":1,"question":2,"yes":true}"#,
        ] {
            assert!(page("stacks/0/reply", Some(old)).is_err(), "{old}");
        }
        page(
            "stacks/0/reply",
            Some(r#"{"job":1,"question":1,"yes":false}"#),
        )
        .unwrap();
        let ended = job(page);
        assert_eq!(ended["problem"], "nothing was changed");
        assert_eq!(docker.did(), Vec::<String>::new());
    });
}

#[test]
fn nothing_starts_by_hand_while_an_update_is_unfinished() {
    let docker = Arc::<Docker>::default();
    docker.history.lock().unwrap().push_str(
        r#"{"event":"started","time":100,"kind":"update","from":"1.0","to":"1.1","first":100,"before":null}
{"event":"database_touched","time":110}
{"event":"finished","time":120,"ending":"failed","message":"no"}
"#,
    );
    with_page("unfinished", &docker, |page| {
        for order in [
            r#"{"do":"start_all"}"#,
            r#"{"do":"start","name":"shop-jobs-1"}"#,
            r#"{"do":"restart","name":"shop-app-1"}"#,
        ] {
            let ended = act(page, order);
            assert!(
                ended["problem"]
                    .as_str()
                    .unwrap()
                    .contains("finish the update"),
                "{ended}"
            );
        }
        assert_eq!(docker.did(), Vec::<String>::new());
        // Stopping is always safe.
        assert_eq!(act(page, r#"{"do":"stop_all"}"#)["problem"], Value::Null);
    });
}

#[test]
fn a_page_gets_only_the_lines_it_does_not_have() {
    let docker = Arc::<Docker>::default();
    with_page("lines", &docker, |page| {
        let ended = act(page, r#"{"do":"stop_all"}"#);
        assert_eq!(ended["lines"], serde_json::json!(["> docker compose stop"]));
        let next = ended["next"].as_u64().unwrap();
        let rest = page(&format!("stacks/0/job?after={next}"), None).unwrap();
        assert_eq!(rest["lines"], serde_json::json!([]));
        assert!(page("stacks/0/job?after=99", None).is_ok());
    });
}

fn viewer() -> Caller {
    Caller::new(
        Asker::Person {
            id: 9,
            name: "vera".to_owned(),
        },
        Role::Viewer,
    )
}

fn key_of(id: i64) -> Caller {
    Caller::new(
        Asker::Key {
            id,
            name: "ci".to_owned(),
            person_id: 1,
            person: "olga".to_owned(),
        },
        Role::Operator,
    )
}

#[test]
fn a_viewer_gets_no_text_of_programs() {
    // What the failing step and Docker print.
    const MARKER: &str = "working with";
    let docker = Arc::<Docker>::default();
    drop(std::fs::remove_dir_all(stack("viewer").folder));
    let panel = Panel::new(
        vec![(stack("viewer"), Shared(docker.clone()))],
        launch("viewer", &docker),
    );
    let page: Page = &|path, body| ask(&panel, path, body);
    act(page, r#"{"do":"update","version":"1.1"}"#);
    page(
        "stacks/0/reply",
        Some(r#"{"job":1,"question":1,"yes":true}"#),
    )
    .unwrap();
    // The step shows its line, fails, and the history keeps why.
    let until = Instant::now() + Duration::from_secs(10);
    while page("stacks/0/job", None).unwrap()["running"] == true {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(page("stacks/0/job", None)
        .unwrap()
        .to_string()
        .contains(MARKER));
    let secret_of = |caller: &Caller, path: &str| {
        ask_as(caller, &panel, path, None)
            .map_or_else(|refusal| refusal.message, |value| value.to_string())
    };
    let history = secret_of(&web(), "stacks/0/history");
    let why = serde_json::from_str::<Value>(&history).unwrap()["attempts"][0]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(why, "");
    for path in [
        "stacks",
        "problems",
        "stacks/0/status",
        "stacks/0/history",
        "stacks/0/jobs",
        "stacks/0/job",
    ] {
        let seen = secret_of(&viewer(), path);
        assert!(!seen.contains(MARKER), "{path}: {seen}");
        assert!(!seen.contains(&why), "{path}: {seen}");
    }
    let seen = secret_of(&viewer(), "stacks/0/history");
    assert!(seen.contains("The details are for operators."), "{seen}");
    assert!(seen.contains("\"ending\":"), "how it ended stays: {seen}");
    // What Orcargo counted itself is no text of a program.
    let status = ask_as(&viewer(), &panel, "stacks/0/status", None).unwrap();
    let mut findings = status["findings"].as_array().unwrap().iter();
    let disk = findings.find(|one| one["label"] == "disk").unwrap();
    assert_eq!(disk["detail"], "The details are for operators.");
    assert_eq!(
        disk["disk"],
        json!({ "used_percent": 41, "free": 59 * 1024 })
    );
    // An error on this side can hold what Docker said.
    docker.refuses.store(true, Ordering::Relaxed);
    let refused = secret_of(&viewer(), "stacks/0/usage");
    assert!(
        refused.starts_with("Orcargo cannot answer now."),
        "{refused}"
    );
    // Somebody else who may read it still does, also right after a viewer looked.
    assert!(secret_of(&web(), "stacks/0/history").contains(&why));
    drop(std::fs::remove_dir_all(stack("viewer").folder));
}

#[test]
fn every_change_says_who_asked_and_who_answered() {
    let docker = Arc::<Docker>::default();
    drop(std::fs::remove_dir_all(stack("who").folder));
    let panel = Panel::new(
        vec![(stack("who"), Shared(docker.clone()))],
        launch("who", &docker),
    );
    let page: Page = &|path, body| ask(&panel, path, body);
    let act_as = |caller: &Caller, order: &str| {
        ask_as(caller, &panel, "stacks/0/act", Some(order)).unwrap();
        job(page)
    };
    let asked = act_as(&key_of(4), r#"{"do":"update","version":"1.1"}"#);
    assert_eq!(asked["by"]["kind"], "key");
    let answer = r#"{"job":1,"question":1,"yes":true}"#;
    // Another key of the same person may not answer; a person may.
    let refused = ask_as(&key_of(5), &panel, "stacks/0/reply", Some(answer)).unwrap_err();
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let person = Caller::new(
        Asker::Person {
            id: 2,
            name: "piet".to_owned(),
        },
        Role::Operator,
    );
    ask_as(&person, &panel, "stacks/0/reply", Some(answer)).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let ended = loop {
        let ended = page("stacks/0/job", None).unwrap();
        if ended["running"] == false {
            break ended;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(ended["answered_by"][0]["name"], "piet");
    let history = page("stacks/0/history", None).unwrap();
    assert_eq!(history["attempts"][0]["by"]["id"], 4);
    drop(std::fs::remove_dir_all(stack("who").folder));
}

#[test]
fn what_an_older_orcargo_wrote_still_reads() {
    let docker = Arc::<Docker>::default();
    docker.history.lock().unwrap().push_str(
        r#"{"event":"started","time":100,"kind":"update","from":"1.0","to":"1.1","first":100,"before":null}"#,
    );
    with_page("old", &docker, |page| {
        let folder = stack("old").folder.join(".orcargo/dev/jobs");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("1.jsonl"),
            "{\"event\":\"started\",\"time\":1,\"title\":\"Go back\"}\n\
             {\"event\":\"asked\",\"number\":1,\"text\":\"Go on?\"}\n\
             {\"event\":\"answered\"}\n\
             {\"event\":\"ended\",\"time\":2,\"problem\":null}\n",
        )
        .unwrap();
        let old = page("stacks/0/job?id=1", None).unwrap();
        assert_eq!(
            (&old["title"], &old["finished"]),
            (&"Go back".into(), &2.into())
        );
        assert!(old.get("by").is_none());
        let history = page("stacks/0/history", None).unwrap();
        assert!(history["attempts"][0].get("by").is_none());
    });
}

#[test]
fn a_backup_is_ordered_like_any_change_and_written_down() {
    let docker = Arc::<Docker>::default();
    docker.steps_work.store(true, Ordering::Relaxed);
    drop(std::fs::remove_dir_all(stack("backup-works").folder));
    let panel = Panel::new(
        vec![(stack("backup-works"), Shared(docker.clone()))],
        launch("backup-works", &docker),
    );
    let page: Page = &|path, body| ask(&panel, path, body);
    let all = page("stacks", None).unwrap();
    assert_eq!(all[0]["can_backup"], true);
    // Somebody else wrote this command, so what it stops is not known.
    assert!(all[0].get("backup_stops_app").is_none());
    assert_eq!(
        page("stacks/0/history", None).unwrap()["last_backup"],
        Value::Null
    );

    ask_as(
        &key_of(4),
        &panel,
        "stacks/0/act",
        Some(r#"{"do":"backup"}"#),
    )
    .unwrap();
    let ended = job(page);
    assert_eq!(ended["title"], "Back up");
    assert_eq!(ended["problem"], Value::Null);
    assert_eq!(ended["by"]["kind"], "key");
    assert_eq!(
        ended["lines"],
        serde_json::json!(["Making a backup.", "Backup made at 2027-01-15 08:00:00+00."])
    );
    // Only the command of the settings file ran.
    assert_eq!(docker.did(), ["./backup.sh"]);
    let last = &page("stacks/0/history", None).unwrap()["last_backup"];
    assert_eq!(last["finished"], 1_800_000_000_u64);
    assert_eq!(last["succeeded"], true);
    assert_eq!(last["by"]["id"], 4);
    // A viewer may know when, and gets nothing a program said.
    let seen = ask_as(&viewer(), &panel, "stacks/0/history", None).unwrap();
    assert_eq!(seen["last_backup"]["finished"], 1_800_000_000_u64);
    assert!(!ask_as(&viewer(), &panel, "stacks/0/jobs", None)
        .unwrap()
        .to_string()
        .contains("Making a backup"));
    drop(std::fs::remove_dir_all(stack("backup-works").folder));
}

#[test]
fn a_backup_that_fails_says_so_and_is_no_last_backup() {
    let docker = Arc::<Docker>::default();
    with_page("backup-fails", &docker, |page| {
        let ended = act(page, r#"{"do":"backup"}"#);
        assert_eq!(ended["problem"], "the backup command failed");
        // What the command printed can be the data itself.
        assert!(!ended.to_string().contains("topsecret1"));
        let history = page("stacks/0/history", None).unwrap();
        assert_eq!(history["last_backup"], Value::Null);
        // The next change can begin.
        assert_eq!(act(page, r#"{"do":"stop_all"}"#)["problem"], Value::Null);
    });
}

#[test]
fn the_page_lists_the_backups_and_puts_one_back() {
    let docker = Arc::<Docker>::default();
    *docker.history.lock().unwrap() = concat!(
        r#"{"event":"started","time":1799995000,"kind":"update","from":"0.9","to":"1.0","first":1799995000,"before":null}"#,
        "\n",
        r#"{"event":"finished","time":1799995100,"ending":"succeeded","message":""}"#,
        "\n"
    )
    .to_owned();
    docker.steps_work.store(true, Ordering::Relaxed);
    with_page("backup-back", &docker, |page| {
        let points = page("stacks/0/restore-points", None).unwrap();
        assert_eq!(points["blocked"], Value::Null);
        assert_eq!(points["can_backup"], true);
        let first = &points["backups"][0];
        assert_eq!(
            (&first["name"], &first["version"]),
            (&"daily.sql".into(), &"1.0".into())
        );
        assert_eq!(first["refused"], Value::Null);
        let why = points["backups"][1]["refused"].as_str().unwrap();
        assert!(why.contains("made with 0.9"), "{why}");

        let order = |name: &str| {
            format!(r#"{{"do":"restore","backup":"daily.sql","made":1799999000,"name":"{name}"}}"#)
        };
        let refused = page("stacks/0/act", Some(&order("other"))).unwrap_err();
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        for odd in [
            r#"{"do":"restore","backup":"$(id)","made":1,"name":"shop"}"#,
            r#"{"do":"restore","backup":"daily.sql","name":"shop"}"#,
        ] {
            let refused = page("stacks/0/act", Some(odd)).unwrap_err();
            assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{odd}");
        }
        assert_eq!(docker.did(), Vec::<String>::new());

        // The steps work, but a service of this machine is always down: that is no good end.
        let ended = act(page, &order("shop"));
        let problem = ended["problem"].as_str().unwrap();
        assert!(problem.contains("The restore did not finish"), "{ended}");
        assert_eq!(docker.did()[..2], ["./backup.sh", "put-back"]);
        let restore = &page("stacks/0/history", None).unwrap()["last_restore"];
        assert_eq!(restore["succeeded"], false);
        assert_eq!(restore["made"], 1_799_999_000);
        assert_eq!(restore["kept"], 1_800_000_000);
    });
    drop(std::fs::remove_dir_all(stack("backup-back").folder));
}

#[test]
fn the_page_lists_the_earlier_versions_and_starts_one() {
    let docker = Arc::<Docker>::default();
    *docker.history.lock().unwrap() = [("0.9", "1.0", 1_799_980_000), ("1.0", "2.0", 1_799_995_000)]
        .map(|(from, to, time)| {
            let ended = time + 100;
            format!(
                "{{\"event\":\"started\",\"time\":{time},\"kind\":\"update\",\"from\":\"{from}\",\"to\":\"{to}\",\"first\":{time},\"before\":null}}\n\
                 {{\"event\":\"finished\",\"time\":{ended},\"ending\":\"succeeded\",\"message\":\"\"}}\n"
            )
        })
        .concat();
    docker.steps_work.store(true, Ordering::Relaxed);
    with_page("backup-from-code", &docker, |page| {
        let versions = |page: Page| page("stacks/0/versions", None).unwrap();
        assert_eq!(page("stacks", None).unwrap()[0]["versions"], true);
        let seen = versions(page);
        assert_eq!(
            (&seen["version"], &seen["data"]),
            (&json!("2.0"), &json!(true))
        );
        assert_eq!(seen["blocked"], Value::Null);
        assert_eq!(seen["format"], 1);
        assert_eq!(
            seen["source"],
            json!({"commit":"a".repeat(40), "title":"Add a page"})
        );
        let first = &seen["earlier"][0];
        assert_eq!(
            (&first["version"], &first["started"], &first["backup"]),
            (&json!("1.0"), &json!(1_799_980_100), &json!(1_799_990_000))
        );
        assert_eq!(first["refused"], Value::Null);
        assert_eq!(first["source"], json!({"file":"shop.zip"}));
        assert_eq!(seen["earlier"][1]["source"], Value::Null);
        let looks = docker.source_looks.lock().unwrap();
        assert_eq!(looks.len(), 1);
        assert_eq!(
            looks[0]
                .iter()
                .map(|tag| tag.rsplit_once(':').unwrap().1)
                .collect::<Vec<_>>(),
            ["2.0", "1.0"]
        );
        drop(looks);
        // Its image was removed.
        assert!(seen["earlier"][1]["refused"]
            .as_str()
            .unwrap()
            .contains("image"));

        let restore = |name: &str| {
            json!({ "do": "back_to", "version": "1.0", "data": { "restore": { "made": 1_799_990_000, "name": name } } })
                .to_string()
        };
        for odd in [
            restore("other"),
            json!({ "do": "back_to", "version": "$(id)", "data": "keep" }).to_string(),
            json!({ "do": "back_to", "version": "1.0", "data": { "restore": { "name": "shop" } } })
                .to_string(),
        ] {
            let refused = page("stacks/0/act", Some(&odd)).unwrap_err();
            assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{odd}");
        }
        assert_eq!(docker.did(), Vec::<String>::new());

        // The person agreed in the window, so nothing asks once more. A service of this machine is always down,
        // so there is no good end here.
        let ended = act(page, &restore("shop"));
        assert_eq!(
            ended["title"],
            "Go back to 1.0 and its data of 2027-01-15 05:13:20+00"
        );
        assert_eq!(ended["question"], Value::Null);
        assert!(
            ended["problem"]
                .as_str()
                .unwrap()
                .contains("Going back did not finish"),
            "{ended}"
        );
        assert_eq!(docker.did()[..2], ["./backup.sh", "put-back"]);
        // Until that is settled nobody chooses another one.
        assert!(versions(page)["blocked"].is_string());
    });
    drop(std::fs::remove_dir_all(stack("backup-from-code").folder));
}

#[test]
fn a_stack_without_a_backup_command_refuses_before_anything_begins() {
    let docker = Arc::<Docker>::default();
    with_page("plain", &docker, |page| {
        assert_eq!(page("stacks", None).unwrap()[0]["can_backup"], false);
        let refused = page("stacks/0/act", Some(r#"{"do":"backup"}"#)).unwrap_err();
        assert_eq!(refused.status, StatusCode::CONFLICT);
        assert!(refused.message.contains("backup.command"));
        let restore = r#"{"do":"rollback","database":"restore"}"#;
        let refused = page("stacks/0/act", Some(restore)).unwrap_err();
        assert_eq!(refused.status, StatusCode::CONFLICT);
        assert!(refused.message.contains("without_backup"));
        for what in ["restore-points", "versions"] {
            let unknown = page(&format!("stacks/0/{what}"), None).unwrap_err();
            assert_eq!(unknown.status, StatusCode::CONFLICT);
        }
        assert_eq!(page("stacks", None).unwrap()[0].get("versions"), None);
        assert_eq!(page("stacks/0/jobs", None).unwrap(), serde_json::json!([]));
        // An order names nothing of its own: no command, and no other field.
        for order in [
            r#"{"do":"backup","command":"rm -rf /"}"#,
            r#"{"do":"backup","name":"shop-app-1"}"#,
        ] {
            let refused = page("stacks/0/act", Some(order)).unwrap_err();
            assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{order}");
        }
    });
    assert_eq!(docker.did(), Vec::<String>::new());
}

#[test]
fn a_deployment_is_not_seen_or_answered_beside_the_workspace() {
    use std::io::Write as _;
    let docker = Arc::<Docker>::default();
    let name = "deploy-apart";
    drop(std::fs::remove_dir_all(stack(name).folder));
    let panel = Panel::new(
        vec![(stack(name), Shared(docker.clone()))],
        launch(name, &docker),
    );
    let jobs = job::Jobs::of(&stack(name));
    let (other, file) = jobs
        .begin("Stop everything", 90, None, job::Origin::Panel)
        .unwrap();
    job::fail(&file, 91, "no").unwrap();
    // One that waits for the owner's yes, as another panel of the same folder started it.
    let (number, file) = jobs
        .begin("Deploy 1.2.0", 100, None, job::Origin::Panel)
        .unwrap();
    (&file)
        .write_all(b"{\"event\":\"asked\",\"number\":1,\"text\":\"Go on?\"}\n")
        .unwrap();
    let owner = Caller::new(Asker::WebKey, Role::Owner);
    let admin = Caller::new(
        Asker::Person {
            id: 2,
            name: "adam".to_owned(),
        },
        Role::Admin,
    );
    let reply = format!(r#"{{"job":{number},"question":1,"yes":true}}"#);
    for caller in [web(), admin, key_of(1), viewer(), owner] {
        let ask = |path: &str, body| ask_as(&caller, &panel, path, body);
        let refused = ask("stacks/0/reply", Some(&reply)).unwrap_err();
        assert_eq!(refused.status, StatusCode::NOT_FOUND);
        let refused = ask(&format!("stacks/0/job?id={number}"), None).unwrap_err();
        assert_eq!(refused.status, StatusCode::NOT_FOUND);
        // The last change is the last one that belongs here.
        assert_eq!(ask("stacks/0/job", None).unwrap()["id"], other);
        let all = ask("stacks/0/jobs", None).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
    }
    // Nobody's yes reached it.
    assert!(jobs.read(number).unwrap().question.is_some());
    drop(std::fs::remove_dir_all(stack(name).folder));
}
