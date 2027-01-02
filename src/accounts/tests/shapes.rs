//! `docs/api.md` is true: every request it shows is taken, and every answer has the shape it shows.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use super::{Member, World, OTHER, PASSWORD};
use crate::asker::Role::{Operator, Viewer};
use crate::http::ADDRESSES;

const DOC: &str = include_str!("../../../docs/api.md");

#[derive(Default)]
struct Shown {
    requests: Vec<Map<String, Value>>,
    answers: Vec<Value>,
}

/// What the page says about one address, such as `GET me`.
fn shown(address: &str) -> Shown {
    let heading = format!("### `{address}`\n");
    let (_, rest) = DOC
        .split_once(&heading)
        .unwrap_or_else(|| panic!("docs/api.md does not show {address}"));
    let section = rest.split("\n## ").next().unwrap();
    let section = section.split("\n### ").next().unwrap();
    let mut shown = Shown::default();
    for block in section.split("```json ").skip(1) {
        let (kind, rest) = block.split_once('\n').unwrap();
        let (text, _) = rest.split_once("```").unwrap();
        let value: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{address}: {e}"));
        match kind {
            "request" => shown.requests.push(value.as_object().unwrap().clone()),
            "answer" => shown.answers.push(value),
            other => panic!("{address}: {other}"),
        }
    }
    shown
}

/// Whether two values have the same shape: the same kinds and the same fields. Each element of a
/// list is like one that is shown, and each shown one is like one that came.
fn fits(shown: &Value, came: &Value) -> bool {
    match (shown, came) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| fits(value, other)))
        }
        (Value::Array(a), Value::Array(b)) => {
            b.iter().all(|came| a.iter().any(|shown| fits(shown, came)))
                && a.iter().all(|shown| b.iter().any(|came| fits(shown, came)))
        }
        (Value::Null, Value::Null)
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Number(_), Value::Number(_))
        | (Value::String(_), Value::String(_)) => true,
        _ => false,
    }
}

struct Page {
    world: World,
    seen: BTreeSet<String>,
}

impl Page {
    /// Sends the request that the page shows, with these values, and checks the answer.
    fn ask(&mut self, address: &str, path: &str, who: Option<&str>, values: &Value) -> Value {
        let shown = shown(address);
        let body = if values.is_null() {
            assert!(shown.requests.is_empty(), "{address} shows a request");
            String::new()
        } else {
            let fields = |map: &Map<String, Value>| map.keys().cloned().collect::<BTreeSet<_>>();
            let sent = fields(values.as_object().unwrap());
            assert!(
                shown.requests.iter().any(|one| fields(one) == sent),
                "{address}: the page shows other fields than {sent:?}"
            );
            values.to_string()
        };
        let method = address.split(' ').next().unwrap();
        let reply = self.world.send(method, path, who, &body);
        assert_eq!(reply.status, 200, "{address}: {}", reply.body);
        let answer = reply.json();
        assert!(
            shown.answers.iter().any(|one| fits(one, &answer)),
            "{address}: the page does not show the shape of {answer}"
        );
        self.seen.insert(address.to_owned());
        answer
    }

    fn of(&mut self, address: &str, path: &str, who: &Member, values: &Value) -> Value {
        self.ask(address, path, Some(&who.token), values)
    }

    fn member(&self, answer: &Value) -> Member {
        self.world.member(answer["token"].as_str().unwrap())
    }

    /// The first owner, invitations, and what is done about people.
    fn people(&mut self) -> Member {
        let null = Value::Null;
        self.ask("GET hello", "hello", None, &null);
        let link = self.world.accounts.first_link(None).unwrap().unwrap();
        let (_, code) = link.expose().split_once("#setup=").unwrap();
        self.ask(
            "POST link/look",
            "link/look",
            None,
            &json!({ "code": code }),
        );
        let body = json!({ "code": code, "name": "ann", "password": PASSWORD });
        let answer = self.ask("POST setup", "setup", None, &body);
        let ann = self.member(&answer);

        let invite = json!({ "name": "vic", "role": "viewer" });
        let invited = self.of("POST people", "people", &ann, &invite);
        let code = json!({ "code": invited["code"] });
        self.ask("POST link/look", "link/look", None, &code);
        let body = json!({ "code": invited["code"], "password": PASSWORD });
        let answer = self.ask("POST link", "link", None, &body);
        let vic = self.member(&answer);
        let waiting = json!({ "name": "new.one", "role": "viewer" });
        self.of("POST people", "people", &ann, &waiting);
        self.of("GET people", "people", &ann, &null);
        let path = format!("people/{}", vic.id);
        let role = json!({ "role": "operator" });
        self.of("PATCH people/<id>", &path, &ann, &role);
        let link = format!("{path}/link");
        self.of("POST people/<id>/link", &link, &ann, &null);
        let out = format!("{path}/shut-out");
        self.of("POST people/<id>/shut-out", &out, &ann, &null);
        self.of("DELETE people/<id>", &path, &ann, &null);
        ann
    }

    /// Keys, and what happened.
    fn keys_and_activity(&mut self, ann: &Member) {
        let body = json!({ "name": "ci", "role": "viewer", "days": 30 });
        self.of("POST keys", "keys", ann, &body);
        let body = json!({ "old": PASSWORD, "new": OTHER, "code": null });
        self.of("POST me/password", "me/password", ann, &body);
        let (used, number) = self.world.key(ann, Operator);
        let act = json!({ "do": "start_all" }).to_string();
        self.world.send("POST", "stacks/0/act", Some(&used), &act);
        std::fs::write(
            self.world.folder.0.join(".orcargo/dev/history.jsonl"),
            concat!(
                r#"{"event":"started","time":100,"kind":"update","from":"1.0","to":"1.1","first":100,"before":null}"#,
                "\n",
                r#"{"event":"finished","time":101,"ending":"failed","message":"no"}"#,
                "\n"
            ),
        )
        .unwrap();
        self.of("GET keys", "keys", ann, &Value::Null);
        self.of("GET activity", "activity", ann, &Value::Null);
        let path = format!("keys/{number}");
        self.of("DELETE keys/<id>", &path, ann, &Value::Null);
    }

    /// The account of the one who is signed in, with and without an authenticator app.
    fn own_account(&mut self, ann: &Member) {
        let null = Value::Null;
        self.of("GET me", "me", ann, &null);
        let confirm = json!({ "password": OTHER, "code": null });
        self.of("POST me/confirm", "me/confirm", ann, &confirm);
        let address = "POST me/authenticator";
        let begun = self.of(address, "me/authenticator", ann, &json!({}));
        let secret = begun["secret"].as_str().unwrap().to_owned();
        let code = json!({ "code": self.world.code(&secret) });
        self.of(address, "me/authenticator", ann, &code);
        self.of("POST me/confirm", "me/confirm", ann, &confirm);
        let body = json!({ "old": OTHER, "new": PASSWORD, "code": null });
        self.of("POST me/password", "me/password", ann, &body);
        let body = json!({ "name": "ann", "password": OTHER, "code": null, "device": null });
        self.ask("POST session", "session", None, &body);
        self.world.pass(30);
        let code = self.world.code(&secret);
        let body = json!({ "name": "ann", "password": OTHER, "code": code, "device": "none" });
        let answer = self.ask("POST session", "session", None, &body);
        let again = self.member(&answer);
        self.of("DELETE session", "session", &again, &null);
    }

    /// The settings of the panel, and what is left.
    fn settings(&mut self, ann: &Member) {
        let null = Value::Null;
        // Somebody without an authenticator app, with a key: what requiring one would stop.
        let bob = self.world.add(ann, "bob", Operator);
        self.world.key(&bob, Viewer);
        self.of("GET settings", "settings", ann, &null);
        for required in [true, false] {
            let body = json!({ "authenticator_required": required });
            self.of("PATCH settings", "settings", ann, &body);
        }
        self.of("DELETE me/authenticator", "me/authenticator", ann, &null);
        self.of("DELETE me/sessions", "me/sessions", ann, &null);
        let stack = format!("stacks/{}", self.world.listed_stack());
        self.of("DELETE stacks/<id>", &stack, ann, &null);
    }

    /// The alert destinations: set, read, tested and removed.
    fn alerts(&mut self, ann: &Member) {
        let null = Value::Null;
        self.of("GET alerts", "alerts", ann, &null);
        self.of("POST alerts/test", "alerts/test", ann, &null);
        let body = json!({ "token": "123456:invented-token", "chat": "-1001234567890" });
        self.of("POST alerts", "alerts", ann, &body);
        self.of("GET alerts", "alerts", ann, &null);
        self.of("POST alerts/test", "alerts/test", ann, &null);
        self.of("DELETE alerts", "alerts", ann, &null);
        self.of(
            "POST alerts/webhook",
            "alerts/webhook",
            ann,
            &json!({ "url": "https://hooks.example.com/alerts" }),
        );
        self.of("GET alerts", "alerts", ann, &null);
        self.of(
            "POST alerts/email",
            "alerts/email",
            ann,
            &json!({
                "server": "smtps://mail.example.com", "user": "", "password": "",
                "from": "alerts@example.com", "to": ["ann@example.com"],
            }),
        );
        self.world.pass(30);
        self.of(
            "POST alerts/webhook/test",
            "alerts/webhook/test",
            ann,
            &null,
        );
        self.world.pass(30);
        self.of("POST alerts/email/test", "alerts/email/test", ann, &null);
        self.of("DELETE alerts/webhook", "alerts/webhook", ann, &null);
        self.of("DELETE alerts/email", "alerts/email", ann, &null);
    }

    /// An app from a Git server: the key of the server, the app, and another address later.
    fn git(&mut self, ann: &Member) {
        let look = json!({ "address": super::git::OPEN });
        self.of("POST git/look", "git/look", ann, &look);
        let look = json!({ "address": super::git::CLOSED });
        self.of("POST git/look", "git/look", ann, &look);
        let place = json!({
            "address": super::git::CLOSED, "branch": "main", "token": null, "fingerprint": super::git::FINGERPRINT
        });
        let app = json!({ "name": "notes", "git": place, "follow": true });
        let made = self.of("POST apps/git", "apps/git", ann, &app);
        let path = format!("stacks/{}/git", made["number"]);
        self.of("GET stacks/<id>/git", &path, ann, &Value::Null);
        self.of("POST stacks/<id>/git", &path, ann, &place);
        let path = format!("stacks/{}/follow", made["number"]);
        self.of(
            "POST stacks/<id>/follow",
            &path,
            ann,
            &json!({ "on": true }),
        );
        let path = format!("stacks/{}/webhook", made["number"]);
        let on = json!({ "on": true, "token": null });
        self.of("POST stacks/<id>/webhook", &path, ann, &on);
        self.of("GET stacks/<id>/webhook", &path, ann, &Value::Null);
        let path = format!("stacks/{}/build", made["number"]);
        for body in [
            json!({"file": "notes.zip"}),
            json!({"upload": "unused", "file": "bad\r.zip"}),
        ] {
            let reply = self
                .world
                .send("POST", &path, Some(&ann.token), &body.to_string());
            assert_eq!(reply.status, 400, "{}", reply.body);
        }
    }

    fn github(&mut self, ann: &Member) {
        use super::github;
        let null = Value::Null;
        self.of("GET github", "github", ann, &null);
        let begun = self.of(
            "POST github/begin",
            "github/begin",
            ann,
            &github::begin_body(),
        );
        github::conversion(&self.world);
        let connected = self.of(
            "POST github/finish",
            "github/finish",
            ann,
            &github::finish_body(&begun),
        );
        let number = &connected["number"];
        let repositories = format!("github/{number}/repositories");
        github::answers(
            &self.world,
            [
                (200, github::installations()),
                (201, github::grant()),
                (
                    200,
                    json!({"total_count":1,"repositories":[github::repository()]}),
                ),
                (200, json!([])),
            ],
        );
        self.of("GET github/<id>/repositories", &repositories, ann, &null);
        self.of("GET github/<id>/repositories", &repositories, ann, &null);
        let place = json!({"github":{"connection":number,"repository":123},"branch":null});
        github::answers(
            &self.world,
            [(200, github::installations()), (201, github::grant())],
        );
        let made = self.of(
            "POST apps/git",
            "apps/git",
            ann,
            &json!({"name":"journal","git":place}),
        );
        let path = format!("stacks/{}/git", made["number"]);
        self.of("GET stacks/<id>/git", &path, ann, &null);
        self.of("GET github", "github", ann, &null);
        github::answers(
            &self.world,
            [(200, github::installations()), (201, github::grant())],
        );
        self.of("POST stacks/<id>/git", &path, ann, &place);
        self.world
            .ok("POST", &path, ann, &json!({"address":super::git::OPEN}));
        self.of(
            "DELETE github/<id>",
            &format!("github/{number}"),
            ann,
            &null,
        );
    }

    /// The storage for the copies: set, read, sent to and removed.
    fn copies(&mut self, ann: &Member) {
        let null = Value::Null;
        self.of("GET copies", "copies", ann, &null);
        self.of("POST copies", "copies", ann, &super::copies::storage());
        self.of("POST copies/send", "copies/send", ann, &null);
        self.of("GET copies", "copies", ann, &null);
        self.of("DELETE copies", "copies", ann, &null);
    }

    /// The names of the stacks: added, looked at, given and removed.
    fn addresses(&mut self, ann: &Member) {
        let null = Value::Null;
        let stack = self.world.stack_with_addresses();
        let body =
            json!({ "stack": stack, "name": "shop.localhost", "service": "web", "port": 8080 });
        let added = self.of("POST addresses", "addresses", ann, &body);
        self.of("GET addresses", "addresses", ann, &null);
        let path = format!("addresses/{}", added["id"]);
        let look = format!("{path}/look");
        self.of("POST addresses/<id>/look", &look, ann, &null);
        self.world.free_name(stack, "free.localhost");
        let gift = json!({ "stack": stack, "name": "free.localhost" });
        self.of("POST addresses/give", "addresses/give", ann, &gift);
        self.of("DELETE addresses/<id>", &path, ann, &null);
    }
}

#[test]
fn the_page_of_the_api_shows_what_is_taken_and_answered() {
    let mut page = Page {
        world: World::empty(),
        seen: BTreeSet::new(),
    };
    let ann = page.people();
    page.keys_and_activity(&ann);
    page.own_account(&ann);
    let app = page.of(
        "POST apps/image",
        "apps/image",
        &ann,
        &json!({
            "name": "site", "image": "nginx:1.28"
        }),
    );
    let sent = page.world.send("POST", "uploads", Some(&ann.token), "PK");
    assert!(fits(&shown("POST uploads").answers[0], &sent.json()));
    page.seen.insert("POST uploads".to_owned());
    let entries = json!({ "data": "/data", "before": "./migrate", "health": "3000/health" });
    let code = json!({
        "name": "blog", "upload": sent.json()["upload"], "file": "blog.zip", "entries": entries,
    });
    let blog = page.of("POST apps/code", "apps/code", &ann, &code);
    let path = format!("stacks/{}/entries", blog["number"]);
    page.of("GET stacks/<id>/entries", &path, &ann, &Value::Null);
    let edit = json!({ "entries": entries, "was": entries });
    page.of("POST stacks/<id>/entries", &path, &ann, &edit);
    page.git(&ann);
    page.github(&ann);
    let path = format!("stacks/{}/variables", app["number"]);
    page.of(
        "POST stacks/<id>/variables",
        &path,
        &ann,
        &json!({
            "name": "KEY", "value": "synthetic-secret", "secret": true
        }),
    );
    let listed = page.of("GET stacks/<id>/variables", &path, &ann, &json!(null));
    assert_eq!(listed, json!([{ "name": "KEY", "secret": true }]));
    page.of(
        "DELETE stacks/<id>/variables",
        &path,
        &ann,
        &json!({"name": "KEY"}),
    );
    // The pretend Docker says nothing, so both show what is not known.
    page.of("GET disk", "disk", &ann, &json!(null));
    page.of("POST disk/look", "disk/look", &ann, &json!(null));
    page.alerts(&ann);
    page.copies(&ann);
    page.addresses(&ann);
    page.settings(&ann);
    let database = page.of(
        "POST apps/catalogue",
        "apps/catalogue",
        &ann,
        &json!({"name":"database","recipe":"postgresql"}),
    );
    let path = format!("stacks/{}/backups", database["number"]);
    page.of("GET stacks/<id>/backups", &path, &ann, &json!(null));
    page.of("POST stacks/<id>/backups", &path, &ann, &json!({"keep": 3}));
    let path = format!("stacks/{}/backup-times", database["number"]);
    let times = json!({"times": ["02:30"]});
    page.of("POST stacks/<id>/backup-times", &path, &ann, &times);
    page.of("GET workspace", "workspace", &ann, &json!(null));
    // Workspace actions require a workspace panel and an SSH target. This is a shared panel.
    for (method, pattern, ..) in ADDRESSES {
        if pattern.starts_with("workspace/") {
            let address = format!("{method} {pattern}");
            assert!(!shown(&address).requests.is_empty(), "{address}");
        }
    }
    let all: BTreeSet<String> = ADDRESSES
        .iter()
        .filter(|(_, pattern, ..)| !pattern.starts_with("workspace/"))
        .filter(|(method, pattern, ..)| {
            method == axum::http::Method::DELETE
                || pattern.ends_with("/variables")
                || pattern.ends_with("/git")
                || pattern.ends_with("/follow")
                || pattern.ends_with("/webhook")
                || pattern.ends_with("/entries")
                || pattern.ends_with("/backups")
                || pattern.ends_with("/backup-times")
                || !(pattern.starts_with("stacks") || *pattern == "problems")
        })
        .map(|(method, pattern, ..)| format!("{method} {}", pattern.replace('*', "<id>")))
        .collect();
    assert_eq!(page.seen, all);
}

/// The pretend panel holds no app that was built, so what is shown is held to what is written out.
#[test]
fn the_page_of_the_api_shows_the_versions_as_they_are_written() {
    use crate::build_source::Source;
    use crate::versions::{Earlier, Versions};
    let (commit, file) = (
        json!({ "commit": "a".repeat(40), "title": "Add a page" }).to_string(),
        json!({ "file": "blog.zip" }).to_string(),
    );
    let gone = "its image is not on this machine any more, so the code has to be built again";
    let list = Versions {
        format: 1,
        version: "20261230-100000".parse().unwrap(),
        source: Source::from_label(&commit),
        data: true,
        blocked: None,
        earlier: vec![
            Earlier {
                version: "20261229-100000".parse().unwrap(),
                source: Source::from_label(&file),
                started: Some(1_800_000_000),
                backup: Some(1_800_003_600),
                refused: None,
            },
            Earlier {
                version: "20261220-100000".parse().unwrap(),
                source: None,
                started: Some(1_799_000_000),
                backup: None,
                refused: Some(gone.to_owned()),
            },
        ],
        backups: Vec::new(),
    };
    let shown = shown("GET stacks/<id>/versions");
    assert_eq!(serde_json::to_value(&list).unwrap(), shown.answers[0]);
}

#[test]
fn the_page_of_the_api_shows_the_shape_of_a_service_diagnosis() {
    use std::num::NonZeroU64;

    use crate::report::{Outcome, Report, Service, Why};

    let mut report = Report::new(
        "status",
        "shop",
        "dev",
        vec![Service {
            service: "app".to_owned(),
            container: "shop-app-1".to_owned(),
            version: "1.0".to_owned(),
            state: "exited".to_owned(),
            health: "-".to_owned(),
            since: "Exited (137) 2 seconds ago".to_owned(),
            ports: Vec::new(),
            outcome: Outcome::Fail,
            why: Some(Why {
                reason: "It ran out of memory and was ended. Docker started it again 4 times."
                    .to_owned(),
                exit_code: Some(137),
                out_of_memory: true,
                restarts: NonZeroU64::new(4),
                check: Some("connection refused".into()),
                lines: Some("first line\nsecond line".into()),
            }),
        }],
        Vec::new(),
    );
    let shown = shown("GET stacks/<id>/status");
    assert_eq!(serde_json::to_value(&report).unwrap(), shown.answers[0]);

    report.services[0].why = None;
    let json = serde_json::to_value(report).unwrap();
    assert!(json["services"][0].get("why").is_none());
    let old: Report = serde_json::from_value(json).unwrap();
    assert!(old.services[0].why.is_none());
}
