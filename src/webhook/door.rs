//! Where the messages arrive: a socket in a folder of its own, which only the gateway gets to see. The page and the
//! API are not behind it. A message that is right wakes the app it is for; nothing else can come of one.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{oneshot, Semaphore};

use super::signature::Check;
use super::{Id, Webhook, LARGEST, PATH};
use crate::secret::Secret;

/// Whether a container can reach a socket of this machine. On a Mac containers run in a machine of their own.
pub const REACHABLE: bool = cfg!(target_os = "linux");
/// The folder in the data folder that holds the socket and nothing else.
const FOLDER: &str = "hook";
/// The name of the socket in it.
pub const SOCKET: &str = "door.sock";
/// How many messages are read at once; the others wait to be taken.
const AT_ONCE: usize = 16;
/// How long one message may take. Git servers wait ten seconds for an answer.
const LONGEST: Duration = Duration::from_secs(8);

/// What happens when a message for an app is right.
pub type Wake = Box<dyn Fn() + Send + Sync>;

struct Open {
    secret: Secret,
    wake: Wake,
}

/// Which webhooks there are now.
#[derive(Default)]
pub struct Door {
    open: Mutex<BTreeMap<Id, Arc<Open>>>,
}

/// The folder with the socket, of this data folder.
#[must_use]
pub fn folder(data: &Path) -> PathBuf {
    data.join(FOLDER)
}

/// Makes that folder. The gateway runs without the right to pass over file modes, so others may enter it; nobody
/// else gets this far, because the data folder is private.
///
/// # Errors
/// When it cannot be made.
pub fn make_folder(data: &Path) -> io::Result<PathBuf> {
    let folder = folder(data);
    match std::fs::create_dir(&folder) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    if !std::fs::symlink_metadata(&folder)?.is_dir() {
        return Err(io::Error::other(format!(
            "{} is no folder",
            folder.display()
        )));
    }
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o711))?;
    Ok(folder)
}

/// Listens on the socket of this data folder. The caller holds the data folder, so a socket that is there was left by
/// a program that ended.
fn listen(data: &Path) -> io::Result<UnixListener> {
    let socket = make_folder(data)?.join(SOCKET);
    match std::fs::remove_file(&socket) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o666))?;
    Ok(listener)
}

impl Door {
    /// From now on these webhooks are open, and no other.
    pub fn set(&self, webhooks: impl IntoIterator<Item = (Webhook, Wake)>) {
        let open = webhooks
            .into_iter()
            .map(|(Webhook { id, secret }, wake)| (id, Arc::new(Open { secret, wake })))
            .collect();
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = open;
    }

    fn find(&self, path: &str) -> Option<Arc<Open>> {
        let id = Id::read(path.strip_prefix(PATH)?)?;
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.get(&id).cloned()
    }

    /// Takes messages until `stop` is sent or dropped. `now` is the clock.
    ///
    /// # Errors
    /// When the socket cannot be made.
    pub fn serve(
        self: Arc<Self>,
        data: &Path,
        now: impl Fn() -> u64 + Send + Sync + 'static,
        stop: oneshot::Receiver<()>,
    ) -> io::Result<()> {
        let now: Arc<dyn Fn() -> u64 + Send + Sync> = Arc::new(now);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        runtime.block_on(async {
            let listener = listen(data)?;
            let places = Arc::new(Semaphore::new(AT_ONCE));
            let accept = async {
                loop {
                    // Nobody closes the places.
                    let Ok(place) = places.clone().acquire_owned().await else {
                        return;
                    };
                    let Ok((stream, _)) = listener.accept().await else {
                        // Out of file handles, for example.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    };
                    let (door, now) = (self.clone(), now.clone());
                    // A panic in a task ends that connection only.
                    tokio::spawn(async move {
                        let _place = place;
                        // One that takes too long is closed without an answer.
                        drop(tokio::time::timeout(LONGEST, connection(stream, &door, &*now)).await);
                    });
                }
            };
            tokio::select! {
                () = accept => {}
                _ = stop => {}
            }
            Ok(())
        })
    }

    /// The answer to one message. Whether it wakes the app is decided after the whole of it was read.
    async fn answer(&self, request: Request<Incoming>, now: u64) -> StatusCode {
        let Some(open) = self.find(request.uri().path()) else {
            return StatusCode::NOT_FOUND;
        };
        if request.method() != Method::POST {
            return StatusCode::METHOD_NOT_ALLOWED;
        }
        let (head, mut body) = request.into_parts();
        let header = |name: &str| head.headers.get(name)?.to_str().ok();
        let mut check = Check::begin(&open.secret, header, now);
        let mut size = 0;
        while let Some(frame) = body.frame().await {
            let Ok(frame) = frame else {
                return StatusCode::BAD_REQUEST;
            };
            let Ok(part) = frame.into_data() else {
                continue;
            };
            size += part.len();
            if size > LARGEST {
                return StatusCode::PAYLOAD_TOO_LARGE;
            }
            if let Some(check) = &mut check {
                check.read(&part);
            }
        }
        if !check.is_some_and(Check::is_right) {
            return StatusCode::UNAUTHORIZED;
        }
        (open.wake)();
        StatusCode::ACCEPTED
    }
}

async fn connection(stream: UnixStream, door: &Door, now: &(dyn Fn() -> u64 + Send + Sync)) {
    let service = service_fn(|request| async move {
        let status = door.answer(request, now()).await;
        let mut response = Response::new(Full::new(Bytes::from_static(match status {
            StatusCode::ACCEPTED => b"The Git server is asked soon.\n",
            StatusCode::UNAUTHORIZED => b"The signature is not right.\n",
            _ => b"",
        })));
        *response.status_mut() = status;
        Ok::<_, Infallible>(response)
    });
    let served = hyper::server::conn::http1::Builder::new()
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service)
        .await;
    // Whoever sent it went away; there is nobody to tell.
    drop(served);
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmac::{Hmac, KeyInit as _, Mac as _};
    use sha2::Sha256;
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixStream as Stream;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const ID: &str = "0123456789abcdef0123456789abcdef";
    const SECRET: &[u8] = b"a secret of this test";

    struct Test {
        data: PathBuf,
        woken: Arc<AtomicUsize>,
        door: Arc<Door>,
        stop: Option<oneshot::Sender<()>>,
        thread: Option<std::thread::JoinHandle<io::Result<()>>>,
    }

    impl Test {
        fn new(name: &str) -> Self {
            let data =
                std::env::temp_dir().join(format!("orcargo-door-{}-{name}", std::process::id()));
            std::fs::create_dir_all(folder(&data)).unwrap();
            // Left by a program that was ended hard.
            drop(std::os::unix::net::UnixListener::bind(folder(&data).join(SOCKET)).unwrap());
            let door = Arc::new(Door::default());
            let woken = Arc::new(AtomicUsize::new(0));
            let (stop, stopped) = oneshot::channel();
            let (theirs, there) = (door.clone(), data.clone());
            let thread = std::thread::spawn(move || theirs.serve(&there, || 0, stopped));
            let test = Self {
                data,
                woken,
                door,
                stop: Some(stop),
                thread: Some(thread),
            };
            test.open();
            test
        }

        fn open(&self) {
            let woken = self.woken.clone();
            let webhook = Webhook {
                id: Id::read(ID).unwrap(),
                secret: SECRET.to_vec().into(),
            };
            let wake: Wake = Box::new(move || {
                woken.fetch_add(1, Ordering::SeqCst);
            });
            self.door.set([(webhook, wake)]);
        }

        /// The status of the answer; nothing when the connection was closed without one.
        fn send(&self, method: &str, path: &str, signature: &str, body: &[u8]) -> Option<u16> {
            let mut stream = (0..200)
                .find_map(|_| {
                    std::thread::sleep(Duration::from_millis(5));
                    Stream::connect(folder(&self.data).join(SOCKET)).ok()
                })
                .unwrap();
            let head = format!(
                "{method} {path} HTTP/1.1\r\nHost: x\r\nX-Hub-Signature-256: {signature}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            // One that is too large is not read to its end.
            drop(stream.write_all(body));
            let mut answer = Vec::new();
            drop(stream.read_to_end(&mut answer));
            String::from_utf8_lossy(&answer)
                .split(' ')
                .nth(1)?
                .parse()
                .ok()
        }

        fn woken(&self) -> usize {
            self.woken.load(Ordering::SeqCst)
        }
    }

    impl Drop for Test {
        fn drop(&mut self) {
            drop(self.stop.take());
            if let Some(thread) = self.thread.take() {
                thread.join().unwrap().unwrap();
            }
            std::fs::remove_dir_all(&self.data).unwrap();
        }
    }

    fn signed(body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(SECRET).unwrap();
        mac.update(body);
        let bytes = mac.finalize().into_bytes();
        format!("sha256={}", data_encoding::HEXLOWER.encode(&bytes))
    }

    #[test]
    fn only_a_message_that_is_right_wakes_the_app() {
        let test = Test::new("right");
        let path = format!("{PATH}{ID}");
        let body = b"{\"ref\":\"refs/heads/main\"}";
        assert_eq!(test.send("POST", &path, &signed(body), body), Some(202));
        assert_eq!(test.woken(), 1);

        assert_eq!(test.send("POST", &path, &signed(b"other"), body), Some(401));
        assert_eq!(test.send("POST", &path, "", body), Some(401));
        assert_eq!(test.send("GET", &path, &signed(b""), b""), Some(405));
        for other in [
            "/",
            "/api/v1/stacks",
            PATH,
            &format!("{path}/"),
            &format!("{PATH}{}", ID.replace('0', "1")),
        ] {
            assert_eq!(
                test.send("POST", other, &signed(body), body),
                Some(404),
                "{other}"
            );
        }
        assert_eq!(test.woken(), 1);

        // One that was taken away is gone at once.
        test.door.set([]);
        assert_eq!(test.send("POST", &path, &signed(body), body), Some(404));
        assert_eq!(test.woken(), 1);
    }

    #[test]
    fn a_very_large_message_changes_nothing() {
        let test = Test::new("large");
        let path = format!("{PATH}{ID}");
        let most = vec![b'x'; LARGEST];
        assert_eq!(test.send("POST", &path, &signed(&most), &most), Some(202));
        let more = vec![b'x'; LARGEST + 1];
        let answer = test.send("POST", &path, &signed(&more), &more);
        // The answer can be lost when the connection closes while the rest is still being sent.
        assert!(matches!(answer, None | Some(413)), "{answer:?}");
        assert_eq!(test.woken(), 1);
    }

    #[test]
    fn others_may_enter_the_folder_and_nothing_more() {
        let test = Test::new("modes");
        test.send("GET", "/", "", b"");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder(&test.data)), 0o711);
        assert_eq!(mode(&folder(&test.data).join(SOCKET)), 0o666);
    }
}
