//! Address rules and delivery for signed alert webhooks.

use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use data_encoding::BASE64;
use thiserror::Error;

use crate::machine::{Machine, RunError};
use crate::secret::Secret;
use crate::telegram::quoted;
use crate::webhook::signature;

const LOOPBACK: &str = "http://127.0.0.1:";

/// Whether the panel can use this HTTPS address.
#[must_use]
pub(crate) fn public_only(url: &str) -> bool {
    if !allowed_url(url) {
        return false;
    }
    https_host(url).is_some_and(|host| {
        let host = host.strip_suffix('.').unwrap_or(host);
        host.parse::<IpAddr>()
            .map_or_else(|_| public_name(host), public_ip)
    })
}

fn https_host(url: &str) -> Option<&str> {
    let authority = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, port) = bracketed.split_once(']')?;
        let host = host.split_once('%').map_or(host, |(address, _)| address);
        return ((port.is_empty() || port.starts_with(':')) && host.parse::<IpAddr>().is_ok())
            .then_some(host);
    }
    let (host, port) = authority
        .split_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port)));
    if port.is_some_and(|port| port.parse::<std::num::NonZeroU16>().is_err()) {
        return None;
    }
    Some(host)
}

fn public_name(host: &str) -> bool {
    let Some((_, last)) = host.rsplit_once('.') else {
        return false;
    };
    !last.bytes().all(|byte| byte.is_ascii_digit())
        && !last.starts_with("0x")
        && !last.starts_with("0X")
        && !last.eq_ignore_ascii_case("localhost")
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified())
        }
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let [first, ..] = ip.segments();
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.to_ipv4().is_some()
        || first & 0xfe00 == 0xfc00
        || first & 0xffc0 == 0xfe80)
}

/// A receiver with an address and a signing secret.
pub(crate) struct Receiver {
    url: String,
    secret: Secret,
}

impl fmt::Debug for Receiver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Receiver([hidden])")
    }
}

/// Why a webhook receiver cannot be set.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum NotAReceiver {
    /// The address does not meet the address rule.
    #[error("the webhook address is not allowed")]
    Url,
    /// The secret cannot be used for signing.
    #[error("the webhook secret is not valid")]
    Secret,
}

/// Why a webhook delivery failed.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum NotSent {
    /// Curl is missing.
    #[error("curl is not installed")]
    NoCurl,
    /// The request gave no usable response.
    #[error("no answer")]
    NoAnswer,
    /// The receiver sent an HTTP redirect.
    #[error("redirected (status {0})")]
    Redirected(u16),
    /// The receiver did not accept the request.
    #[error("refused (status {0})")]
    Refused(u16),
    /// The request could not be signed.
    #[error("the secret cannot sign")]
    Unsigned,
}

impl NotSent {
    /// The reason for a failed test.
    #[must_use]
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::NoCurl => "no_curl",
            Self::NoAnswer => "no_network",
            Self::Redirected(_) => "redirected",
            Self::Refused(_) => "refused",
            Self::Unsigned => "other",
        }
    }
}

/// Makes a signing secret for a receiver.
///
/// # Errors
/// When the system cannot supply random bytes.
pub(crate) fn new_secret() -> Result<String, getrandom::Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(format!("whsec_{}", BASE64.encode(&bytes)))
}

impl Receiver {
    /// Checks the address using the caller's rule and keeps the signing secret.
    ///
    /// # Errors
    /// When the address or secret is invalid.
    pub(crate) fn new(
        url: &str,
        secret: &str,
        rule: fn(&str) -> bool,
    ) -> Result<Self, NotAReceiver> {
        if !rule(url) {
            return Err(NotAReceiver::Url);
        }
        if !(16..=256).contains(&secret.len())
            || !secret
                .bytes()
                .all(|byte| byte == b' ' || byte.is_ascii_graphic())
            || !signature::is_token(secret)
        {
            return Err(NotAReceiver::Secret);
        }
        Ok(Self {
            url: url.to_owned(),
            secret: secret.as_bytes().to_vec().into(),
        })
    }

    /// Signs and sends the body, keeping the address and signature in curl's input.
    /// The identifier is generated by the caller for use in the request header.
    ///
    /// # Errors
    /// When the request could not be signed or did not receive a successful response.
    pub(crate) fn send(&self, machine: &dyn Machine, id: &str, body: &str) -> Result<(), NotSent> {
        let time = machine.now();
        let signature =
            signature::sign(&self.secret, id, time, body.as_bytes()).ok_or(NotSent::Unsigned)?;
        let request = format!(
            "url = {}\nheader = {}\nheader = {}\nheader = {}\nheader = {}\ndata-binary = {}\n",
            quoted(&self.url),
            quoted("Content-Type: application/json"),
            quoted(&format!("webhook-id: {id}")),
            quoted(&format!("webhook-timestamp: {time}")),
            quoted(&format!("webhook-signature: {signature}")),
            quoted(body),
        );
        let protocols = if self.url.starts_with(LOOPBACK) {
            "=https,http"
        } else {
            "=https"
        };
        let args = [
            "--disable",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "5",
            "--max-time",
            "10",
            "--proto",
            protocols,
            "--noproxy",
            "127.0.0.1",
            "--globoff",
            "--max-redirs",
            "0",
            "--output",
            "/dev/null",
            "--write-out",
            "%{http_code}",
            "--config",
            "-",
        ];
        let output = machine
            .feed("curl", &args, &request, Duration::from_secs(15))
            .map_err(|error| match error {
                RunError::Missing(_) => NotSent::NoCurl,
                _ => NotSent::NoAnswer,
            })?;
        if !output.success {
            return Err(NotSent::NoAnswer);
        }
        match output.stdout.trim().parse::<u16>() {
            Ok(200..=299) => Ok(()),
            Ok(status @ 300..=399) => Err(NotSent::Redirected(status)),
            Ok(status @ 100..=599) => Err(NotSent::Refused(status)),
            _ => Err(NotSent::NoAnswer),
        }
    }
}

/// Whether the address is HTTPS or an allowed loopback HTTP address.
#[must_use]
pub(crate) fn allowed_url(url: &str) -> bool {
    if url.bytes().any(|c| !c.is_ascii_graphic()) {
        return false;
    }
    if let Some(rest) = url.strip_prefix("https://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        return !host.is_empty() && !host.contains(['@', '\\']);
    }
    let Some(rest) = url.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    let Some((port, _path)) = rest.split_once('/') else {
        return false;
    };
    port.parse::<std::num::NonZeroU16>().is_ok()
}

/// Test support for both curl senders.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::machine::Output;
    use std::io;
    use std::path::Path;

    type Feed<'a> = dyn Fn(&[&str], &str, Duration) -> Result<Output, RunError> + 'a;

    /// A machine that only accepts curl on standard input.
    pub(crate) struct Curl<'a>(
        /// The expected request and its pretend result.
        pub(crate) &'a Feed<'a>,
    );

    impl Machine for Curl<'_> {
        fn run(&self, _: &str, _: &[&str], _: Duration) -> Result<Output, RunError> {
            unreachable!()
        }

        fn feed(
            &self,
            program: &str,
            args: &[&str],
            input: &str,
            limit: Duration,
        ) -> Result<Output, RunError> {
            assert_eq!(program, "curl");
            self.0(args, input, limit)
        }

        fn step(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &mut dyn FnMut(&str),
        ) -> Result<bool, RunError> {
            unreachable!()
        }

        fn read(&self, _: &Path) -> io::Result<String> {
            unreachable!()
        }
        fn replace(&self, _: &Path, _: &str) -> io::Result<()> {
            unreachable!()
        }
        fn create(&self, _: &Path, _: &str) -> io::Result<()> {
            unreachable!()
        }
        fn list(&self, _: &Path) -> io::Result<Vec<String>> {
            unreachable!()
        }
        fn append(&self, _: &Path, _: &str) -> io::Result<()> {
            unreachable!()
        }
        fn has_variable(&self, _: &str) -> bool {
            unreachable!()
        }
        fn locked(&self, _: &Path) -> bool {
            unreachable!()
        }
        fn wait(&self, _: Duration) {
            unreachable!()
        }
        fn exists(&self, _: &Path) -> bool {
            unreachable!()
        }
        fn port_in_use(&self, _: &str, _: u16) -> bool {
            unreachable!()
        }
        fn now(&self) -> u64 {
            1_800_000_000
        }
    }

    #[test]
    fn only_allows_plain_http_for_the_ipv4_loopback_receiver() {
        assert!(allowed_url("https://example.com/incidents"));
        assert!(allowed_url("http://127.0.0.1:8080/incidents"));
        assert!(!allowed_url("http://example.com/incidents"));
        assert!(!allowed_url("http://127.0.0.1:80@example.com/incidents"));
        assert!(!allowed_url("https://user:password@example.com/incidents"));
        assert!(!allowed_url("file:///var/log/incident"));
    }

    const URL: &str = "https://hooks.example.com/invented-path";
    const SECRET: &str = "whsec_ZXhhbXBsZS1zaWduaW5nLWtleQ==";

    #[test]
    fn panel_refuses_local_addresses() {
        for url in [
            "http://127.0.0.1:80/",
            "http://hooks.example.com/",
            "https://127.0.0.1/",
            "https://127.0.0.1./",
            "https://2130706433/",
            "https://0x7f000001/",
            "https://127.1/",
            "https://0177.0.0.1/",
            "https://localhost/",
            "https://service/",
            "https://hooks.localhost./",
            "https://127.0x1/",
            "https://127.0X1/",
            "https://10.0.0.1:443/",
            "https://192.168.1.1/",
            "https://169.254.169.254/",
            "https://[::1]/",
            "https://[fd00::1]/",
            "https://[fe80::1]:443/",
            "https://[::ffff:10.0.0.1]/",
            "https://[::ffff:203.0.113.5]/",
            "https://[::]/",
            "https://0.0.0.0/",
            "https://user@hooks.example.com/",
        ] {
            assert!(!public_only(url), "{url}");
        }
        assert!(public_only("https://hooks.example.com/x"));
        assert!(public_only("https://203.0.113.5/x"));
        assert!(public_only("https://[2001:db8::1]:443/x"));
    }

    #[test]
    fn request_is_private_and_its_signature_covers_the_body() {
        let receiver = Receiver::new(URL, SECRET, public_only).unwrap();
        let body = r#"{"text":"alert"}"#;
        let host = Curl(&|args, input, limit| {
            assert_eq!(limit, Duration::from_secs(15));
            assert!(!args
                .iter()
                .any(|arg| arg.contains(URL) || arg.contains(SECRET)));
            assert!(args.windows(2).any(|pair| pair == ["--proto", "=https"]));
            assert!(input.contains(&format!("url = {}", quoted(URL))));
            assert!(input.contains(&format!("data-binary = {}", quoted(body))));
            assert!(!input.contains(SECRET));
            assert!(!input.contains("Authorization:"));
            let header = |name: &str| {
                let prefix = format!(r#"header = "{name}: "#);
                input
                    .lines()
                    .find_map(|line| line.strip_prefix(prefix.as_str())?.strip_suffix('"'))
            };
            assert_eq!(header("webhook-id"), Some("example-id"));
            assert_eq!(header("webhook-timestamp"), Some("1800000000"));
            let mut check =
                signature::Check::begin(&receiver.secret, header, 1_800_000_000).unwrap();
            check.read(body.as_bytes());
            assert!(check.is_right());
            Ok(Output {
                success: true,
                stdout: "200".to_owned(),
                ..Output::default()
            })
        });
        assert_eq!(receiver.send(&host, "example-id", body), Ok(()));
        assert_eq!(format!("{receiver:?}"), "Receiver([hidden])");
    }

    #[test]
    fn only_a_successful_response_counts() {
        let receiver = Receiver::new("http://127.0.0.1:8080/", SECRET, allowed_url).unwrap();
        for (success, status, expected, word) in [
            (true, "302", NotSent::Redirected(302), "redirected"),
            (true, "500", NotSent::Refused(500), "refused"),
            (false, "200", NotSent::NoAnswer, "no_network"),
            (true, "000", NotSent::NoAnswer, "no_network"),
        ] {
            let host = Curl(&|args, _, _| {
                assert!(args
                    .windows(2)
                    .any(|pair| pair == ["--proto", "=https,http"]));
                Ok(Output {
                    success,
                    stdout: status.to_owned(),
                    stderr: "private reply".to_owned(),
                })
            });
            let got = receiver.send(&host, "example-id", "{}").unwrap_err();
            assert_eq!(got, expected);
            assert_eq!(got.word(), word);
            assert!(!got.to_string().contains("private reply"));
        }
        let missing = Curl(&|_, _, _| Err(RunError::Missing("curl".to_owned())));
        assert_eq!(
            receiver.send(&missing, "example-id", "{}"),
            Err(NotSent::NoCurl)
        );
        assert_eq!(NotSent::NoCurl.word(), "no_curl");
        assert_eq!(NotSent::Unsigned.word(), "other");
    }

    #[test]
    fn checks_secrets_without_repeating_them() {
        for invalid in [
            "short",
            "has-a-control-\n-character",
            "whsec_not+valid+base64!",
            &"x".repeat(257),
        ] {
            assert_eq!(
                Receiver::new(URL, invalid, allowed_url).unwrap_err(),
                NotAReceiver::Secret
            );
        }
        let secret = new_secret().unwrap();
        assert_eq!(
            BASE64
                .decode(secret.strip_prefix("whsec_").unwrap().as_bytes())
                .unwrap()
                .len(),
            32
        );
        assert!(Receiver::new(URL, &secret, allowed_url).is_ok());
    }
}
