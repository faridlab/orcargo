//! The commands as the page shows them, in `webapp/src/orcargo/panel/commands.json`. The tests here make that file
//! from the definitions of the command line, so a command or an option cannot be forgotten.

#![allow(
    clippy::indexing_slicing,
    reason = "an absent field of a JSON value is null, and a panic here is the failure report"
)]

use std::path::Path;

use clap::{ArgAction, Command};
use serde_json::{json, Value};

const FILE: &str = "webapp/src/orcargo/panel/commands.json";
/// Set to write the file anew instead of comparing it.
const WRITE: &str = "ORCARGO_WRITE_COMMANDS";

/// What the command line does not know about its commands.
struct Entry {
    name: &'static str,
    /// The group on the page.
    group: &'static str,
    /// Where it is run: in the `project` on a computer, on the machine of the `stack`, or of the `panel`.
    place: &'static str,
    /// Whether it can change anything.
    changes: bool,
    /// Ways to run it, each with what it is for, or nothing for the help of the command itself. Without any, the
    /// words that it needs make one.
    examples: &'static [(&'static str, &'static str)],
}

const ENTRIES: &[Entry] = &[
    Entry { name: "", group: "manage", place: "project", changes: true, examples: &[("", "Open the panel of this project, and set it up the first time"),] },
    Entry { name: "status", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "check", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "logs", group: "inspect", place: "stack", changes: false, examples: &[("logs -e <environment>", ""),("logs --since update -e <environment>", "What the services wrote since the last update began"),("logs --find <words> --around 5 -e <environment>", "Lines with these words, and five lines before and after each"),("logs --server --follow -e <environment>", "From your computer: follow the logs on the server"),] },
    Entry { name: "history", group: "inspect", place: "stack", changes: false, examples: &[("history -e <environment>", ""),("history --server -e <environment>", "From your computer: the history of the server with the deployments from here, and the ways to recover"),] },
    Entry { name: "disk", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "config", group: "inspect", place: "project", changes: false, examples: &[] },
    Entry { name: "export", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "plan", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "watch", group: "inspect", place: "stack", changes: true, examples: &[("watch -e <environment>", ""),("watch --once -e <environment>", "Look one time and tell the chat what changed"),] },
    Entry { name: "deploy", group: "release", place: "project", changes: true, examples: &[("deploy <version> -e <environment>", ""),("deploy <version> --review -e <environment>", "Only show what this deployment would bring; nothing is sent"),("deploy --follow -e <environment>", "Read the output of the last deployment on the server"),("deploy <version> --version-only -e <environment>", "With a key from orcargo deploy-key: change the version, and send no file"),] },
    Entry { name: "deploy-key", group: "release", place: "stack", changes: false, examples: &[] },
    Entry { name: "create", group: "release", place: "panel", changes: true, examples: &[("create <name> <folder>", "An app of the panel from the Dockerfile in this folder"),("create <name> --git <address>", "From a Git server, with a key of its own or --token")] },
    Entry { name: "build", group: "release", place: "panel", changes: true, examples: &[("build <app> <folder>", "Then start it with orcargo update"),("build <app>", "The newest commit, for an app from a Git server")] },
    Entry { name: "follow", group: "release", place: "panel", changes: true, examples: &[("follow <app>", "Do new commits go live by themselves"),("follow <app> on", "Build and start each new commit, also after going back to an earlier version"),("follow <app> off", "Only a person starts a new version")] },
    Entry { name: "webhook", group: "release", place: "panel", changes: true, examples: &[("webhook <app>", "Its address, and what is missing"),("webhook <app> on", "Make an address and a secret for the Git server"),("webhook <app> on --token", "Take the signing token that GitLab made"),("webhook <app> off", "Take the address and the secret away")] },
    Entry { name: "install", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "update", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "versions", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "rollback", group: "release", place: "stack", changes: true, examples: &[("rollback -e <environment>", ""),("rollback --to <version> -e <environment>", "For an app from code or an image: one of the versions of orcargo versions")] },
    Entry { name: "hold", group: "release", place: "stack", changes: true, examples: &[("hold -e <environment>", "Are releases held, since when and why"),("hold \"<why>\" -e <environment>", "Let no release change the stack from now on"),("hold --end -e <environment>", "Let releases change the stack again"),("hold --server \"<why>\" -e <environment>", "From your computer: hold the releases of the server"),] },
    Entry { name: "backups", group: "inspect", place: "stack", changes: false, examples: &[("backups -e <environment>", ""),] },
    Entry { name: "copies init", group: "manage", place: "stack", changes: true, examples: &[("copies init -e <environment>", ""),("copies init --env-file <file>", "For a catalogue app, in its folder")] },
    Entry { name: "copies send", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "copies list", group: "inspect", place: "stack", changes: false, examples: &[] },
    Entry { name: "copies fetch", group: "release", place: "stack", changes: true, examples: &[("copies fetch -e <environment>", "The backups of the newest copy"),("copies fetch <copy> -e <environment>", "The backups of the copy you name")] },
    Entry { name: "restore", group: "release", place: "stack", changes: true, examples: &[("restore <backup> -e <environment>", ""),] },
    Entry { name: "backup", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "restore-drill", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "preview verify", group: "release", place: "stack", changes: false, examples: &[] },
    Entry { name: "preview start", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "preview close", group: "release", place: "stack", changes: true, examples: &[] },
    Entry { name: "setup", group: "manage", place: "project", changes: true, examples: &[] },
    Entry { name: "init", group: "manage", place: "project", changes: true, examples: &[] },
    Entry { name: "web", group: "manage", place: "stack", changes: true, examples: &[] },
    Entry { name: "tunnel", group: "manage", place: "project", changes: false, examples: &[] },
    Entry { name: "stacks", group: "manage", place: "panel", changes: false, examples: &[] },
    Entry { name: "stacks add", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "stacks compose", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "stacks remove", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "serve", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "service install", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "service status", group: "manage", place: "panel", changes: false, examples: &[] },
    Entry { name: "service remove", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "setup-link", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "reset-password", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "panel backup", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "panel restore", group: "manage", place: "panel", changes: true, examples: &[("panel restore <file>", ""),("panel restore <file> --check", "Only look whether the backup opens and is whole")] },
    Entry { name: "panel copies init", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "panel copies send", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "panel copies list", group: "manage", place: "panel", changes: false, examples: &[] },
    Entry { name: "panel copies fetch", group: "manage", place: "panel", changes: true, examples: &[("panel copies fetch <folder>", "The newest backup of the panel"),("panel copies fetch <folder> --env-file <file>", "On a new machine, where no panel is yet")] },
    Entry { name: "panel copies stop", group: "manage", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway install", group: "names", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway status", group: "names", place: "panel", changes: false, examples: &[] },
    Entry { name: "gateway add", group: "names", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway remove-address", group: "names", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway give", group: "names", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway leave", group: "names", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway apply", group: "names", place: "panel", changes: true, examples: &[] },
    Entry { name: "gateway remove", group: "names", place: "panel", changes: true, examples: &[] },
];

/// Every command that can be run by itself, with its full name.
fn runnable(command: &Command, name: &str, all: &mut Vec<(String, Command)>) {
    for sub in command.get_subcommands() {
        if sub.is_hide_set() || sub.get_name() == "help" {
            continue;
        }
        let name = format!("{name} {}", sub.get_name()).trim().to_owned();
        if !sub.is_subcommand_required_set() {
            all.push((name.clone(), sub.clone()));
        }
        runnable(sub, &name, all);
    }
}

fn said(text: Option<&clap::builder::StyledStr>) -> String {
    text.map(ToString::to_string).unwrap_or_default()
}

fn entry(name: &str) -> &'static Entry {
    ENTRIES.iter().find(|one| one.name == name).unwrap_or_else(|| {
        panic!("say in ENTRIES of src/command_list.rs where `orcargo {name}` is run, and whether it changes anything")
    })
}

/// A command as the page shows it, with its ways to run it.
fn described(name: &str, command: &Command) -> Value {
    let entry = entry(name);
    let about = said(command.get_about());
    // The page says for every command whether it changes anything.
    let about = about
        .trim_end_matches(" Changes nothing")
        .trim_end_matches('.');
    let mut run = name.to_owned();
    let mut environment = "";
    let mut options = Vec::new();
    let arguments = command.get_arguments().filter(|argument| {
        !argument.is_hide_set()
            && !matches!(
                argument.get_action(),
                ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong | ArgAction::Version
            )
    });
    for argument in arguments {
        let value = argument
            .get_value_names()
            .and_then(|names| names.first())
            .map(|name| name.to_lowercase().replace('_', "-"))
            .unwrap_or_default();
        let written = match argument.get_long() {
            None => format!("<{value}>"),
            Some(long) if matches!(argument.get_action(), ArgAction::SetTrue) => {
                format!("--{long}")
            }
            Some(long) => format!("--{long} <{value}>"),
        };
        if argument.get_id() == "env" {
            environment = " -e <environment>";
        } else if argument.is_required_set() {
            run = format!("{run} {written}");
        }
        options.push(json!({ "name": written, "about": said(argument.get_help()) }));
    }
    let mut examples: Vec<_> = entry
        .examples
        .iter()
        .map(|(run, purpose)| {
            let purpose = if purpose.is_empty() { about } else { *purpose };
            json!({ "run": run, "about": purpose })
        })
        .collect();
    if examples.is_empty() {
        examples.push(json!({ "run": run + environment, "about": about }));
    }
    json!({
        "name": name,
        "group": entry.group,
        "place": entry.place,
        "changes": entry.changes,
        "examples": examples,
        "options": options,
    })
}

/// The words of an example, with something in each gap that such a value can be.
fn filled(run: &str) -> Vec<String> {
    std::iter::once("orcargo")
        .chain(run.split_whitespace())
        .map(|word| match word {
            "<version>" => "1.0.0".to_owned(),
            "<number>" | "<port>" | "<local-port>" => "8080".to_owned(),
            "<image>" => format!("example.com/shop@sha256:{}", "0".repeat(64)),
            "<name>" => "app.localhost".to_owned(),
            "<address>" => "git@git.example.com:team/app.git".to_owned(),
            "<repository>" => "someone/shop".to_owned(),
            word => word.trim_matches(['<', '>']).to_owned(),
        })
        .collect()
}

#[test]
fn the_page_shows_every_command_as_the_command_line_has_it() {
    let mut command = crate::command_line(None);
    command.build();
    let mut all = Vec::new();
    runnable(&command, "", &mut all);
    // Without any word it opens the panel. The options in front belong to the program.
    all.push((String::new(), Command::new("orcargo")));
    let names: Vec<_> = all.iter().map(|(name, _)| entry(name).name).collect();
    for entry in ENTRIES {
        assert!(
            names.contains(&entry.name),
            "`{}` is no command",
            entry.name
        );
    }
    // The page keeps the order of the entries, which has what belongs together side by side.
    let list: Vec<_> = ENTRIES
        .iter()
        .flat_map(|entry| all.iter().filter(|(name, _)| name == entry.name))
        .map(|(name, command)| described(name, command))
        .collect();
    for run in list
        .iter()
        .filter_map(|one| one["examples"].as_array())
        .flatten()
        .filter_map(|example| example["run"].as_str())
    {
        let read = crate::command_line(None).try_get_matches_from(filled(run));
        assert!(
            read.is_ok(),
            "`orcargo {run}` cannot be run: {:?}",
            read.err()
        );
    }
    let text = serde_json::to_string_pretty(&list).unwrap_or_default() + "\n";
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(FILE);
    if std::env::var_os(WRITE).is_some() {
        std::fs::write(&file, &text).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
    }
    let there = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(
        there == text,
        "{FILE} is not what the command line says; run `{WRITE}=1 cargo test command_list`, then scripts/page.sh"
    );
}

#[test]
fn the_readme_names_every_command() {
    let readme = include_str!("../README.md");
    let command = crate::command_line(None);
    for sub in command.get_subcommands().filter(|sub| !sub.is_hide_set()) {
        let name = sub.get_name();
        assert!(
            readme.contains(&format!("`orcargo {name}")) || readme.contains(&format!("`{name}`")),
            "README.md does not name `orcargo {name}`"
        );
    }
}
