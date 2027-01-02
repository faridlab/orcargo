//! `config` and the schema for editors: the settings file alone, without Docker.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a panic here is the failure report"
)]

use std::collections::BTreeSet;
use std::path::Path;

use orcargo::config::{self, Config};
use orcargo::report::{Outcome, Report};
use orcargo::review;
use serde_json::{json, Value};

const PATH: &str = "/srv/shop/orcargo.yaml";

fn look(text: &str, asked: Option<&str>) -> Report {
    review::run(Path::new(PATH), text, asked).unwrap()
}

fn details(report: &Report) -> Vec<(&str, Outcome, &str)> {
    report
        .findings
        .iter()
        .map(|f| (f.label.as_str(), f.outcome, f.detail.as_str()))
        .collect()
}

#[test]
fn every_environment_is_looked_at_without_its_files() {
    let text = "
version: 1
name: shop
environments:
  dev: {compose_file: not-there.yaml, env_file: not-there.env}
  production: {compose_file: c.yaml, update: {before_migrate: [], after_migrate: []}}
  staging: {compose_file: c.yaml, server: {folder: shop}}
";
    let report = look(text, None);
    assert_eq!(report.outcome, Outcome::Fail);
    let found = details(&report);
    assert_eq!(found[1], ("dev", Outcome::Ok, "valid"));
    assert_eq!((found[2].0, found[2].1), ("production", Outcome::Fail));
    assert!(found[2].2.contains("version_setting"), "{found:?}");
    assert!(found[3].2.contains("full path"), "{found:?}");
    assert_eq!(look(text, Some("dev")).outcome, Outcome::Ok);
    let error = review::run(Path::new(PATH), text, Some("uat")).unwrap_err();
    assert!(error.to_string().contains("dev, production, staging"));
}

#[test]
fn a_mistake_is_named_with_its_place() {
    for (text, words) in [
        (
            "version: 1\nname: shop\nenvironments:\n  dev: {compose_fil: c.yaml}\n",
            ["unknown field `compose_fil`", "line 4"],
        ),
        (
            "version: 1\nname: shop\nenvironments:\n  dev:\n    compose_file: c.yaml\n    check: {min_memory: 4XB}\n",
            ["is not a valid size", "line 6"],
        ),
        ("version: 1\nname: [\n", ["orcargo.yaml is not valid", "line 2"]),
        ("", ["is not valid", "line 1"]),
        ("version: 2\nname: a\nenvironments: {}\n", ["says version 2", "reads version 1"]),
        ("version: 1\nname: a\nenvironments: {}\n", ["no environment", PATH]),
    ] {
        let report = look(text, None);
        assert_eq!(report.outcome, Outcome::Fail, "{text}");
        let detail = &report.findings[0].detail;
        for word in words {
            assert!(detail.contains(word), "{word}: {detail}");
        }
        assert!(!detail.contains('\n'), "{detail}");
    }
}

#[test]
fn the_answer_for_programs_has_the_form_of_the_other_commands() {
    let report = look(
        "version: 1\nname: shop\nenvironments:\n  dev: {compose_file: c}\n",
        None,
    );
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["format"], 1);
    assert_eq!(json["command"], "config");
    assert_eq!(json["name"], "shop");
    assert_eq!(json["outcome"], "ok");
    assert!(report.text().starts_with("shop\n\n"), "{}", report.text());
}

/// Every setting there is. The tests below fail when the schema or the types know another one.
fn everything() -> Value {
    json!({
        "version": 1,
        "name": "shop",
        "environments": {"production": {
            "compose_file": "compose.yaml",
            "env_file": ".env",
            "finishes": ["migrate"],
            "check": {"settings_example": ".env.example", "min_free_disk": "10GB",
                      "min_memory": "4GB", "commands": ["./check.sh"]},
            "health": {"url": "https://shop.example.com/up", "command": "./ok.sh", "required": true, "wait": "2m",
                       "certificate": {"address_setting": "APP_URL"}},
            "backup": {"max_age": "26h", "last_backup_command": "./last.sh", "command": "./backup.sh", "schedule": ["02:30"],
                       "list_command": "./list.sh", "restore": ["./restore.sh"],
                       "drill": {"services": ["db"], "steps": ["./restore.sh"]},
                       "copy": {"env_file": "copy.env", "folder": "backups"}},
            "version_setting": "IMAGE",
            "confirm": true,
            "update": {"before_migrate": ["a"], "migrate": ["b"], "after_migrate": ["c"]},
            "rollback": {"restore_database": ["d"], "start": ["e"], "automatic": true},
            "watch": {"every": "1m", "changes": true, "telegram": {"token_setting": "T", "chat_setting": "C"},
                      "webhook": {"url_setting": "HOOK", "secret_setting": "SIGN"},
                      "email": {"server_setting": "SMTP", "user_setting": "USER", "password_setting": "PASS",
                                "from_setting": "FROM", "to_setting": "TO"},
                      "logs": {"services": ["app"], "include_excerpt": false,
                               "webhook": {"url_setting": "WEBHOOK_URL", "token_setting": "WEBHOOK_TOKEN"}}},
            "install": ["f"],
            "server": {"address": "shop", "folder": "/srv/shop", "tag_prefix": "v"},
            "routes": [{"name": "shop.localhost", "service": "web", "port": 8080}],
            "release": {"versions": ["*.*.*"]}
        }}
    })
}

fn schema() -> Value {
    serde_json::from_str(config::SCHEMA).unwrap()
}

fn resolve<'a>(all: &'a Value, node: &'a Value) -> &'a Value {
    match node["$ref"].as_str() {
        Some(name) => &all["definitions"][name.rsplit('/').next().unwrap()],
        None => node,
    }
}

/// Every object of the schema with named settings: where it is in the example, and its schema.
fn objects<'a>(all: &'a Value, node: &'a Value, at: &str, found: &mut Vec<(String, &'a Value)>) {
    let node = resolve(all, node);
    if let Some(properties) = node["properties"].as_object() {
        found.push((at.to_owned(), node));
        for (name, child) in properties {
            objects(all, child, &format!("{at}/{name}"), found);
        }
    } else if node["additionalProperties"].is_object() {
        let child = &node["additionalProperties"];
        objects(all, child, &format!("{at}/production"), found);
    } else if node["items"].is_object() {
        objects(all, &node["items"], &format!("{at}/0"), found);
    }
}

fn accepted(value: Value) -> Result<Config, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

#[test]
fn the_schema_and_the_types_know_the_same_settings() {
    let schema = schema();
    let mut found = Vec::new();
    objects(&schema, &schema, "", &mut found);
    assert_eq!(found.len(), 19);
    for (at, node) in found {
        let named: BTreeSet<&str> = node["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let required: BTreeSet<&str> = node["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(node["additionalProperties"], false, "{at}");

        // The types refuse an unknown setting, and say which ones they know.
        let mut odd = everything();
        odd.pointer_mut(&at).unwrap()["not_a_setting"] = json!(1);
        let error = accepted(odd).unwrap_err();
        let (_, expected) = error.split_once("expected").unwrap();
        let known: BTreeSet<&str> = expected.split('`').skip(1).step_by(2).collect();
        assert_eq!(known, named, "{at}: {error}");

        for name in named {
            let mut less = everything();
            let object = less.pointer_mut(&at).unwrap().as_object_mut().unwrap();
            assert!(
                object.remove(name).is_some(),
                "the example lacks {at}/{name}"
            );
            assert_eq!(
                accepted(less).is_err(),
                required.contains(name),
                "{at}/{name}"
            );

            let kind = &resolve(&schema, &node["properties"][name])["type"];
            let mut wrong = everything();
            wrong.pointer_mut(&at).unwrap()[name] = if kind == "boolean" {
                json!("text")
            } else {
                json!(true)
            };
            assert!(accepted(wrong).is_err(), "{at}/{name} is not a {kind}");
        }
    }
}

#[test]
fn what_the_schema_asks_between_settings_orcargo_asks_too() {
    assert_eq!(look(&everything().to_string(), None).outcome, Outcome::Ok);
    let schema = schema();
    let environment = &schema["definitions"]["environment"];
    let mut rules: Vec<(&str, &Value)> = environment["dependencies"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, needs)| (name.as_str(), needs))
        .collect();
    rules.push(("install", &environment["then"]["required"]));
    for (setting, needs) in rules {
        for needed in needs.as_array().unwrap() {
            let mut text = everything();
            let object = text["environments"]["production"].as_object_mut().unwrap();
            // Only the setting under test may ask for the other one.
            for other in ["update", "watch", "install"] {
                if other != setting {
                    object.remove(other);
                }
            }
            object.remove(needed.as_str().unwrap());
            let report = look(&text.to_string(), None);
            assert_eq!(report.outcome, Outcome::Fail, "{setting} without {needed}");
        }
    }
}

#[test]
fn the_guide_names_every_setting() {
    fn names(schema: &Value, found: &mut BTreeSet<String>) {
        if let Some(settings) = schema["properties"].as_object() {
            found.extend(settings.keys().cloned());
        }
        let inside = schema["definitions"].as_object();
        inside
            .into_iter()
            .flat_map(|all| all.values())
            .for_each(|one| names(one, found));
    }
    let mut found = BTreeSet::new();
    names(&serde_json::from_str(config::SCHEMA).unwrap(), &mut found);
    let guide = include_str!("../docs/guide/settings.md");
    let (_, table) = guide.split_once("## Every setting").unwrap();
    let known: BTreeSet<&str> = table
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .collect();
    let missing: Vec<&String> = found
        .iter()
        .filter(|name| !known.contains(name.as_str()))
        .collect();
    assert!(found.len() > 25 && missing.is_empty(), "{missing:?}");
}

#[test]
fn steps_that_put_a_backup_back_need_a_list_and_a_version() {
    let problem = |backup: &str, more: &str| {
        let text = format!(
            "version: 1\nname: shop\nenvironments:\n  dev:\n    compose_file: c\n{more}    backup: {{max_age: 1d, last_backup_command: x, restore: [y]{backup}}}\n"
        );
        let config = config::parse(&text, "orcargo.yaml".as_ref()).unwrap();
        let (name, settings) = config.environments().next().unwrap();
        settings.verify(name).err().map(|error| error.to_string())
    };
    let version = "    env_file: .env\n    version_setting: V\n";
    let list = ", list_command: z";
    assert!(problem("", version)
        .unwrap()
        .contains("`backup.list_command` is missing"));
    assert!(problem(list, "")
        .unwrap()
        .contains("`version_setting` or `env_file` is missing"));
    assert_eq!(problem(list, version), None);
}

#[test]
fn copies_take_a_folder_of_backups_and_never_their_own_passphrase() {
    let problem = |env_file: &str, folder: &str| {
        let text = format!(
            "version: 1\nname: shop\nenvironments:\n  dev:\n    compose_file: c\n    backup: {{max_age: 1d, last_backup_command: x, copy: {{env_file: '{env_file}', folder: '{folder}'}}}}\n"
        );
        let config = config::parse(&text, "orcargo.yaml".as_ref()).unwrap();
        let (name, settings) = config.environments().next().unwrap();
        settings.verify(name).err().map(|error| error.to_string())
    };
    for folder in ["", ".", "./", "/"] {
        assert!(problem("copy.env", folder)
            .unwrap()
            .contains("`backup.copy.folder`"));
    }
    assert!(problem("", "backups")
        .unwrap()
        .contains("`backup.copy.env_file` must"));
    assert!(problem("backups/copy.env", "backups")
        .unwrap()
        .contains("would go into the copies"));
    assert_eq!(problem("copy.env", "backups"), None);
    assert_eq!(problem("/etc/copy.env", "/srv/backups"), None);
}

#[test]
fn a_drill_needs_a_list_a_service_and_a_step() {
    let problem = |list: &str, services: &str, steps: &str| {
        let text = format!(
            "version: 1\nname: shop\nenvironments:\n  dev:\n    compose_file: c\n    backup: {{max_age: 1d, last_backup_command: x{list}, drill: {{services: [{services}], steps: [{steps}]}}}}\n"
        );
        let config = config::parse(&text, "orcargo.yaml".as_ref()).unwrap();
        let (name, settings) = config.environments().next().unwrap();
        settings.verify(name).err().map(|error| error.to_string())
    };
    let list = ", list_command: z";
    let says = |problem: Option<String>, word: &str| assert!(problem.unwrap().contains(word));
    says(problem("", "db", "y"), "`backup.list_command` is missing");
    says(problem(list, "", "y"), "`backup.drill.services`");
    says(problem(list, "db", ""), "`backup.drill.steps`");
    assert_eq!(problem(list, "db", "y"), None);
}

#[test]
fn going_back_by_itself_with_a_restore_needs_a_backup_that_is_known_to_be_new() {
    let text = |more: &str| {
        format!("version: 1\nname: shop\nenvironments:\n  dev:\n    compose_file: c.yaml\n    rollback: {{automatic: true{more}}}\n")
    };
    assert_eq!(look(&text(""), None).outcome, Outcome::Ok);
    let report = look(&text(", restore_database: [restore]"), None);
    assert_eq!(report.outcome, Outcome::Fail);
    let found = details(&report);
    assert!(
        found
            .iter()
            .any(|one| one.2.contains("`backup` is missing")),
        "{found:?}"
    );
    let with = text(", restore_database: [restore]")
        + "    backup: {max_age: 1d, last_backup_command: last}\n";
    assert_eq!(look(&with, None).outcome, Outcome::Ok);
}
