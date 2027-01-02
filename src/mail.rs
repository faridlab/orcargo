//! SMTP address rules and delivery through curl.

use std::fmt;
use std::time::Duration;

use thiserror::Error;

use crate::machine::{Machine, RunError};
use crate::notice::printable;
use crate::secret::Secret;
use crate::telegram::quoted;
use crate::time::{civil_date, MONTHS};

/// A mail server and the addresses it sends between.
pub(crate) struct Post {
    server: String,
    tls: bool,
    login: Option<(String, Secret)>,
    from: String,
    to: Vec<String>,
}

impl fmt::Debug for Post {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Post([hidden])")
    }
}

/// Which mail setting cannot be used.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum NotAPost {
    /// An invalid server address.
    #[error("the mail server address is not valid")]
    Server,
    /// An incomplete or invalid login.
    #[error("the mail login is not valid")]
    Login,
    /// An invalid sender address.
    #[error("the sender address is not valid")]
    From,
    /// An invalid recipient list.
    #[error("the recipient list needs one to five distinct valid addresses")]
    To,
}

/// Why a mail delivery failed.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum MailNotSent {
    /// Curl is missing.
    #[error("curl is not installed")]
    NoCurl,
    /// Curl does not support SMTP.
    #[error("curl does not support SMTP")]
    NoSmtp,
    /// The server did not accept the login.
    #[error("wrong login")]
    WrongLogin,
    /// A TLS connection could not be made.
    #[error("no TLS")]
    NoTls,
    /// The server could not be reached.
    #[error("no answer")]
    NoNetwork,
    /// The delivery was not accepted.
    #[error("mail refused")]
    Refused,
}

impl MailNotSent {
    /// The reason for a failed test.
    #[must_use]
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::NoCurl => "no_curl",
            Self::NoSmtp => "no_smtp",
            Self::WrongLogin => "wrong_login",
            Self::NoTls => "no_tls",
            Self::NoNetwork => "no_network",
            Self::Refused => "refused",
        }
    }

    fn from_stderr(stderr: &str) -> Self {
        let number = stderr.lines().find_map(|line| {
            let (number, _) = line.strip_prefix("curl: (")?.split_once(')')?;
            number.parse::<u16>().ok()
        });
        match number {
            Some(1) => Self::NoSmtp,
            Some(67) => Self::WrongLogin,
            Some(6 | 7 | 28) => Self::NoNetwork,
            Some(35 | 60 | 64) => Self::NoTls,
            _ => Self::Refused,
        }
    }
}

/// A batch of alert lines from one look.
pub(crate) struct Mail<'a> {
    /// Stack and environment.
    pub(crate) title: &'a str,
    /// The words of the alerts.
    pub(crate) lines: &'a [String],
    /// The moment of the look.
    pub(crate) time: u64,
    /// The stable identifier of the batch.
    pub(crate) id: &'a str,
}

/// Splits an env setting into recipient addresses.
#[must_use]
pub(crate) fn recipients(text: &str) -> Vec<&str> {
    text.split(',').map(str::trim).collect()
}

impl Post {
    /// Checks the mail settings and keeps the login private.
    ///
    /// # Errors
    /// When a mail setting is invalid.
    pub(crate) fn new(
        server: &str,
        user: Option<&str>,
        password: Option<&str>,
        from: &str,
        to: &[&str],
    ) -> Result<Self, NotAPost> {
        let (scheme, authority) = server.split_once("://").ok_or(NotAPost::Server)?;
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(host, port)| (host, Some(port)));
        if !matches!(scheme, "smtp" | "smtps")
            || !hostname(host)
            || port.is_some_and(|port| {
                !port.bytes().all(|byte| byte.is_ascii_digit())
                    || port.parse::<std::num::NonZeroU16>().is_err()
            })
        {
            return Err(NotAPost::Server);
        }
        let loopback = scheme == "smtp" && host == "127.0.0.1";
        let login = match (user, password) {
            (None, None) => None,
            (Some(user), Some(password)) if !loopback && valid_login(user, password) => {
                Some((user.to_owned(), password.as_bytes().to_vec().into()))
            }
            _ => return Err(NotAPost::Login),
        };
        if !address(from) {
            return Err(NotAPost::From);
        }
        if !(1..=5).contains(&to.len()) {
            return Err(NotAPost::To);
        }
        let mut unique = Vec::with_capacity(to.len());
        for &recipient in to {
            if !address(recipient)
                || unique
                    .iter()
                    .any(|other: &String| same_address(other, recipient))
            {
                return Err(NotAPost::To);
            }
            unique.push(recipient.to_owned());
        }
        Ok(Self {
            server: server.to_owned(),
            tls: scheme == "smtp" && !loopback,
            login,
            from: from.to_owned(),
            to: unique,
        })
    }

    /// Sends a mail with its server, addresses and login in curl's input.
    ///
    /// # Errors
    /// When curl cannot start or the mail cannot be sent.
    pub(crate) fn send(&self, machine: &dyn Machine, mail: &Mail<'_>) -> Result<(), MailNotSent> {
        let request = self.request(mail)?;
        let args = [
            "--disable",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "5",
            "--max-time",
            "20",
            "--proto",
            "=smtp,smtps",
            "--config",
            "-",
        ];
        let output = machine
            .feed("curl", &args, &request, Duration::from_secs(25))
            .map_err(|error| match error {
                RunError::Missing(_) => MailNotSent::NoCurl,
                _ => MailNotSent::NoNetwork,
            })?;
        if output.success {
            Ok(())
        } else {
            Err(MailNotSent::from_stderr(&output.stderr))
        }
    }

    fn request(&self, mail: &Mail<'_>) -> Result<String, MailNotSent> {
        let (_, domain) = self.from.split_once('@').ok_or(MailNotSent::Refused)?;
        if mail.id.is_empty()
            || !mail
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(MailNotSent::Refused);
        }
        let mut request = String::new();
        setting(&mut request, "url", &format!("{}/orcargo", self.server));
        if self.tls {
            request.push_str("ssl-reqd\n");
        }
        setting(&mut request, "mail-from", &self.from);
        for to in &self.to {
            setting(&mut request, "mail-rcpt", to);
        }
        if let Some((user, password)) = &self.login {
            let password =
                std::str::from_utf8(password.expose()).map_err(|_| MailNotSent::WrongLogin)?;
            setting(&mut request, "user", &format!("{user}:{password}"));
        }
        for header in [
            format!("From: Orcargo <{}>", self.from),
            format!("To: {}", self.to.join(", ")),
            format!("Subject: {}", mail.subject()),
            format!("Date: {}", date(mail.time)),
            format!("Message-ID: <{}.orcargo@{domain}>", mail.id),
            "Auto-Submitted: auto-generated".to_owned(),
        ] {
            setting(&mut request, "header", &header);
        }
        setting(&mut request, "form-string", &mail.body());
        Ok(request)
    }
}

impl Mail<'_> {
    fn subject(&self) -> String {
        let first = self.lines.first().map_or("", String::as_str);
        let more = if self.lines.len() > 1 {
            format!(" (+{} more)", self.lines.len() - 1)
        } else {
            String::new()
        };
        printable(&format!("[orcargo] {}: {first}{more}", self.title))
            .take(120)
            .collect()
    }

    fn body(&self) -> String {
        let mut body = String::from("=");
        body.extend(printable(self.title));
        for line in self.lines {
            body.push_str("\r\n");
            body.extend(printable(line));
        }
        body.push_str("\r\n\r\norcargo status, or the page of the panel, says why.");
        body
    }
}

fn setting(request: &mut String, name: &str, value: &str) {
    request.push_str(name);
    request.push_str(" = ");
    request.push_str(&quoted(value));
    request.push('\n');
}

fn hostname(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
}

fn address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    address.len() <= 254
        && (1..=64).contains(&local.len())
        && local.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-')
        })
        && domain.len() <= 255
        && domain.contains('.')
        && hostname(domain)
}

fn same_address(one: &str, other: &str) -> bool {
    match (one.split_once('@'), other.split_once('@')) {
        (Some((local, domain)), Some((other_local, other_domain))) => {
            local == other_local && domain.eq_ignore_ascii_case(other_domain)
        }
        _ => false,
    }
}

fn valid_login(user: &str, password: &str) -> bool {
    (1..=128).contains(&user.len())
        && user
            .bytes()
            .all(|byte| byte != b':' && (byte == b' ' || byte.is_ascii_graphic()))
        && !password.is_empty()
        && password.chars().take(257).count() <= 256
        && !password.chars().any(char::is_control)
}

fn date(time: u64) -> String {
    let (year, month, day) = civil_date(time);
    let month = usize::try_from(month - 1)
        .ok()
        .and_then(|i| MONTHS.get(i))
        .copied()
        .unwrap_or_default();
    let rest = time % 86_400;
    format!(
        "{day:02} {month} {year:04} {:02}:{:02}:{:02} +0000",
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alert_webhook::tests::Curl;
    use crate::machine::Output;

    const FROM: &str = "alerts@example.com";
    const TO: [&str; 2] = ["ann@example.com", "bob@example.com"];
    const SERVER: &str = "smtps://mail.example.com";
    const USER: &str = "example mail user";
    const PASSWORD: &str = "invented mail password";
    const TIME: u64 = 1_798_884_000;

    #[test]
    fn only_remote_starttls_uses_the_explicit_tls_requirement() {
        let mail = Mail {
            title: "shop production",
            lines: &[],
            time: TIME,
            id: "example-id",
        };
        for (server, expected) in [
            (SERVER, false),
            ("smtp://mail.example.com:587", true),
            ("smtp://127.0.0.1:2525", false),
        ] {
            let post = Post::new(server, None, None, FROM, &TO).unwrap();
            let request = post.request(&mail).unwrap();
            assert!(request.contains(&format!("url = \"{server}/orcargo\"")));
            assert_eq!(request.lines().any(|line| line == "ssl-reqd"), expected);
        }
        assert_eq!(
            Post::new("smtp://127.0.0.1", Some(USER), Some(PASSWORD), FROM, &TO).unwrap_err(),
            NotAPost::Login
        );
    }

    #[test]
    fn request_has_only_the_expected_headers_and_recipients() {
        let post = Post::new(SERVER, Some(USER), Some(PASSWORD), FROM, &TO).unwrap();
        let lines = [
            "Problem: app\r\nBcc: eve@example.com".to_owned(),
            "Problem: disk".to_owned(),
        ];
        let mail = Mail {
            title: "shop\r\nBcc: eve@example.com",
            lines: &lines,
            time: TIME,
            id: "example-id",
        };
        let machine = Curl(&|args, input, limit| {
            assert_eq!(limit, Duration::from_secs(25));
            assert_eq!(
                args,
                [
                    "--disable",
                    "--silent",
                    "--show-error",
                    "--connect-timeout",
                    "5",
                    "--max-time",
                    "20",
                    "--proto",
                    "=smtp,smtps",
                    "--config",
                    "-"
                ]
            );
            for private in [SERVER, USER, PASSWORD, FROM, TO[0], TO[1]] {
                assert!(!args.iter().any(|arg| arg.contains(private)));
            }
            assert!(input.contains(&format!("user = \"{USER}:{PASSWORD}\"")));
            let headers: Vec<_> = input
                .lines()
                .filter(|line| line.starts_with("header = "))
                .collect();
            assert_eq!(
                headers,
                [
                    r#"header = "From: Orcargo <alerts@example.com>""#,
                    r#"header = "To: ann@example.com, bob@example.com""#,
                    r#"header = "Subject: [orcargo] shop??Bcc: eve@example.com: Problem: app??Bcc: eve@example.com (+1 more)""#,
                    r#"header = "Date: 02 Jan 2027 10:00:00 +0000""#,
                    r#"header = "Message-ID: <example-id.orcargo@example.com>""#,
                    r#"header = "Auto-Submitted: auto-generated""#,
                ]
            );
            let recipients: Vec<_> = input
                .lines()
                .filter(|line| line.starts_with("mail-rcpt = "))
                .collect();
            assert_eq!(
                recipients,
                [
                    r#"mail-rcpt = "ann@example.com""#,
                    r#"mail-rcpt = "bob@example.com""#
                ]
            );
            assert!(input.contains(r#"form-string = "=shop??Bcc: eve@example.com\r\nProblem: app??Bcc: eve@example.com\r\nProblem: disk\r\n\r\norcargo status, or the page of the panel, says why.""#));
            Ok(Output {
                success: true,
                ..Output::default()
            })
        });
        assert_eq!(post.send(&machine, &mail), Ok(()));
        assert_eq!(format!("{post:?}"), "Post([hidden])");
    }

    #[test]
    fn subject_length_is_bounded_and_the_date_is_utc() {
        let title = "x".repeat(500);
        let mail = Mail {
            title: &title,
            lines: &[],
            time: TIME,
            id: "example-id",
        };
        assert_eq!(mail.subject().len(), 120);
        assert_eq!(date(TIME), "02 Jan 2027 10:00:00 +0000");
        assert_eq!(date(0), "01 Jan 1970 00:00:00 +0000");
    }

    #[test]
    fn accepts_only_the_mail_setting_forms() {
        for bad in [
            "a b@example.com",
            "<a@example.com",
            "a@example.com>",
            "a,b@example.com",
            "a\"b@example.com",
            "a\tb@example.com",
            "a@example",
            "a@b@example.com",
            &format!("{}@example.com", "x".repeat(65)),
        ] {
            assert_eq!(
                Post::new(SERVER, None, None, bad, &TO).unwrap_err(),
                NotAPost::From
            );
            assert_eq!(
                Post::new(SERVER, None, None, FROM, &[bad]).unwrap_err(),
                NotAPost::To
            );
        }
        for bad in [
            &[][..],
            &[
                "a@example.com",
                "b@example.com",
                "c@example.com",
                "d@example.com",
                "e@example.com",
                "f@example.com",
            ],
            &["ann@example.com", "ann@EXAMPLE.COM"],
        ] {
            assert_eq!(
                Post::new(SERVER, None, None, FROM, bad).unwrap_err(),
                NotAPost::To
            );
        }
        for bad in [
            "http://mail.example.com",
            "smtp://mail.example.com/",
            "smtp://a@mail.example.com",
            "smtp://mail.example.com:0",
        ] {
            assert_eq!(
                Post::new(bad, None, None, FROM, &TO).unwrap_err(),
                NotAPost::Server
            );
        }
        for (user, password) in [
            (Some(USER), None),
            (None, Some(PASSWORD)),
            (Some("example:mail"), Some(PASSWORD)),
            (Some(USER), Some("password\n")),
        ] {
            assert_eq!(
                Post::new(SERVER, user, password, FROM, &TO).unwrap_err(),
                NotAPost::Login
            );
        }
        assert_eq!(recipients(" ann@example.com, bob@example.com "), TO);
    }

    #[test]
    fn failure_reports_only_the_curl_number_as_our_own_words() {
        let post = Post::new(SERVER, None, None, FROM, &TO).unwrap();
        let mail = Mail {
            title: "shop production",
            lines: &[],
            time: TIME,
            id: "example-id",
        };
        for (number, word) in [
            (1, "no_smtp"),
            (67, "wrong_login"),
            (6, "no_network"),
            (7, "no_network"),
            (28, "no_network"),
            (35, "no_tls"),
            (60, "no_tls"),
            (64, "no_tls"),
            (99, "refused"),
        ] {
            let machine = Curl(&|_, _, _| {
                Ok(Output {
                    stderr: format!("curl: ({number}) invented reply"),
                    ..Output::default()
                })
            });
            let error = post.send(&machine, &mail).unwrap_err();
            assert_eq!(error.word(), word);
            assert!(!error.to_string().contains("invented reply"));
        }
        let missing = Curl(&|_, _, _| Err(RunError::Missing("curl".to_owned())));
        assert_eq!(post.send(&missing, &mail).unwrap_err().word(), "no_curl");
        let slow = Curl(&|_, _, limit| {
            Err(RunError::TooSlow {
                program: "curl".to_owned(),
                limit,
            })
        });
        assert_eq!(post.send(&slow, &mail), Err(MailNotSent::NoNetwork));
    }

    fn smtp_socket(listener: &std::net::TcpListener) -> std::net::TcpStream {
        let start = std::time::Instant::now();
        let limit = Duration::from_secs(5);
        loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    // On some systems the socket inherits this from the listener.
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(limit)).unwrap();
                    socket.set_write_timeout(Some(limit)).unwrap();
                    return socket;
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && start.elapsed() < limit =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("curl did not connect: {error}"),
            }
        }
    }

    fn receive_mail(socket: std::net::TcpStream) -> (Vec<String>, String) {
        use std::io::{BufRead as _, BufReader, Write as _};

        let mut input = BufReader::new(socket);
        input
            .get_mut()
            .write_all(b"220 mail.example.com ready\r\n")
            .unwrap();
        let mut recipients = Vec::new();
        let mut message = String::new();
        let mut received_data = false;
        loop {
            let mut line = String::new();
            assert_ne!(input.read_line(&mut line).unwrap(), 0);
            assert!(line.ends_with("\r\n"));
            let answer = if line == "DATA\r\n" {
                assert!(!received_data);
                received_data = true;
                input
                    .get_mut()
                    .write_all(b"354 send the message\r\n")
                    .unwrap();
                loop {
                    let mut data = String::new();
                    assert_ne!(input.read_line(&mut data).unwrap(), 0);
                    assert!(data.ends_with("\r\n"));
                    if data == ".\r\n" {
                        break;
                    }
                    message.push_str(&data);
                }
                "250 accepted\r\n"
            } else if line == "QUIT\r\n" {
                input.get_mut().write_all(b"221 closing\r\n").unwrap();
                return (recipients, message);
            } else if let Some(address) = line.strip_prefix("RCPT TO:") {
                recipients.push(address.trim().to_owned());
                "250 recipient accepted\r\n"
            } else if line == "EHLO orcargo\r\n" || line == "MAIL FROM:<alerts@example.com>\r\n" {
                "250 accepted\r\n"
            } else {
                panic!("unexpected SMTP command: {line:?}");
            };
            input.get_mut().write_all(answer.as_bytes()).unwrap();
        }
    }

    fn inspect_mail(wire: &str) -> (String, String) {
        let (head, parts) = wire.split_once("\r\n\r\n").unwrap();
        let mut headers = std::collections::BTreeMap::new();
        for header in head.lines().filter(|line| !line.starts_with([' ', '\t'])) {
            let (name, value) = header.split_once(':').unwrap();
            assert!(headers
                .insert(name.to_ascii_lowercase(), value.trim())
                .is_none());
        }
        let names: Vec<_> = headers.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "auto-submitted",
                "content-type",
                "date",
                "from",
                "message-id",
                "mime-version",
                "subject",
                "to"
            ]
        );
        assert_eq!(headers["from"], "Orcargo <alerts@example.com>");
        assert_eq!(headers["to"], "ann@example.com, bob@example.com");
        assert_eq!(
            headers["subject"],
            "[orcargo] shop??Bcc: eve@example.com: Problem: app (+1 more)"
        );
        assert!(headers["content-type"].starts_with("multipart/mixed"));
        let mut lines = parts.split_inclusive("\r\n");
        let boundary = lines.next().unwrap().trim_end();
        assert!(boundary.starts_with("--"));
        assert!(lines.by_ref().any(|line| line == "\r\n"));
        let text: String = lines
            .take_while(|line| !line.starts_with(boundary))
            .collect();
        assert_eq!(text, "shop??Bcc: eve@example.com\r\nProblem: app\r\nOver after 10 minutes: disk\r\n\r\norcargo status, or the page of the panel, says why.\r\n");
        (headers["message-id"].to_owned(), headers["date"].to_owned())
    }

    #[test]
    fn real_curl_sends_the_same_mail_with_exact_headers_and_recipients() {
        use crate::machine::Local;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let receiving = std::thread::spawn(move || {
            [
                receive_mail(smtp_socket(&listener)),
                receive_mail(smtp_socket(&listener)),
            ]
        });
        let post = Post::new(&format!("smtp://{address}"), None, None, FROM, &TO).unwrap();
        let machine = Local::new(std::env::temp_dir());
        let lines = [
            "Problem: app".to_owned(),
            "Over after 10 minutes: disk".to_owned(),
        ];
        let mail = Mail {
            title: "shop\r\nBcc: eve@example.com",
            lines: &lines,
            time: TIME,
            id: "example-id",
        };
        post.send(&machine, &mail).unwrap();
        post.send(&machine, &mail).unwrap();
        let [first, second] = receiving.join().unwrap();
        for (recipients, _) in [&first, &second] {
            assert!(recipients
                .iter()
                .map(String::as_str)
                .eq(["<ann@example.com>", "<bob@example.com>"]));
        }
        let headers = inspect_mail(&first.1);
        assert_eq!(inspect_mail(&second.1), headers);
        assert_eq!(headers.0, "<example-id.orcargo@example.com>");
        assert_eq!(headers.1, "02 Jan 2027 10:00:00 +0000");
    }
}
