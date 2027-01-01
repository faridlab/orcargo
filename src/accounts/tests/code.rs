//! An app from a zip file: what is taken in, from whom, and what begins with it.

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::{send_kind, Member, Reply, World};
use crate::accounts::Accounts;
use crate::asker::{Asker, Role};
use crate::build;
use crate::job::Jobs;
use crate::machine::Local;
use crate::panel::{Panel, Sent};
use crate::people::Moment;
use crate::stacks;
use crate::store::Number;
use crate::unzip::tests::zipped;
use crate::uploads;
use crate::version::Version;

const ZIP: &str = "application/zip";

fn upload(world: &World, who: &Member, bytes: &[u8]) -> Reply {
    let port = world.server.port;
    send_kind(port, "POST", "uploads", Some(&who.token), ZIP, bytes)
}

fn stacks_of(accounts: &Accounts) -> Vec<stacks::Listed> {
    accounts.with(|store| stacks::listed(store)).unwrap()
}

#[test]
fn a_file_far_larger_than_any_other_request_becomes_an_app_that_is_built() {
    let world = World::empty();
    let ann = world.owner("ann");
    // Random, so that it does not become small.
    let mut noise = vec![0; 200_000];
    getrandom::fill(&mut noise).unwrap();
    let noise = data_encoding::HEXLOWER.encode(&noise);
    let bytes = zipped(&[("Dockerfile", "FROM scratch"), ("noise", &noise)]);
    assert!(bytes.len() > 100_000);
    let reply = upload(&world, &ann, &bytes);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let id = reply.json()["upload"].clone();

    // A name that is not right costs no second sending.
    let wrong = json!({ "name": "", "upload": id }).to_string();
    assert_eq!(
        world
            .send("POST", "apps/code", Some(&ann.token), &wrong)
            .status,
        400
    );
    let wrong_file = json!({ "name": "blog", "upload": id, "file": "bad\n.zip" });
    assert_eq!(
        world
            .send(
                "POST",
                "apps/code",
                Some(&ann.token),
                &wrong_file.to_string()
            )
            .status,
        400
    );
    let body = json!({ "name": "blog", "upload": id, "file": "some/folder/blog.zip" });
    let made = world.ok("POST", "apps/code", &ann, &body);
    let apps = stacks_of(&world.accounts);
    let stack = apps[0].stack.as_ref().unwrap();
    assert_eq!(made["number"], json!(apps[0].number));
    let job = Jobs::of(stack).read(made["id"].as_u64().unwrap()).unwrap();
    let version: Version = job.title.strip_prefix("Build ").unwrap().parse().unwrap();
    assert_eq!(
        std::fs::read(build::zip_file(stack, &version)).unwrap(),
        bytes
    );

    // It was used, so there is no second app of it.
    let again = world.send("POST", "apps/code", Some(&ann.token), &body.to_string());
    assert_eq!(again.status, 410, "{}", again.body);
    assert_eq!(stacks_of(&world.accounts).len(), 1);
}

#[test]
fn a_file_is_taken_only_as_a_zip_file_and_from_an_owner() {
    let world = World::empty();
    let ann = world.owner("ann");
    let adam = world.add(&ann, "adam", Role::Admin);
    assert_eq!(upload(&world, &adam, b"PK").status, 403);
    assert_eq!(upload(&world, &ann, b"<html>").status, 400);
    let port = world.server.port;
    for kind in ["application/json", "text/plain", "multipart/form-data"] {
        let reply = send_kind(port, "POST", "uploads", Some(&ann.token), kind, b"PK");
        assert_eq!(reply.status, 415, "{kind}");
    }
    // Nobody else's file, and no path.
    let id = upload(&world, &ann, b"PK").json()["upload"].clone();
    let bob = world.add(&ann, "bob", Role::Owner);
    for (who, id) in [(&bob, id), (&ann, json!("../../panel"))] {
        let body = json!({ "name": "blog", "upload": id }).to_string();
        let reply = world.send("POST", "apps/code", Some(&who.token), &body);
        assert_eq!(reply.status, 410, "{}", reply.body);
    }
    assert!(stacks_of(&world.accounts).is_empty());
}

#[test]
fn only_the_address_for_files_takes_a_large_request() {
    let world = World::empty();
    let ann = world.owner("ann");
    let ask = |path: &str, kind: &str, bearer: &str, said: u64| {
        let mut stream = TcpStream::connect(("127.0.0.1", world.server.port)).unwrap();
        write!(
            stream,
            "POST /api/v1/{path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {bearer}\r\n\
             Content-Type: {kind}\r\nContent-Length: {said}\r\n\r\n"
        )
        .unwrap();
        stream
    };
    let answer = |mut stream: TcpStream| {
        let mut answer = String::new();
        // The connection may be closed in the middle of what is still sent.
        drop(stream.read_to_string(&mut answer));
        answer
    };
    assert_eq!(
        answer(ask("apps/code", "application/json", &ann.token, 100_000)),
        ""
    );
    assert_eq!(answer(ask("uploads", ZIP, &ann.token, 300_000_000)), "");
    // Who is not known is refused before a byte of the file is read.
    let stranger = answer(ask("uploads", ZIP, "nonsense", 100_000));
    assert!(stranger.starts_with("HTTP/1.1 401"), "{stranger}");

    // One at a time; one that breaks off leaves nothing and makes room.
    let folder = world.folder.data().join("uploads");
    let mut first = ask("uploads", ZIP, &ann.token, 100_000);
    first.write_all(b"PK and some").unwrap();
    while std::fs::read_dir(&folder).map_or(0, Iterator::count) == 0 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(upload(&world, &ann, b"PK").status, 503);
    drop(first);
    while std::fs::read_dir(&folder).unwrap().count() > 0 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    while upload(&world, &ann, b"PK").status == 503 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_new_version_is_built_only_for_an_app_from_code() {
    let world = World::empty();
    let ann = world.owner("ann");
    world.ok(
        "POST",
        "apps/image",
        &ann,
        &json!({ "name": "site", "image": "nginx:1.28" }),
    );
    let data = world.folder.data();
    let machine = Local::new(data.clone());
    let one: Version = "20261230-100000".parse().unwrap();
    let name = crate::apps::Name::parse("blog".to_owned()).unwrap();
    let blog = world
        .accounts
        .with(|store| {
            build::make(
                store,
                &machine,
                name,
                &one,
                &crate::code_app::Entries::default(),
                None,
                Moment(0),
                |_| Ok(()),
            )
        })
        .unwrap();
    let begun = Arc::new(Mutex::new(Vec::new()));
    let theirs = begun.clone();
    let panel = Panel::listed(
        stacks_of(&world.accounts),
        &|stack| Local::new(stack.folder.clone()),
        Box::new(move |_, _, order, file| {
            // Held as by the program that builds.
            theirs.lock().unwrap().push((order.to_owned(), file));
            Ok(())
        }),
    );
    let who = Asker::Person {
        id: ann.id,
        name: "ann".to_owned(),
    };
    let ask = |number, version: &str, name| {
        let version = version.parse().unwrap();
        let file = Sent::File {
            claim: Box::new(|to| {
                std::fs::write(to, "PK").unwrap();
                Ok(())
            }),
            name,
        };
        panel.build_app(number, &who, version, file)
    };
    assert_eq!(
        ask(Number(1), "2", None).unwrap_err().status,
        409,
        "from an image"
    );
    assert_eq!(ask(Number(9), "2", None).unwrap_err().status, 404);
    // Another build does not wait for the first one to end; everything else does.
    ask(blog.number, "20261230-100001", None).unwrap();
    let name = crate::build_source::ZipName::from_request("folder/blog.zip").unwrap();
    ask(blog.number, "20261230-100002", Some(name)).unwrap();
    let orders: Vec<_> = begun
        .lock()
        .unwrap()
        .iter()
        .map(|(order, _)| order.clone())
        .collect();
    assert_eq!(
        orders,
        [
            r#"{"do":"build","version":"20261230-100001"}"#,
            r#"{"do":"build","version":"20261230-100002","file":"blog.zip"}"#
        ]
    );
    let stack = blog.stack.unwrap();
    assert!(
        crate::watch::first_build(&stack, &machine),
        "nobody is told that it does not run"
    );
    begun.lock().unwrap().clear();
    assert!(!crate::watch::first_build(&stack, &machine));
}

#[test]
fn a_file_that_was_never_used_goes_when_the_panel_starts() {
    let world = World::empty();
    let ann = world.owner("ann");
    let id = upload(&world, &ann, b"PK").json()["upload"]
        .as_str()
        .unwrap()
        .to_owned();
    let data = world.folder.data();
    uploads::check(&data, ann.id, &id).unwrap();
    world.accounts.start(false).unwrap();
    assert!(uploads::check(&data, ann.id, &id).is_err());
}
