//! GitHub answers are invented and delivered by the panel's pretend machine.

use serde_json::{json, Value};

use super::{Member, World, PASSWORD};
use crate::github::Need;
use crate::people::Moment;

const PEM: &str = include_str!("../../github/test-key.pem");
const CODE: &str = "invented-conversion-code";
const CLIENT: &str = "invented-client-id";
const TOKEN: &str = "invented installation token that need not be forty characters";
const EXPIRES: &str = "2027-01-15T09:00:00Z";

pub(super) fn begin_body() -> Value {
    json!({"organization":"team","origin":"http://127.0.0.1"})
}

pub(super) fn finish_body(begun: &Value) -> Value {
    let action = begun["action"].as_str().unwrap();
    let (_, state) = action.split_once("?state=").unwrap();
    json!({"code": CODE, "state": state})
}

pub(super) fn conversion(world: &World) {
    answers(
        world,
        [(
            201,
            json!({
                "id": 42, "slug": "orcargo-3f9a2c", "client_id": CLIENT, "pem": PEM,
                "owner": {"login":"team","type":"Organization"},
                "client_secret": "invented-client-secret", "webhook_secret":"invented-hook-secret"
            }),
        )],
    );
}

pub(super) fn connect(world: &World, owner: &Member) -> Value {
    let begun = world.ok("POST", "github/begin", owner, &begin_body());
    conversion(world);
    world.ok("POST", "github/finish", owner, &finish_body(&begun))
}

pub(super) fn answers(world: &World, rows: impl IntoIterator<Item = (u16, Value)>) {
    world.telegram.github.lock().unwrap().extend(rows);
}

pub(super) fn installations() -> Value {
    json!([{"id":33,"suspended_at":null}])
}

pub(super) fn repository() -> Value {
    json!({"id":123,"full_name":"team/blog","private":true,"default_branch":"main","pushed_at":"2027-01-15T00:00:00Z"})
}

pub(super) fn grant() -> Value {
    json!({"token":TOKEN, "expires_at":EXPIRES, "repositories":[repository()]})
}

#[test]
fn another_origin_and_another_browser_cannot_finish_and_a_state_works_once() {
    let world = World::empty();
    let owner = world.owner("ann");
    let strangers = ["https://stranger.example", "http://127.0.0.1:9999"];
    for origin in strangers {
        assert_eq!(
            world
                .send(
                    "POST",
                    "github/begin",
                    Some(&owner.token),
                    &json!({"organization":"team", "origin":origin}).to_string()
                )
                .status,
            400
        );
    }
    let begun = world.ok("POST", "github/begin", &owner, &begin_body());
    let finish = finish_body(&begun);
    let other = world.ok(
        "POST",
        "session",
        &owner,
        &json!({"name":"ann","password":PASSWORD}),
    );
    let other = other["token"].as_str().unwrap();
    for (token, body) in [
        (other, finish.clone()),
        (&owner.token, json!({"code": CODE, "state":"mismatch"})),
    ] {
        let refusal = world.send("POST", "github/finish", Some(token), &body.to_string());
        assert_eq!(refusal.status, 409);
        assert!(refusal.body.contains("begin again"));
    }
    assert_eq!(world.telegram.calls().len(), 0);
    conversion(&world);
    world.ok("POST", "github/finish", &owner, &finish);
    assert_eq!(
        world
            .send(
                "POST",
                "github/finish",
                Some(&owner.token),
                &finish.to_string()
            )
            .status,
        409
    );
    assert_eq!(world.telegram.calls().len(), 1);
}

#[test]
fn credentials_stay_out_of_answers_arguments_and_activity() {
    let world = World::empty();
    let owner = world.owner("ann");
    let connected = connect(&world, &owner);
    let number = connected["number"].as_i64().unwrap();
    answers(
        &world,
        [
            (200, installations()),
            (201, grant()),
            (200, json!({"total_count":1,"repositories":[repository()]})),
        ],
    );
    let repositories = world.ok(
        "GET",
        &format!("github/{number}/repositories"),
        &owner,
        &Value::Null,
    );
    let accounts = world.ok("GET", "github", &owner, &Value::Null);
    let activity = world.ok("GET", "activity", &owner, &Value::Null);
    let calls = world.telegram.calls();
    for (args, _) in &calls {
        let args = args.join(" ");
        assert!(!args.contains("app-manifests") && !args.contains("Bearer"));
        for secret in [
            CODE,
            CLIENT,
            TOKEN,
            "BEGIN RSA",
            "invented-client-secret",
            "invented-hook-secret",
        ] {
            assert!(!args.contains(secret));
        }
    }
    let output = format!("{connected}{repositories}{accounts}{activity}");
    for secret in [
        CODE,
        CLIENT,
        TOKEN,
        "BEGIN RSA",
        "invented-client-secret",
        "invented-hook-secret",
    ] {
        assert!(!output.contains(secret));
    }
    assert!(activity.to_string().contains("github_connected"));
    assert!(calls.iter().any(|(_, input)| input.contains(CODE)));
    assert!(calls.iter().any(|(_, input)| input.contains(TOKEN)));
    let kept = world
        .accounts
        .with(|store| store.github_key(crate::github::Connection(number)))
        .unwrap()
        .unwrap();
    assert!(crate::github::Key::open(
        crate::github::Connection(number + 1),
        &world.accounts.vault,
        &kept
    )
    .is_err());
    assert_eq!(
        crate::time::from_iso_utc(EXPIRES).map(Moment).unwrap().0,
        1_800_003_600
    );
}

#[test]
fn an_account_is_connected_once_and_cannot_be_removed_while_used() {
    let world = World::empty();
    let owner = world.owner("ann");
    // Another browser of the same person began as well, before the first one was done.
    let other = json!({"name":"ann","password":PASSWORD});
    let other = world.ok("POST", "session", &owner, &other);
    let other = other["token"].as_str();
    let begun = world.send("POST", "github/begin", other, &begin_body().to_string());
    assert_eq!(begun.status, 200);
    let connected = connect(&world, &owner);
    let number = &connected["number"];
    conversion(&world);
    let second = finish_body(&begun.json()).to_string();
    let second = world.send("POST", "github/finish", other, &second);
    assert_eq!(second.status, 409);
    assert!(second.body.contains("delete that one there"));
    // Known before GitHub makes an App: nobody is sent there for nothing.
    let mut again = begin_body();
    again["organization"] = json!("TEAM");
    let again = world.send(
        "POST",
        "github/begin",
        Some(&owner.token),
        &again.to_string(),
    );
    assert_eq!(again.status, 409);
    answers(&world, [(200, installations()), (201, grant())]);
    let git = json!({"github":{"connection":number,"repository":123},"branch":null});
    let mixed = json!({"github":{"connection":number,"repository":123},"address":super::git::OPEN});
    assert_eq!(
        world
            .send(
                "POST",
                "apps/git",
                Some(&owner.token),
                &json!({"name":"blog","git":mixed}).to_string()
            )
            .status,
        400
    );
    let made = world.ok(
        "POST",
        "apps/git",
        &owner,
        &json!({"name":"blog","git":git}),
    );
    let path = format!("stacks/{}/git", made["number"]);
    let shown = world.ok("GET", &path, &owner, &Value::Null);
    assert_eq!(
        shown["git"]["github"],
        json!({"connection":number, "account":"team"})
    );
    assert_eq!(shown["git"]["token"], false);
    let connection = format!("github/{number}");
    let refused = world.send("DELETE", &connection, Some(&owner.token), "");
    assert_eq!(refused.status, 409);
    assert!(refused.body.contains("blog"));
    world.ok("POST", &path, &owner, &json!({"address":super::git::OPEN}));
    world.ok("DELETE", &connection, &owner, &Value::Null);
}

#[test]
fn an_uninstalled_or_suspended_app_has_no_repositories() {
    let world = World::empty();
    let owner = world.owner("ann");
    let connected = connect(&world, &owner);
    let path = format!("github/{}/repositories", connected["number"]);
    answers(
        &world,
        [
            (200, json!([])),
            (200, json!([{"id":42,"suspended_at":EXPIRES}])),
        ],
    );
    for _ in 0..2 {
        let shown = world.ok("GET", &path, &owner, &Value::Null);
        assert_eq!(
            shown,
            json!({"installed":false,"repositories":[],"more":false})
        );
    }
}

#[test]
fn an_eleventh_page_is_never_requested_and_a_denial_does_not_echo_credentials() {
    let world = World::empty();
    let owner = world.owner("ann");
    let connected = connect(&world, &owner);
    let path = format!("github/{}/repositories", connected["number"]);
    answers(&world, [(200, installations()), (201, grant())]);
    for page in 0..10 {
        let rows: Vec<_> = (1..=100).map(|n| {
            let id = 100 * page + n;
            json!({"id":id,"full_name":format!("team/repo-{id}"),"private":true,"default_branch":"main","pushed_at":null})
        }).collect();
        answers(
            &world,
            [(200, json!({"total_count":1001,"repositories":rows}))],
        );
    }
    let shown = world.ok("GET", &path, &owner, &Value::Null);
    assert_eq!(shown["repositories"].as_array().unwrap().len(), 1000);
    assert_eq!(shown["more"], true);
    assert!(!world
        .telegram
        .calls()
        .iter()
        .any(|(_, input)| input.contains("page=11")));
    answers(
        &world,
        [
            (200, installations()),
            (422, json!({"message": format!("{TOKEN} {PEM} {CODE}")})),
        ],
    );
    let git = json!({"github":{"connection":connected["number"],"repository":123}});
    let denied = world.send(
        "POST",
        "apps/git",
        Some(&owner.token),
        &json!({"name":"blog","git":git}).to_string(),
    );
    assert_eq!(denied.status, 409);
    assert!(denied.body.contains("App installation"));
    assert!(
        !denied.body.contains(TOKEN)
            && !denied.body.contains(CODE)
            && !denied.body.contains("BEGIN RSA")
    );
}

#[test]
fn renewal_replaces_only_the_credential_and_waits_until_it_is_due() {
    let world = World::empty();
    let owner = world.owner("ann");
    let connected = connect(&world, &owner);
    answers(&world, [(200, installations()), (201, grant())]);
    let made = world.ok(
        "POST",
        "apps/git",
        &owner,
        &json!({
            "name":"blog","git":{"github":{"connection":connected["number"],"repository":123}}
        }),
    );
    let number = crate::store::Number(made["number"].as_i64().unwrap());
    let stack = world
        .accounts
        .app_of_code(number)
        .map_err(|error| error.message)
        .unwrap();
    let folder = crate::history::folder(&stack);
    let config = std::fs::read_to_string(folder.join("git.json")).unwrap();
    let machine = world.accounts.messenger.as_ref();
    let source = crate::git::Source::of(&stack, machine).unwrap().unwrap();
    let calls = world.telegram.calls().len();
    world
        .accounts
        .renew_github(&stack, &source, machine, Need::Build)
        .unwrap();
    assert_eq!(world.telegram.calls().len(), calls);

    world.pass(11 * 60);
    world
        .accounts
        .renew_github(&stack, &source, machine, Need::Look)
        .unwrap();
    assert_eq!(world.telegram.calls().len(), calls);
    let mut next = grant();
    next["token"] = json!("invented replacement token");
    next["expires_at"] = json!("2027-01-15T09:11:00Z");
    answers(&world, [(200, installations()), (201, next)]);
    world
        .accounts
        .renew_github(&stack, &source, machine, Need::Build)
        .unwrap();
    assert_eq!(world.telegram.calls().len(), calls + 2);
    assert_eq!(
        std::fs::read_to_string(folder.join("git.secret")).unwrap(),
        "invented replacement token"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("git.json")).unwrap(),
        config
    );
}

#[test]
fn registration_and_removal_ask_for_a_fresh_password() {
    let world = World::empty();
    let owner = world.owner("ann");
    world.pass(10 * 60);
    for (method, path, body) in [
        ("POST", "github/begin", begin_body().to_string()),
        (
            "POST",
            "github/finish",
            json!({"code":CODE,"state":"invented"}).to_string(),
        ),
        ("DELETE", "github/1", String::new()),
    ] {
        let refused = world.send(method, path, Some(&owner.token), &body);
        assert_eq!(refused.status, 403);
        assert_eq!(refused.json(), json!({"needs":"confirm"}));
    }
    assert_eq!(world.telegram.calls().len(), 0);
}

#[test]
fn an_app_off_the_list_keeps_its_files_and_holds_no_connection() {
    let world = World::empty();
    let owner = world.owner("ann");
    let connected = connect(&world, &owner);
    let connection = &connected["number"];
    answers(&world, [(200, installations()), (201, grant())]);
    let made = world.ok(
        "POST",
        "apps/git",
        &owner,
        &json!({
            "name":"blog","git":{"github":{"connection":connection,"repository":123}}
        }),
    );
    let number = crate::store::Number(made["number"].as_i64().unwrap());
    let stack = world
        .accounts
        .app_of_code(number)
        .map_err(|error| error.message)
        .unwrap();
    let folder = crate::history::folder(&stack);
    world.ok("DELETE", &format!("stacks/{number}"), &owner, &Value::Null);
    assert!(folder.join("git.json").exists());
    world.ok(
        "DELETE",
        &format!("github/{connection}"),
        &owner,
        &Value::Null,
    );
}
