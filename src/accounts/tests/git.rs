//! An app from a Git server: what is agreed to, what is kept, and what is never told.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::{Member, World};
use crate::asker::{Asker, Role};
use crate::job::{Jobs, Order};
use crate::machine::Local;
use crate::panel::{Panel, Sent};
use crate::stacks;
use crate::store::Number;

pub(super) const OPEN: &str = "https://git.example.com/team/blog.git";
pub(super) const CLOSED: &str = "git@git.example.com:team/blog.git";
pub(super) const FINGERPRINT: &str = "SHA256:invented";
/// What the pretend containers say.
pub(super) const SCAN: &str =
    "git.example.com ssh-ed25519 AAAAC3Nz\n256 SHA256:invented git.example.com (ED25519)\n";
pub(super) const KEY: &str =
    "ssh-ed25519 AAAAnew orcargo\n-----BEGIN PRIVATE KEY-----\nhidden\n-----END PRIVATE KEY-----\n";
const PUBLIC: &str = "ssh-ed25519 AAAAnew orcargo";

fn kept(world: &World, number: &Value, name: &str) -> String {
    let apps = world.accounts.with(|store| stacks::listed(store)).unwrap();
    let app = apps.iter().find(|app| json!(app.number) == *number);
    let folder = &app.unwrap().folder;
    std::fs::read_to_string(folder.join(".orcargo/default").join(name)).unwrap()
}

fn refused(world: &World, path: &str, who: &Member, body: &Value) -> (u16, String) {
    let reply = world.send("POST", path, Some(&who.token), &body.to_string());
    (reply.status, reply.body)
}

#[test]
fn an_app_gets_a_key_of_its_own_and_only_the_public_half_is_told() {
    let world = World::empty();
    let ann = world.owner("ann");
    let looked = world.ok("POST", "git/look", &ann, &json!({ "address": CLOSED }));
    assert_eq!(
        looked,
        json!({ "server": { "kind": "ED25519", "fingerprint": FINGERPRINT } })
    );

    // Nobody agreed, or to another key: there is no app then.
    for agreed in [Value::Null, json!("SHA256:other")] {
        let git = json!({ "address": CLOSED, "fingerprint": agreed });
        let app = json!({ "name": "blog", "git": git });
        assert_eq!(refused(&world, "apps/git", &ann, &app).0, 409);
    }
    let apps = world.accounts.with(|store| stacks::listed(store)).unwrap();
    assert!(apps.is_empty());

    let git = json!({ "address": CLOSED, "fingerprint": FINGERPRINT });
    let made = world.ok(
        "POST",
        "apps/git",
        &ann,
        &json!({ "name": "blog", "git": git }),
    );
    assert_eq!(made["key"], PUBLIC);
    let path = format!("stacks/{}/git", made["number"]);
    let shown = world.ok("GET", &path, &ann, &Value::Null);
    let off = json!({ "state": "off", "version": null, "since": null, "why": null });
    let git = json!({ "address": CLOSED, "branch": null, "key": PUBLIC, "token": false, "github": null, "follow": off });
    assert_eq!(shown, json!({ "git": git }));
    assert!(kept(&world, &made["number"], "git.secret").contains("hidden"));

    // Another branch of the same address keeps the key, so there is none to add.
    let git = json!({ "address": CLOSED, "branch": "next", "fingerprint": FINGERPRINT });
    let set = world.ok("POST", &path, &ann, &git);
    assert_eq!(set, json!({ "key": null }));
    let shown = world.ok("GET", &path, &ann, &Value::Null);
    assert_eq!(shown["git"]["branch"], "next");
    let activity = world.ok("GET", "activity", &ann, &Value::Null).to_string();
    assert!(activity.contains("git_set") && !activity.contains("hidden"));
}

#[test]
fn a_token_goes_in_and_never_comes_out() {
    let world = World::empty();
    let ann = world.owner("ann");
    let git = json!({ "address": OPEN, "token": "tok-123" });
    let app = json!({ "name": "blog", "git": git });
    let made = world.ok("POST", "apps/git", &ann, &app);
    assert_eq!(made["key"], Value::Null);
    let number = &made["number"];
    assert_eq!(kept(&world, number, "git.secret"), "tok-123");
    let path = format!("stacks/{number}/git");
    let shown = world.ok("GET", &path, &ann, &Value::Null);
    assert_eq!(shown["git"]["token"], true);
    assert!(!shown.to_string().contains("tok-123"));

    // It stays for the same address, and goes with another one.
    let same = json!({ "address": OPEN, "branch": "next" });
    world.ok("POST", &path, &ann, &same);
    assert_eq!(kept(&world, number, "git.secret"), "tok-123");
    let other = json!({ "address": "https://other.example.com/blog.git" });
    world.ok("POST", &path, &ann, &other);
    assert_eq!(kept(&world, number, "git.secret"), "");

    for (git, status) in [
        (json!({ "address": "http://git.example.com/a.git" }), 400),
        (json!({ "address": OPEN, "branch": "a:b" }), 400),
        (json!({ "address": OPEN, "token": "tok 456" }), 400),
        (json!({ "address": CLOSED, "token": "tok-456" }), 400),
        (
            json!({ "address": "https://me:tok-456@git.example.com/a.git" }),
            400,
        ),
    ] {
        let (got, why) = refused(&world, &path, &ann, &git);
        assert_eq!(got, status, "{why}");
        assert!(!why.contains("456"), "{why}");
    }
    let ran = world.restic.calls.lock().unwrap().join("\n");
    assert!(!ran.contains("tok-"), "{ran}");
}

#[test]
fn an_owner_says_whether_new_commits_go_live_by_themselves() {
    let world = World::empty();
    let ann = world.owner("ann");
    let git = json!({ "address": OPEN });
    let app = json!({ "name": "blog", "git": git, "follow": true });
    let made = world.ok("POST", "apps/git", &ann, &app);
    let number = &made["number"];
    let state = || {
        let shown = world.ok("GET", &format!("stacks/{number}/git"), &ann, &Value::Null);
        shown["git"]["follow"].clone()
    };
    assert_eq!(state()["state"], "not_yet");
    let path = format!("stacks/{number}/follow");
    assert_eq!(refused(&world, &path, &ann, &json!({})).0, 400);
    world.ok("POST", &path, &ann, &json!({ "on": false }));
    assert_eq!(state()["state"], "off");
    world.ok("POST", &path, &ann, &json!({ "on": true }));

    let apps = world.accounts.with(|store| stacks::listed(store)).unwrap();
    let app = apps.iter().find(|app| json!(app.number) == *number);
    let own = app.unwrap().folder.join(".orcargo/default");
    // After the choice.
    let now = 4_000_000_000_u64;
    let change = |kind: &str, from: &str, to: &str| {
        let begun = json!({
            "event": "started", "time": now, "kind": kind, "from": from, "to": to, "first": now, "before": null
        });
        let ended =
            json!({ "event": "finished", "time": now, "ending": "succeeded", "message": "" });
        format!("{begun}\n{ended}\n")
    };
    let history = change("update", "20270115-080000", "20270116-080000")
        + &change("rollback", "20270116-080000", "20270115-080000");
    std::fs::write(own.join("history.jsonl"), history).unwrap();
    let paused =
        json!({ "state": "paused", "version": "20270115-080000", "since": now, "why": null });
    assert_eq!(state(), paused);
    // A choice that cannot be read is not the same as none.
    std::fs::write(own.join("follow.json"), "{").unwrap();
    assert_eq!(state(), Value::Null);

    // Without a server there is nothing to follow.
    std::fs::remove_file(own.join("git.json")).unwrap();
    assert_eq!(refused(&world, &path, &ann, &json!({ "on": true })).0, 409);
    let activity = world.ok("GET", "activity", &ann, &Value::Null).to_string();
    for word in ["on", "off"] {
        let entry = format!(r#""{number}: blog default, {word}""#);
        assert!(activity.contains(&entry), "{entry}: {activity}");
    }
}

#[test]
fn the_secret_of_a_webhook_is_in_the_answer_that_made_it_and_nowhere_else() {
    let world = World::empty();
    let ann = world.owner("ann");
    let adam = world.add(&ann, "adam", Role::Admin);
    let app = json!({ "name": "blog", "git": { "address": OPEN } });
    let made = world.ok("POST", "apps/git", &ann, &app);
    let number = &made["number"];
    let path = format!("stacks/{number}/webhook");
    let shown = || world.ok("GET", &path, &ann, &Value::Null);
    assert_eq!(shown(), json!({ "webhook": null }));
    assert_eq!(refused(&world, &path, &adam, &json!({ "on": true })).0, 403);

    let first = world.ok("POST", &path, &ann, &json!({ "on": true }));
    let first = first["secret"].as_str().unwrap();
    assert_eq!(first.len(), 64);
    let now = shown();
    assert_eq!(now["webhook"]["addresses"], json!([]));
    let missing = now["webhook"]["missing"][0].as_str().unwrap();
    assert!(missing.contains("public gateway"), "{missing}");
    let id = |file: &str| serde_json::from_str::<Value>(file).unwrap()["id"].clone();
    let before = id(&kept(&world, number, "webhook.json"));

    // Another secret at the same address, then the token of a server.
    let second = world.ok("POST", &path, &ann, &json!({ "on": true }));
    assert_ne!(second["secret"], first);
    let (status, why) = refused(
        &world,
        &path,
        &ann,
        &json!({ "on": true, "token": "whsec_not-one-at-all" }),
    );
    assert_eq!(status, 400);
    assert!(
        why.contains("signing token") && !why.contains("not-one-at-all"),
        "{why}"
    );
    let token = "whsec_c2VjcmV0IG9mIGEgdGVzdA==";
    let set = world.ok("POST", &path, &ann, &json!({ "on": true, "token": token }));
    assert_eq!(set, json!({ "secret": null }));
    let file = kept(&world, number, "webhook.json");
    assert!(file.contains(token));
    assert_eq!(id(&file), before);

    let activity = world.ok("GET", "activity", &ann, &Value::Null).to_string();
    let git = world.ok("GET", &format!("stacks/{number}/git"), &ann, &Value::Null);
    for text in [activity.clone(), shown().to_string(), git.to_string()] {
        assert!(!text.contains(first) && !text.contains(token), "{text}");
    }
    assert!(activity.contains(&format!(r#""{number}: blog default, on""#)));

    world.ok("POST", &path, &ann, &json!({ "on": false }));
    assert_eq!(shown(), json!({ "webhook": null }));
    // An app without a Git server has nobody to send one.
    let image = json!({ "name": "site", "image": "nginx:1.28" });
    let site = world.ok("POST", "apps/image", &ann, &image);
    let site = format!("stacks/{}/webhook", site["number"]);
    assert_eq!(refused(&world, &site, &ann, &json!({ "on": true })).0, 409);
}

#[test]
fn only_an_app_from_code_takes_an_address_and_a_build_needs_one() {
    let world = World::empty();
    let ann = world.owner("ann");
    let adam = world.add(&ann, "adam", Role::Admin);
    let image = json!({ "name": "site", "image": "nginx:1.28" });
    let site = world.ok("POST", "apps/image", &ann, &image);
    let git = json!({ "address": OPEN });
    let path = format!("stacks/{}/git", site["number"]);
    assert_eq!(refused(&world, &path, &ann, &git).0, 409);
    assert_eq!(refused(&world, "stacks/99/git", &ann, &git).0, 404);
    let on = json!({ "on": true });
    assert_eq!(refused(&world, "stacks/99/follow", &ann, &on).0, 404);
    let follow = format!("stacks/{}/follow", site["number"]);
    assert_eq!(refused(&world, &follow, &ann, &on).0, 409);
    let app = json!({ "name": "blog", "git": git });
    let made = world.ok("POST", "apps/git", &ann, &app);
    let path = format!("stacks/{}/git", made["number"]);
    assert_eq!(refused(&world, &path, &adam, &git).0, 403);

    let apps = world.accounts.with(|store| stacks::listed(store)).unwrap();
    let app = apps.iter().find(|app| json!(app.number) == made["number"]);
    let file = app.unwrap().folder.join("orcargo.yaml");
    let stack = crate::config::load(&file, None).unwrap();
    let number = Number(made["number"].as_i64().unwrap());
    let begun = Arc::new(Mutex::new(Vec::new()));
    let theirs = begun.clone();
    let panel = Panel::listed(
        apps,
        &|stack| Local::new(stack.folder.clone()),
        Box::new(move |_, _, order, _| {
            theirs.lock().unwrap().push(order.to_owned());
            Ok(())
        }),
    );
    let who = Asker::Person {
        id: ann.id,
        name: "ann".to_owned(),
    };
    let build = || {
        let version = "20261231-100000".parse().unwrap();
        panel.build_app(number, &who, version, Sent::Git)
    };
    let id = build().unwrap();
    assert_eq!(
        *begun.lock().unwrap(),
        [r#"{"do":"build","version":"20261231-100000","git":true}"#]
    );
    let order: Order = serde_json::from_str(&begun.lock().unwrap()[0]).unwrap();
    assert!(order.is_build());
    assert_eq!(
        Jobs::of(&stack).read(id).unwrap().title,
        "Build 20261231-100000"
    );
    // One that got its code as a file has nothing to fetch.
    std::fs::remove_file(stack.folder.join(".orcargo/default/git.json")).unwrap();
    assert_eq!(build().unwrap_err().status, 409);
}
