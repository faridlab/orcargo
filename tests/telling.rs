//! Signed webhook delivery through curl to a receiver on this machine.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a panic here reports a failed rehearsal"
)]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use orcargo::machine::Local;
use orcargo::secret::Secret;
use orcargo::watch::Watcher;
use orcargo::webhook::signature::Check;

const TOKEN: &str = "whsec_ZXhhbXBsZS1zaWduaW5nLWtleQ==";
const LIMIT: Duration = Duration::from_secs(5);

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn accept(listener: &TcpListener) -> TcpStream {
    let until = Instant::now() + LIMIT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_read_timeout(Some(LIMIT)).unwrap();
                stream.set_write_timeout(Some(LIMIT)).unwrap();
                return stream;
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("the webhook did not connect: {error}"),
        }
    }
}

fn receive(socket: TcpStream, response: &str) {
    let mut input = BufReader::new(socket);
    let mut first = String::new();
    input.read_line(&mut first).unwrap();
    assert_eq!(first, "POST /hook HTTP/1.1\r\n");
    let mut headers = std::collections::BTreeMap::new();
    loop {
        let mut line = String::new();
        assert_ne!(input.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let header = |name: &str| headers.get(name).map(String::as_str);
    assert_eq!(header("content-type"), Some("application/json"));
    let length: usize = header("content-length").unwrap().parse().unwrap();
    assert!(length <= 4096);
    let mut body = vec![0; length];
    input.read_exact(&mut body).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let id = header("webhook-id").unwrap();
    assert_eq!(json["id"].as_str(), Some(id));
    assert_eq!(id.len(), 32);
    assert_eq!(json["kind"], "test");
    assert_eq!(
        json["text"],
        "shop production: This is a test. Alerts arrive here."
    );
    let timestamp: u64 = header("webhook-timestamp").unwrap().parse().unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!(timestamp.abs_diff(now) < 60);
    let secret = Secret::from(TOKEN.as_bytes().to_vec());
    let mut check = Check::begin(&secret, header, now).unwrap();
    check.read(&body);
    assert!(check.is_right());
    input.get_mut().write_all(response.as_bytes()).unwrap();
}

#[test]
fn real_curl_sends_signed_json_and_does_not_follow_a_redirect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let folder =
        Folder(std::env::temp_dir().join(format!("orcargo-telling-{}-{port}", std::process::id())));
    std::fs::create_dir(&folder.0).unwrap();
    let settings = folder.0.join("orcargo.yaml");
    std::fs::write(
        &settings,
        "version: 1
name: shop
environments:
  production:
    compose_file: compose.yaml
    env_file: .env
    watch:
      webhook: {url_setting: HOOK_URL, secret_setting: HOOK_SECRET}
",
    )
    .unwrap();
    std::fs::write(folder.0.join("compose.yaml"), "services: {}\n").unwrap();
    std::fs::write(
        folder.0.join(".env"),
        format!("HOOK_URL=http://127.0.0.1:{port}/hook\nHOOK_SECRET={TOKEN}\n"),
    )
    .unwrap();
    let stack = orcargo::config::load(&settings, None).unwrap();
    let machine = Local::new(folder.0.clone());
    let watcher = Watcher::new(&stack, &machine).unwrap();
    let receiver = listener.try_clone().unwrap();
    let thread = std::thread::spawn(move || {
        receive(
            accept(&receiver),
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
        receive(accept(&receiver), &format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/again\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    });
    let first = watcher.test().unwrap();
    let redirected = watcher.test().unwrap();
    thread.join().unwrap();
    assert_eq!(first.len(), 1);
    assert!(first.iter().all(orcargo::watch::TestDelivery::sent));
    assert_eq!(
        redirected
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["webhook: not sent: redirected (status 302)"]
    );
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
}
