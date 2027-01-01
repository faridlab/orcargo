//! What an app from code says about itself: who may read and set it, what is refused, and what begins with it.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::git::OPEN;
use super::{Member, World};
use crate::asker::{Asker, Caller, Role};
use crate::job::{Jobs, Order, Origin};
use crate::machine::Local;
use crate::panel::{Ask, Panel};
use crate::stacks;

fn app(world: &World, ann: &Member, entries: &Value) -> (String, PathBuf) {
    let app = json!({ "name": "blog", "git": { "address": OPEN }, "entries": entries });
    let made = world.ok("POST", "apps/git", ann, &app);
    let apps = world.accounts.with(|store| stacks::listed(store)).unwrap();
    let folder = apps[0].folder.clone();
    (format!("stacks/{}/entries", made["number"]), folder)
}

fn edit(entries: &Value, was: &Value) -> Value {
    json!({ "entries": entries, "was": was })
}

fn sent(world: &World, who: &Member, path: &str, entries: &Value) -> (u16, String) {
    let reply = world.send("POST", path, Some(&who.token), &entries.to_string());
    (reply.status, reply.body)
}

#[test]
fn an_app_is_made_with_its_answers_and_changes_them_in_a_change_of_its_own() {
    let world = World::empty();
    let ann = world.owner("ann");
    let entries = json!({ "data": "/data", "before": null, "health": "3000/health" });
    let (path, folder) = app(&world, &ann, &entries);
    let shown = world.ok("GET", &path, &ann, &Value::Null);
    let mut wanted = entries.clone();
    wanted["moving"] = Value::Null;
    wanted["code"] = Value::Null;
    assert_eq!(shown, wanted);
    let compose = std::fs::read_to_string(folder.join("compose.yaml")).unwrap();
    assert!(compose.contains("data:/data"), "{compose}");

    let next = json!({ "data": "/data", "before": "./migrate" });
    // Somebody else had another page open: their change is not written over.
    let old = edit(&next, &json!({ "data": "/data" }));
    let (status, why) = sent(&world, &ann, &path, &old);
    assert_eq!(status, 409, "{why}");
    assert!(why.contains("changed meanwhile"), "{why}");
    let begun = world.ok("POST", &path, &ann, &edit(&next, &entries));
    let stack = crate::config::load(&folder.join("orcargo.yaml"), None).unwrap();
    let job = Jobs::of(&stack)
        .read(begun["id"].as_u64().unwrap())
        .unwrap();
    assert_eq!(job.title, "Set data folder, command and health page");
}

#[test]
fn the_owner_sees_the_answers_of_the_version_named_in_the_env_file() {
    let world = World::empty();
    let ann = world.owner("ann");
    let owner = json!({ "data": "/data", "before": "./prepare", "health": "8000/ready" });
    let (path, folder) = app(&world, &ann, &owner);
    let env = folder.join(".env");
    std::fs::write(&env, "APP_IMAGE=orcargo-code/abc\nAPP_VERSION=next-test\n").unwrap();

    let none = json!({ "start": null, "before": null, "health": null });
    for (label, code) in [
        (
            r#""{\"start\":\"./serve\",\"before\":\"./migrate\",\"port\":3000,\"health\":\"3000/health\"}""#,
            json!({ "start": "./serve", "before": "./migrate", "health": "3000/health" }),
        ),
        (r#""{}""#, none.clone()),
        ("", none),
        (r#""{broken""#, Value::Null),
    ] {
        *world.image_label.lock().unwrap() = Some(label);
        let mut wanted = owner.clone();
        wanted["moving"] = Value::Null;
        wanted["code"] = code;
        assert_eq!(world.ok("GET", &path, &ann, &Value::Null), wanted);
    }
    std::fs::write(&env, "APP_IMAGE=orcargo-code/abc\n").unwrap();
    let mut wanted = owner;
    wanted["moving"] = Value::Null;
    wanted["code"] = Value::Null;
    assert_eq!(world.ok("GET", &path, &ann, &Value::Null), wanted);

    let calls = world.restic.calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("image inspect ")
                && call.ends_with(" orcargo-code/abc:next-test"))
            .count(),
        4
    );
}

#[test]
fn an_answer_that_cannot_be_used_makes_no_app_and_begins_nothing() {
    let world = World::empty();
    let ann = world.owner("ann");
    let bad = [
        (json!({ "data": "/etc" }), "data folder"),
        (json!({ "data": "" }), "data folder"),
        (json!({ "before": "a\nb" }), "command before a start"),
        (json!({ "health": "http://localhost" }), "health page"),
    ];
    for (entries, about) in &bad {
        let new = json!({ "name": "blog", "git": { "address": OPEN }, "entries": entries });
        let (status, why) = sent(&world, &ann, "apps/git", &new);
        assert_eq!(status, 400, "{why}");
        assert!(why.contains(about), "{why}");
    }
    assert!(world
        .accounts
        .with(|store| stacks::listed(store))
        .unwrap()
        .is_empty());

    let (path, folder) = app(&world, &ann, &json!({ "data": "/data" }));
    let taken_away = (json!({ "health": "3000/" }), "lose its data");
    for (entries, about) in bad.iter().chain([&taken_away]) {
        let (status, why) = sent(
            &world,
            &ann,
            &path,
            &edit(entries, &json!({ "data": "/data" })),
        );
        assert_eq!(status, 400, "{why}");
        assert!(why.contains(about), "{why}");
    }
    let stack = crate::config::load(&folder.join("orcargo.yaml"), None).unwrap();
    assert_eq!(Jobs::of(&stack).last().unwrap(), 0);
}

#[test]
fn only_an_owner_sets_them_and_only_for_an_app_whose_files_are_as_orcargo_made_them() {
    let world = World::empty();
    let ann = world.owner("ann");
    let adam = world.add(&ann, "adam", Role::Admin);
    let (path, folder) = app(&world, &ann, &Value::Null);
    let data = edit(&json!({ "data": "/data" }), &json!({}));
    assert_eq!(sent(&world, &adam, &path, &data).0, 403);
    assert_eq!(sent(&world, &ann, "stacks/99/entries", &data).0, 404);

    let image = json!({ "name": "site", "image": "nginx:1.28" });
    let site = world.ok("POST", "apps/image", &ann, &image);
    let other = format!("stacks/{}/entries", site["number"]);
    assert_eq!(sent(&world, &ann, &other, &data).0, 409);

    let file = folder.join("compose.yaml");
    let compose = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, compose + "# mine\n").unwrap();
    let (status, why) = sent(&world, &ann, &path, &data);
    assert_eq!(status, 409, "{why}");
    assert!(why.contains("changed by hand"), "{why}");
}

#[test]
fn an_order_of_the_page_brings_them_whole() {
    let order: Order =
        serde_json::from_str(r#"{"do":"entries","entries":{"data":"/data"},"was":{}}"#).unwrap();
    assert!(order.is_entries());
    // The program that carries it out checks them again.
    for wrong in [
        r#"{"do":"entries","entries":{"data":"/etc"},"was":{}}"#,
        r#"{"do":"entries","entries":{"start":"sh"},"was":{}}"#,
        r#"{"do":"entries","entries":{"data":"/data"}}"#,
    ] {
        assert!(serde_json::from_str::<Order>(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn the_address_for_orders_takes_none_and_only_an_owner_answers_its_question() {
    let world = World::empty();
    let ann = world.owner("ann");
    let (_, folder) = app(&world, &ann, &Value::Null);
    let panel = Panel::listed(
        world.accounts.with(|store| stacks::listed(store)).unwrap(),
        &|stack| Local::new(stack.folder.clone()),
        Box::new(|_, _, _, _| panic!("nothing begins")),
    );
    let ask = |role, what: &str, body: &str| {
        let caller = Caller {
            asker: Asker::Person {
                id: ann.id,
                name: "ann".to_owned(),
            },
            role,
            session: None,
            must_set_up: false,
        };
        panel
            .answer(Ask {
                caller: &caller,
                method: "POST",
                path: &format!("stacks/1/{what}"),
                query: "",
                body,
            })
            .map_err(|refusal| refusal.status.as_u16())
    };
    let order = r#"{"do":"entries","entries":{"before":"id"},"was":{}}"#;
    assert_eq!(ask(Role::Owner, "act", order), Err(403));

    let stack = crate::config::load(&folder.join("orcargo.yaml"), None).unwrap();
    let title = serde_json::from_str::<Order>(order).unwrap().title();
    let (id, _file) = Jobs::of(&stack)
        .begin(&title, 1, None, Origin::Panel)
        .unwrap();
    let answer = json!({ "job": id, "question": 1, "yes": true }).to_string();
    for role in [Role::Operator, Role::Admin] {
        assert_eq!(ask(role, "reply", &answer), Err(403));
    }
    // An owner gets as far as the question, and there is none yet.
    assert_eq!(ask(Role::Owner, "reply", &answer), Err(409));
}
