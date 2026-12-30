//! `init` against a folder that is only written down here.

#![allow(clippy::unwrap_used, reason = "a panic here is the failure report")]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use orcargo::config;
use orcargo::init::{self, InitError};
use orcargo::machine::{Machine, Output, RunError};

const FOLDER: &str = "/srv/shop";
const PROJECT: &str = r#"{"name":"secretname","services":{
    "app":{"ports":[{"published":"18080"}],"environment":{"PASSWORD":"topsecret"}},
    "db":{"healthcheck":{"test":["CMD-SHELL","true"]}}}}"#;

struct Folder {
    files: RefCell<BTreeMap<PathBuf, String>>,
    /// What Compose answers for a file it reads.
    project: &'static str,
    /// Per-file Compose answers, overriding `project`.
    answers: Vec<(&'static str, &'static str)>,
    /// Compose files that Compose refuses, with its message.
    refuses: Vec<(&'static str, &'static str)>,
    commands: RefCell<Vec<String>>,
}

impl Folder {
    fn with(names: &[&str]) -> Self {
        let files = names
            .iter()
            .map(|name| {
                let text = if name.starts_with(".env") {
                    "PASSWORD=topsecret\nSTACK=secretname\nPORT=18080\n"
                } else {
                    ""
                };
                (Path::new(FOLDER).join(name), text.to_owned())
            })
            .collect();
        Self {
            files: RefCell::new(files),
            project: PROJECT,
            answers: Vec::new(),
            refuses: Vec::new(),
            commands: RefCell::new(Vec::new()),
        }
    }

    fn answering(mut self, project: &'static str) -> Self {
        self.project = project;
        self
    }

    fn answering_for(mut self, file: &'static str, project: &'static str) -> Self {
        self.answers.push((file, project));
        self
    }

    fn settings(&self) -> Option<String> {
        self.files
            .borrow()
            .get(&Path::new(FOLDER).join("orcargo.yaml"))
            .cloned()
    }

    fn run_init(&self) -> Result<init::Written, InitError> {
        init::run(Path::new(FOLDER), self)
    }
}

impl Machine for Folder {
    fn run(&self, program: &str, args: &[&str], _: Duration) -> Result<Output, RunError> {
        let line = format!("{program} {}", args.join(" "));
        assert!(line.contains(" config --format json"), "{line}");
        self.commands.borrow_mut().push(line.clone());
        let refused = self
            .refuses
            .iter()
            .find(|(file, _)| line.contains(&format!("{FOLDER}/{file} ")));
        let project = self
            .answers
            .iter()
            .find(|(file, _)| line.contains(&format!("{FOLDER}/{file} ")))
            .map_or(self.project, |(_, answer)| *answer);
        Ok(match refused {
            Some((_, message)) => Output {
                success: false,
                stdout: String::new(),
                stderr: (*message).to_owned(),
            },
            None => Output {
                success: true,
                stdout: project.to_owned(),
                stderr: String::new(),
            },
        })
    }
    fn feed(&self, _: &str, _: &[&str], _: &str, _: Duration) -> Result<Output, RunError> {
        unreachable!("init sends nothing")
    }
    fn step(&self, _: &str, _: &[(&str, &str)], _: &mut dyn FnMut(&str)) -> Result<bool, RunError> {
        unreachable!("init runs no step")
    }
    fn read(&self, path: &Path) -> std::io::Result<String> {
        self.files
            .borrow()
            .get(path)
            .cloned()
            .ok_or_else(|| ErrorKind::NotFound.into())
    }
    fn replace(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!("init never writes over a file")
    }
    fn create(&self, path: &Path, text: &str) -> std::io::Result<()> {
        let mut files = self.files.borrow_mut();
        if files.contains_key(path) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        files.insert(path.to_owned(), text.to_owned());
        Ok(())
    }
    fn list(&self, folder: &Path) -> std::io::Result<Vec<String>> {
        Ok(self
            .files
            .borrow()
            .keys()
            .filter(|path| path.parent() == Some(folder))
            .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
            .collect())
    }
    fn append(&self, _: &Path, _: &str) -> std::io::Result<()> {
        unreachable!("init writes one file")
    }
    fn has_variable(&self, _: &str) -> bool {
        false
    }
    fn locked(&self, _: &Path) -> bool {
        false
    }
    fn wait(&self, _: Duration) {}
    fn exists(&self, path: &Path) -> bool {
        self.files.borrow().contains_key(path)
    }
    fn port_in_use(&self, _: &str, _: u16) -> bool {
        false
    }
    fn now(&self) -> u64 {
        0
    }
}

fn accepted(text: &str) -> config::Config {
    let settings = config::parse(text, Path::new("/srv/shop/orcargo.yaml")).unwrap();
    for (name, environment) in settings.environments() {
        environment.verify(name).unwrap();
    }
    settings
}

/// The file with every example turned into a setting.
fn uncommented(text: &str) -> String {
    text.lines()
        .map(|line| {
            let words = line.trim_start();
            let indent = &line[..line.len() - words.len()];
            match words.strip_prefix("# ") {
                Some(rest) => format!("{indent}{rest}\n"),
                None => format!("{line}\n"),
            }
        })
        .collect()
}

#[test]
fn writes_a_file_that_orcargo_accepts_and_copies_no_value() {
    let folder = Folder::with(&["compose.yaml", ".env", ".env.example"]);
    let written = folder.run_init().unwrap();
    let text = folder.settings().unwrap();
    let settings = accepted(&text);
    assert_eq!(settings.name, "shop");
    let (name, environment) = settings.environments().next().unwrap();
    assert_eq!(name, "default");
    assert_eq!(environment.compose_file, Path::new("compose.yaml"));
    assert_eq!(environment.env_file.as_deref(), Some(Path::new(".env")));
    assert_eq!(
        environment.check.settings_example.as_deref(),
        Some(Path::new(".env.example"))
    );
    assert!(environment.update.is_none() && environment.backup.is_none());
    assert!(text.contains("## Services: app, db"), "{text}");
    assert!(text.contains("## These open a port: app"), "{text}");
    for secret in ["topsecret", "secretname", "18080"] {
        assert!(!text.contains(secret), "{text}");
        assert!(!written.text().contains(secret), "{}", written.text());
    }
}

#[test]
fn services_without_a_health_check_in_the_compose_file_are_named_with_why_one_helps() {
    let folder = Folder::with(&["compose.yaml"]);
    let written = folder.run_init().unwrap();
    let told = written.text();
    let line = told
        .lines()
        .find(|line| line.starts_with("No health check in the Compose file"))
        .unwrap_or_else(|| panic!("no line about health checks: {told}"));
    assert!(
        line.starts_with("No health check in the Compose file: app."),
        "{line}"
    );
    assert!(!line.contains("db"), "{line}");
    assert!(line.contains("`healthcheck`"), "{line}");
    assert!(line.contains("`no check`"), "{line}");
}

#[test]
fn a_disabled_health_check_counts_as_none_and_all_checked_says_nothing() {
    const DISABLED: &str = r#"{"name":"shop","services":{
        "app":{"healthcheck":{"disable":true}},
        "db":{"healthcheck":{"test":["CMD","true"]}}}}"#;
    const ALL: &str = r#"{"name":"shop","services":{
        "app":{"healthcheck":{"test":["CMD","true"]}}}}"#;
    let folder = Folder::with(&["compose.yaml"]).answering(DISABLED);
    let told = folder.run_init().unwrap().text();
    assert!(
        told.contains("No health check in the Compose file: app."),
        "{told}"
    );

    let folder = Folder::with(&["compose.yaml"]).answering(ALL);
    let told = folder.run_init().unwrap().text();
    assert!(!told.contains("health check"), "{told}");
}

#[test]
fn multiple_environments_name_which_environment_lacks_a_health_check() {
    const DEV: &str = r#"{"name":"shop","services":{"db":{}}}"#;
    const ALL: &str = r#"{"name":"shop","services":{
        "db":{"healthcheck":{"test":["CMD","true"]}}}}"#;

    let folder = Folder::with(&["compose.yaml", "compose.dev.yaml"])
        .answering_for("compose.yaml", PROJECT)
        .answering_for("compose.dev.yaml", DEV);
    let told = folder.run_init().unwrap().text();
    let lines: Vec<&str> = told
        .lines()
        .filter(|line| line.starts_with("No health check in the Compose file"))
        .collect();
    let [line] = lines.as_slice() else {
        panic!("expected one health check line: {told}");
    };
    assert!(
        line.starts_with("No health check in the Compose file: default: app; dev: db."),
        "{line}"
    );
    assert_eq!(told.matches("`healthcheck`").count(), 1, "{told}");

    let only_dev = Folder::with(&["compose.yaml", "compose.dev.yaml"])
        .answering_for("compose.yaml", ALL)
        .answering_for("compose.dev.yaml", DEV);
    let told = only_dev.run_init().unwrap().text();
    let line = told
        .lines()
        .find(|line| line.starts_with("No health check in the Compose file"))
        .unwrap_or_else(|| panic!("no line about health checks: {told}"));
    assert!(
        line.starts_with("No health check in the Compose file: dev: db."),
        "{line}"
    );
    assert!(!line.contains("default:"), "{line}");

    let none_missing = Folder::with(&["compose.yaml", "compose.dev.yaml"]).answering(ALL);
    let told = none_missing.run_init().unwrap().text();
    assert!(!told.contains("health check"), "{told}");
}

#[test]
fn the_examples_are_settings_once_the_marks_are_gone() {
    for names in [
        &["compose.yaml"][..],
        &["compose.yaml", ".env"],
        &["compose.yaml", ".env.example"],
    ] {
        let folder = Folder::with(names);
        folder.run_init().unwrap();
        let text = uncommented(&folder.settings().unwrap());
        let settings = accepted(&text);
        let (_, environment) = settings.environments().next().unwrap();
        assert!(environment.update.is_some(), "{text}");
        assert!(environment.watch.is_some(), "{text}");
        assert_eq!(environment.routes.len(), 1, "{text}");
        assert!(environment.check.min_memory.is_some(), "{text}");
    }
}

#[test]
fn every_compose_file_is_an_environment_of_its_own() {
    let folder = Folder::with(&[
        "docker-compose.yml",
        "compose.yaml",
        "compose.override.yaml",
        "compose.dev.yaml",
        "docker-compose.true.yml",
        "compose.prod.yaml",
        ".env.dev",
        "notes.yaml",
    ]);
    let mut folder = folder;
    folder.refuses = vec![("compose.prod.yaml", "service app has no image topsecret")];
    let written = folder.run_init().unwrap();
    let settings = accepted(&folder.settings().unwrap());
    let names: Vec<_> = settings
        .environments()
        .map(|(name, e)| (name, e.compose_file.clone(), e.env_file.clone()))
        .collect();
    assert_eq!(
        names,
        [
            ("default", "compose.yaml".into(), None),
            ("dev", "compose.dev.yaml".into(), Some(".env.dev".into())),
            ("true", "docker-compose.true.yml".into(), None),
        ]
    );
    let told = written.text();
    assert!(
        told.contains("left out docker-compose.yml: compose.yaml"),
        "{told}"
    );
    assert!(
        told.contains("left out compose.prod.yaml: service app"),
        "{told}"
    );
    assert!(told.contains("--env <name>"), "{told}");
    let commands = folder.commands.borrow().join("\n");
    assert!(
        commands.contains("-f /srv/shop/compose.override.yaml"),
        "{commands}"
    );
    assert!(
        commands.contains("--env-file /srv/shop/.env.dev"),
        "{commands}"
    );
}

#[test]
fn a_named_compose_file_is_the_only_environment() {
    let folder = Folder::with(&["stack.yml", "compose.yaml", "compose.dev.yaml", ".env"]);
    let written = init::run_with_file(Path::new(FOLDER), Some("stack.yml"), &folder).unwrap();
    let settings = accepted(&folder.settings().unwrap());
    let mut environments = settings.environments();
    let (name, environment) = environments.next().unwrap();
    assert_eq!(name, "default");
    assert_eq!(environment.compose_file, Path::new("stack.yml"));
    assert_eq!(environment.env_file.as_deref(), Some(Path::new(".env")));
    assert!(environments.next().is_none());
    assert!(written.left_out.is_empty(), "{}", written.text());
    let commands = folder.commands.borrow();
    assert_eq!(commands.len(), 1);
    assert!(commands[0].contains("-f /srv/shop/stack.yml "));
}

#[test]
fn an_unused_env_file_for_the_compose_file_name_is_told() {
    let dev = Folder::with(&["compose.dev.yaml", ".env", ".env.dev"]);
    let written = init::run_with_file(Path::new(FOLDER), Some("compose.dev.yaml"), &dev).unwrap();
    let settings = accepted(&dev.settings().unwrap());
    let (_, environment) = settings.environments().next().unwrap();
    assert_eq!(environment.env_file.as_deref(), Some(Path::new(".env")));
    let told = written.text();
    assert!(told.contains(".env.dev is not used"), "{told}");
    assert!(told.contains(".env was taken"), "{told}");
    for secret in ["topsecret", "secretname", "18080"] {
        assert!(!told.contains(secret), "{told}");
    }

    let prod_only = Folder::with(&["production.yml", ".env.production"]);
    let written =
        init::run_with_file(Path::new(FOLDER), Some("production.yml"), &prod_only).unwrap();
    let settings = accepted(&prod_only.settings().unwrap());
    let (_, environment) = settings.environments().next().unwrap();
    assert!(environment.env_file.is_none());
    let told = written.text();
    assert!(told.contains(".env.production is not used"), "{told}");
    assert!(told.contains("no env file was taken"), "{told}");
    for secret in ["topsecret", "secretname", "18080"] {
        assert!(!told.contains(secret), "{told}");
    }

    let prod_with_env = Folder::with(&["production.yml", ".env", ".env.production"]);
    let written =
        init::run_with_file(Path::new(FOLDER), Some("production.yml"), &prod_with_env).unwrap();
    let settings = accepted(&prod_with_env.settings().unwrap());
    let (_, environment) = settings.environments().next().unwrap();
    assert_eq!(environment.env_file.as_deref(), Some(Path::new(".env")));
    let told = written.text();
    assert!(told.contains(".env.production is not used"), "{told}");
    assert!(told.contains(".env was taken"), "{told}");

    let prod_with_example = Folder::with(&["production.yml", ".env.example", ".env.production"]);
    let written = init::run_with_file(
        Path::new(FOLDER),
        Some("production.yml"),
        &prod_with_example,
    )
    .unwrap();
    let settings = accepted(&prod_with_example.settings().unwrap());
    let (_, environment) = settings.environments().next().unwrap();
    assert_eq!(environment.env_file.as_deref(), Some(Path::new(".env")));
    let told = written.text();
    assert!(told.contains(".env.production is not used"), "{told}");
    assert!(told.contains("no env file was taken"), "{told}");
}

#[test]
fn used_or_example_env_files_are_not_reported_as_unused() {
    let dev = Folder::with(&["compose.dev.yaml", ".env.dev"]);
    let told = dev.run_init().unwrap().text();
    assert!(!told.contains("not used"), "{told}");

    for (compose, example) in [
        ("example.yml", ".env.example"),
        ("sample.yaml", ".env.sample"),
    ] {
        let folder = Folder::with(&[compose, example]);
        let told = init::run_with_file(Path::new(FOLDER), Some(compose), &folder)
            .unwrap()
            .text();
        assert!(!told.contains("not used"), "{told}");
    }

    let standard = Folder::with(&["compose.yaml", ".env.dev"]);
    let told = init::run_with_file(Path::new(FOLDER), Some("compose.yaml"), &standard)
        .unwrap()
        .text();
    assert!(!told.contains("not used"), "{told}");
}

#[test]
fn a_missing_named_file_does_not_fall_back_to_a_standard_one() {
    let folder = Folder::with(&["compose.yaml"]);
    let error = init::run_with_file(Path::new(FOLDER), Some("stack.yml"), &folder).unwrap_err();
    assert!(error.to_string().contains("stack.yml"), "{error}");
    assert!(folder.commands.borrow().is_empty());
    assert!(folder.settings().is_none());
}

#[test]
fn a_path_in_place_of_a_file_name_is_refused_with_what_to_give() {
    let folder = Folder::with(&["compose.yaml"]);
    let error =
        init::run_with_file(Path::new(FOLDER), Some("./compose.yaml"), &folder).unwrap_err();
    assert!(
        error.to_string().contains("only the name of a file"),
        "{error}"
    );
    assert!(folder.settings().is_none());
}

#[test]
fn an_env_file_that_is_not_there_yet_is_named_and_said() {
    let folder = Folder::with(&["compose.yaml", ".env.sample"]);
    let written = folder.run_init().unwrap();
    assert!(
        written.text().contains("not there yet"),
        "{}",
        written.text()
    );
    assert!(!folder.commands.borrow()[0].contains("--env-file"));
    accepted(&folder.settings().unwrap());
}

#[test]
fn a_settings_file_is_never_written_over() {
    for existing in ["orcargo.yaml", "deployment/orcargo.yaml"] {
        let folder = Folder::with(&["compose.yaml", existing]);
        let error = folder.run_init().unwrap_err();
        assert!(matches!(error, InitError::Exists(_)), "{error}");
        assert_eq!(folder.read(&Path::new(FOLDER).join(existing)).unwrap(), "");
        assert!(folder.commands.borrow().is_empty());
    }
}

#[test]
fn nothing_is_written_without_an_answer_and_no_value_is_shown() {
    let none = Folder::with(&["notes.yaml", "compose.override.yaml"]);
    let error = none.run_init().unwrap_err();
    assert!(matches!(error, InitError::NoComposeFile(_)), "{error}");

    let mut refused = Folder::with(&["compose.yaml", ".env"]);
    refused.refuses = vec![("compose.yaml", "invalid port topsecret")];
    let error = refused.run_init().unwrap_err().to_string();
    assert!(
        error.contains("compose.yaml: invalid port [hidden]"),
        "{error}"
    );
    assert!(refused.settings().is_none());
}
