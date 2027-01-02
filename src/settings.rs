//! The env file of a stack: which settings are there, never what they hold.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use data_encoding::{Encoding, BASE64, BASE64URL, HEXLOWER, HEXUPPER, HEXUPPER_PERMISSIVE};

use crate::version::Version;

pub(crate) const REDACT: &str = "# orcargo redact ";

/// Values shorter than this are not hidden: hiding `1` or `on` would make every message unreadable.
const SHORTEST_HIDDEN: usize = 4;

/// Encoded pieces shorter than this are not hidden: they would be found in words by chance.
const SHORTEST_ENCODED: usize = 6;

/// The settings of an env file. The values never leave this type.
#[derive(Default)]
pub struct Settings(
    BTreeMap<String, String>,
    /// The name of the setting that holds the version.
    Option<String>,
    /// Secrets explicitly marked by the managed app, including values still in old container logs.
    Vec<String>,
    /// What [`Self::hide`] replaces, found at the first use: a log asks for it at every line.
    OnceLock<Vec<String>>,
);

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Settings").field(&self.0.keys()).finish()
    }
}

/// How the settings differ from the example.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Difference {
    /// Named in the example, absent here.
    pub missing: Vec<String>,
    /// Filled in the example, empty here.
    pub empty: Vec<String>,
    /// Still holding a text such as `<your key>` or `change-me`.
    pub placeholder: Vec<String>,
}

impl Settings {
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// Reads the text of an env file. As in Compose, the last line of a name wins.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut settings = BTreeMap::new();
        let mut secrets = Vec::new();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let line = line.trim_start();
            let line = line.strip_prefix("export ").unwrap_or(line);
            if let Some(encoded) = line.strip_prefix(REDACT) {
                if let Ok(bytes) = data_encoding::BASE64URL_NOPAD.decode(encoded.as_bytes()) {
                    if let Ok(text) = String::from_utf8(bytes) {
                        secrets.push(text);
                    }
                }
            }
            if line.starts_with('#') {
                continue;
            }
            let Some((name, rest)) = line.split_once('=') else {
                continue;
            };
            let value = value(rest.trim_start(), &mut lines);
            settings.insert(name.trim_end().to_owned(), value);
        }
        Self(settings, None, secrets, OnceLock::new())
    }

    /// Names the setting that holds the version. A bare version there is no secret, so messages keep
    /// it; a value that is more than the version, such as an image with its version, stays hidden.
    #[must_use]
    pub(crate) fn with_version_in(mut self, name: Option<&str>) -> Self {
        self.1 = name.map(ToOwned::to_owned);
        self.3 = OnceLock::new();
        self
    }

    /// Hides the values of these settings regardless of their names.
    pub(crate) fn hide_named<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) {
        self.2.extend(
            names
                .into_iter()
                .filter_map(|name| self.0.get(name).cloned()),
        );
        self.3 = OnceLock::new();
    }

    /// The value of one setting, for the one place that may use it: the version.
    #[must_use]
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// Compares with the example the product ships.
    #[must_use]
    pub fn compare(&self, example: &Self) -> Difference {
        let mut difference = Difference::default();
        for (name, sample) in &example.0 {
            match self.0.get(name) {
                None => difference.missing.push(name.clone()),
                Some(value) if value.is_empty() && !sample.is_empty() => {
                    difference.empty.push(name.clone());
                }
                Some(_) => {}
            }
        }
        difference.placeholder = self
            .0
            .iter()
            .filter(|(_, value)| is_placeholder(value))
            .map(|(name, _)| name.clone())
            .collect();
        difference
    }

    /// Replaces the values of the settings in a text, so messages of other programs can be shown.
    /// A plain word such as `redis` stays, unless the name of its setting sounds secret: hiding every
    /// `redis` and `file` makes a message about a failure useless. A value is also found in base64, as
    /// part of an address, and inside JSON.
    #[must_use]
    pub fn hide(&self, text: &str) -> String {
        let values = self.3.get_or_init(|| self.hidden());
        values.iter().fold(text.to_owned(), |text, value| {
            if text.contains(value.as_str()) {
                text.replace(value.as_str(), "[hidden]")
            } else {
                text
            }
        })
    }

    /// Every text that must not be shown, the longest first, so a value inside another one leaves nothing of
    /// the longer one behind.
    fn hidden(&self) -> Vec<String> {
        let mut values: BTreeSet<String> = self
            .0
            .iter()
            .filter(|(name, value)| {
                let version = self.1.as_ref() == Some(name) && value.parse::<Version>().is_ok();
                !version && (sounds_secret(name) || !is_plain_word(value))
            })
            .flat_map(|(_, value)| [value.clone(), without_escapes(value)])
            .chain(self.0.values().flat_map(|value| passwords_in(value)))
            .flat_map(|value| {
                let lines: Vec<_> = value.lines().map(|line| line.trim().to_owned()).collect();
                lines
            })
            .filter(|value| value.len() >= SHORTEST_HIDDEN)
            .collect();
        values.extend(
            self.2
                .iter()
                .flat_map(|value| [value.clone(), without_escapes(value)])
                .filter(|value| !value.is_empty()),
        );
        let encoded: Vec<_> = values.iter().flat_map(|value| encoded(value)).collect();
        values.extend(encoded);
        let mut values: Vec<_> = values.into_iter().collect();
        values.sort_by_key(|value| std::cmp::Reverse(value.len()));
        values
    }
}

/// The forms in which programs write a value when they do not write it as it is.
fn encoded(value: &str) -> Vec<String> {
    let mut forms = Vec::new();
    for base64 in [&BASE64, &BASE64URL] {
        let whole = base64.encode(value.as_bytes());
        forms.push(whole.trim_end_matches('=').to_owned());
        forms.push(whole);
        // Inside a longer text, such as `user:password`, a value begins at one of three places of a group.
        // Only the letters that hold nothing of its neighbours are the same everywhere.
        for before in 0..3 {
            let mut bytes = vec![0; before];
            bytes.extend(value.as_bytes());
            let letters = base64.encode(&bytes);
            let own = (before * 8).div_ceil(6)..bytes.len() * 8 / 6;
            forms.extend(letters.get(own).map(ToOwned::to_owned));
        }
    }
    // Programs differ in the signs that they leave as they are in an address.
    for kept in ["-_.~", "-_.~/", "-_.~!'()*", "-_.~!'()*;/?:@&=+$,#"] {
        for codes in [&HEXUPPER, &HEXLOWER] {
            let form = in_address(value, kept, codes);
            forms.push(form.replace("%20", "+"));
            forms.push(form);
        }
    }
    // Text always becomes JSON; without an answer there is no such form to hide.
    if let Ok(json) = serde_json::to_string(value) {
        forms.push(json.trim_matches('"').to_owned());
    }
    forms.retain(|form| form.len() >= SHORTEST_ENCODED && form != value);
    forms
}

/// The value as a part of an address: letters, digits and the signs of `kept` stay, the rest is `%` and a code.
fn in_address(value: &str, kept: &str, codes: &Encoding) -> String {
    let mut text = String::new();
    for byte in value.bytes() {
        let c = char::from(byte);
        if c.is_ascii_alphanumeric() || (c.is_ascii() && kept.contains(c)) {
            text.push(c);
        } else {
            text.push('%');
            text.push_str(&codes.encode(&[byte]));
        }
    }
    text
}

/// One value, without its quotes. A quoted value may go on over several lines.
fn value(rest: &str, lines: &mut std::str::Lines<'_>) -> String {
    let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        let end = rest.find(" #").unwrap_or(rest.len());
        let value = rest.get(..end).unwrap_or(rest).trim_end();
        return if value.starts_with('#') {
            String::new()
        } else {
            value.to_owned()
        };
    };
    let mut value = String::new();
    let mut line = rest.strip_prefix(quote).unwrap_or(rest);
    loop {
        let mut escaped = false;
        for c in line.chars() {
            if c == quote && !escaped {
                return value;
            }
            escaped = c == '\\' && !escaped && quote == '"';
            value.push(c);
        }
        let Some(next) = lines.next() else {
            return value;
        };
        value.push('\n');
        line = next;
    }
}

/// The value as a program gets it when the file writes `\"` for `"`.
fn without_escapes(value: &str) -> String {
    let mut chars = value.chars();
    let mut clean = String::new();
    while let Some(c) = chars.next() {
        clean.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    clean
}

/// The password inside an address such as `postgres://shop:password@db/shop`, as it stands there and as the
/// program uses it; programs also show it alone.
fn passwords_in(value: &str) -> Vec<String> {
    let password = || {
        let (_, rest) = value.split_once("://")?;
        let (user, _) = rest.rsplit_once('@')?;
        Some(user.split_once(':')?.1)
    };
    password().map_or_else(Vec::new, |password| {
        vec![password.to_owned(), without_codes(password)]
    })
}

/// A part of an address with its codes such as `%40` read. What is no code stays as it is.
fn without_codes(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let code = (*first == b'%')
            .then(|| after.split_at_checked(2))
            .flatten()
            .and_then(|(code, after)| Some((HEXUPPER_PERMISSIVE.decode(code).ok()?, after)));
        if let Some((byte, after)) = code {
            bytes.extend(byte);
            rest = after;
        } else {
            bytes.push(*first);
            rest = after;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn sounds_secret(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    [
        "KEY",
        "SECRET",
        "PASS",
        "PW",
        "TOKEN",
        "CREDENTIAL",
        "AUTH",
        "PRIVATE",
        "SALT",
        "PIN",
    ]
    .iter()
    .any(|word| name.contains(word))
}

fn is_plain_word(value: &str) -> bool {
    value.len() <= 20 && value.chars().all(|c| c.is_ascii_lowercase() || c == '-')
}

fn is_placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    (value.starts_with('<') && value.ends_with('>'))
        || [
            "change-me",
            "changeme",
            "change_me",
            "replace-me",
            "replace_me",
        ]
        .iter()
        .any(|word| lower.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_forms_compose_reads() {
        let settings = Settings::parse(
            "# comment\nA=one\nexport B = \"two # not a comment\"\nC='three' # comment\nD=four # comment\nE=\nA=last\nF=\"a\nb\"\nG=after\nH= # empty\nnot a setting\n",
        );
        let expected = [
            ("A", "last"),
            ("B", "two # not a comment"),
            ("C", "three"),
            ("D", "four"),
            ("E", ""),
            ("F", "a\nb"),
            ("G", "after"),
            ("H", ""),
        ];
        assert_eq!(
            settings.0,
            expected
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        );
    }

    #[test]
    fn names_what_differs_from_the_example() {
        let example =
            Settings::parse("URL=https://example.com\nKEY=\nPASSWORD=<a password>\nMAIL=x");
        let settings = Settings::parse("URL=\nPASSWORD=<a password>\nMAIL=change-me\nEXTRA=1");
        assert_eq!(
            settings.compare(&example),
            Difference {
                missing: vec!["KEY".to_owned()],
                empty: vec!["URL".to_owned()],
                placeholder: vec!["MAIL".to_owned(), "PASSWORD".to_owned()],
            }
        );
    }

    #[test]
    fn hides_every_value_also_over_several_lines() {
        let settings =
            Settings::parse("A_KEY=secret\nB_KEY=secret-long\nC=\"first line\nsecond line\"\nD=on");
        assert_eq!(
            settings.hide("got secret-long, secret, second line; on"),
            "got [hidden], [hidden], [hidden]; on"
        );
    }

    #[test]
    fn hides_a_secret_in_the_form_a_program_shows_it() {
        let settings = Settings::parse(
            "A=\"pa\\\"ss99\"\nURL=postgres://shop:horse@db/shop\nROOT_PW=battery\nB=https://example.com/a",
        );
        assert_eq!(
            settings.hide("pa\"ss99, horse, battery, shop at db"),
            "[hidden], [hidden], [hidden], shop at db"
        );
    }

    #[test]
    fn hides_a_secret_that_a_program_wrote_in_another_form() {
        let settings = Settings::parse(
            "API_KEY=s3cr3t/with+signs é\nURL=postgres://shop:p%40ss%2Fw0rd@db/shop\nQUOTED_KEY='a\"b\"c-d'",
        );
        for text in [
            // base64: alone, without padding, for an address, and as `user:password` of a header.
            "czNjcjN0L3dpdGgrc2lnbnMgw6k=",
            "czNjcjN0L3dpdGgrc2lnbnMgw6k",
            "czNjcjN0L3dpdGgrc2lnbnMgw6k%3D",
            // In an address, by programs that leave different signs as they are.
            "s3cr3t%2Fwith%2Bsigns%20%C3%A9",
            "s3cr3t%2fwith%2bsigns%20%c3%a9",
            "s3cr3t/with%2Bsigns%20%C3%A9",
            "s3cr3t%2Fwith%2Bsigns+%C3%A9",
            // What the address of the database holds, as the program uses it.
            "p@ss/w0rd",
            "p%40ss%2Fw0rd",
            // Inside JSON.
            r#"a\"b\"c-d"#,
        ] {
            let shown = settings.hide(&format!("<{text}>"));
            assert!(shown.starts_with("<[hidden]"), "{text}: {shown}");
            assert!(shown.len() <= "<[hidden]%3D>".len(), "{text}: {shown}");
        }
        assert_eq!(settings.hide("signs with a secret"), "signs with a secret");
    }

    #[test]
    fn hides_a_password_inside_an_encoded_header() {
        let settings = Settings::parse("DB_PASSWORD=correct-horse-battery");
        for user in ["a", "ab", "abc", "shop"] {
            let header = data_encoding::BASE64
                .encode(format!("{user}:correct-horse-battery:and more").as_bytes());
            let shown = settings.hide(&header);
            assert!(shown.contains("[hidden]"), "{user}: {shown}");
            // Around it at most the letters stay that also hold a part of its neighbours.
            let others = format!("{user}::and more").len().div_ceil(3) * 4;
            assert!(
                shown.len() <= "[hidden]".len() + others + 4,
                "{user}: {shown}"
            );
        }
    }

    #[test]
    fn a_plain_word_stays_readable_unless_its_setting_sounds_secret() {
        let settings = Settings::parse("CACHE=redis\nDB_PASSWORD=horse\nDB_USER=shop7");
        assert_eq!(
            settings.hide("redis refused horse for shop7"),
            "redis refused [hidden] for [hidden]"
        );
    }

    #[test]
    fn debug_shows_names_only() {
        let shown = format!("{:?}", Settings::parse("KEY=secret"));
        assert!(
            shown.contains("KEY") && !shown.contains("secret"),
            "{shown}"
        );
    }
}
