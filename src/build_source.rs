//! Where the code in a built image came from.

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use crate::text::ProgramText;

pub(crate) const LABEL: &str = "io.github.faridlab.orcargo.source";
const MOST: usize = 200;

/// The source recorded on an image built from Git or a named zip file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Source {
    /// From a Git commit.
    Git {
        /// The full commit ID.
        #[serde(deserialize_with = "read_commit")]
        commit: String,
        /// The first line of its message.
        #[serde(deserialize_with = "read_title")]
        title: ProgramText,
    },
    /// From an uploaded zip file.
    Zip {
        /// The name shown to a person.
        file: ZipName,
    },
}

impl Source {
    pub(crate) fn from_label(label: &str) -> Option<Self> {
        // Missing or invalid labels give no source.
        serde_json::from_str(label).ok()
    }

    pub(crate) fn label(source: Option<&Self>) -> String {
        source.map_or_else(|| "{}".to_owned(), |one| serde_json::json!(one).to_string())
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Self::Git { commit, title } => {
                let short = commit.get(..7).unwrap_or(commit);
                if title.is_empty() {
                    short.to_owned()
                } else {
                    format!("{short} {title}")
                }
            }
            Self::Zip { file } => file.0.clone(),
        }
    }
}

pub(crate) fn valid_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn read_commit<'de, D: Deserializer<'de>>(value: D) -> Result<String, D::Error> {
    let text = String::deserialize(value)?;
    if valid_commit(&text) {
        Ok(text)
    } else {
        Err(serde::de::Error::custom("invalid commit ID"))
    }
}

fn read_title<'de, D: Deserializer<'de>>(value: D) -> Result<ProgramText, D::Error> {
    let text = String::deserialize(value)?;
    if text.chars().any(forbidden) || text.chars().count() > MOST {
        return Err(serde::de::Error::custom("invalid commit title"));
    }
    Ok(text.into())
}

fn line_break(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}')
}

fn forbidden(c: char) -> bool {
    c.is_control()
        || line_break(c)
        || matches!(
            c,
            '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

pub(crate) fn title(text: &str) -> String {
    text.chars().filter(|&c| !forbidden(c)).take(MOST).collect()
}

/// The last part of the name of a zip file, for display only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ZipName(String);

/// The zip file name has no usable last part or contains a control character.
#[derive(Debug, Error)]
#[error("give a file name without control characters")]
pub struct ZipNameError;

impl ZipName {
    pub(crate) fn from_request(text: &str) -> Result<Self, ZipNameError> {
        if text.chars().any(|c| c.is_control() || line_break(c)) {
            return Err(ZipNameError);
        }
        let last = text.rsplit(['/', '\\']).next().unwrap_or(text);
        Self::try_from(title(last))
    }
}

impl TryFrom<String> for ZipName {
    type Error = ZipNameError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if matches!(text.as_str(), "" | "." | "..")
            || text.contains(['/', '\\'])
            || text.chars().any(forbidden)
            || text.chars().count() > MOST
        {
            return Err(ZipNameError);
        }
        Ok(Self(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_exact_source_objects_are_read_from_labels() {
        for commit in ["a".repeat(40), "AB".repeat(32)] {
            let label = json!({ "commit": commit, "title": "" }).to_string();
            let source = Source::from_label(&label).unwrap();
            assert_eq!(Source::label(Some(&source)), label);
            assert_eq!(source.text(), &commit[..7]);
        }
        let file = r#"{"file":"blog.zip"}"#;
        assert_eq!(Source::label(Source::from_label(file).as_ref()), file);
        assert_eq!(Source::label(None), "{}");
        let commit = "a".repeat(40);
        for bad in [
            json!({}),
            json!(null),
            json!({"commit": commit}),
            json!({"commit": "g".repeat(40), "title": "a page"}),
            json!({"commit": commit, "title": "a\npage"}),
            json!({"commit": commit, "title": "\u{202e}page"}),
            json!({"commit": commit, "title": "x".repeat(201)}),
            json!({"commit": commit, "title": "", "file": "blog.zip"}),
            json!({"file": "blog.zip", "other": true}),
            json!({"file": null}),
            json!({"file": "../blog.zip"}),
            json!({"file": "bad\t.zip"}),
        ] {
            assert_eq!(Source::from_label(&bad.to_string()), None, "{bad}");
        }
        assert_eq!(
            Source::from_label(r#"{"file":"one.zip","file":"two.zip"}"#),
            None
        );
    }

    #[test]
    fn names_are_display_text_and_lengths_count_characters() {
        let long = "é".repeat(200);
        assert_eq!(title(&format!("\t\u{2028}\u{202e}{long}rest")), long);
        let file = ZipName::from_request(r"C:\work/blog.zip").unwrap();
        assert_eq!(file.0, "blog.zip");
        assert_eq!(
            ZipName::from_request(&format!("folder/{long}rest"))
                .unwrap()
                .0,
            long
        );
        for odd in [
            "",
            "../",
            "..",
            "bad\n/blog.zip",
            "bad\u{7f}.zip",
            "bad\u{2028}.zip",
        ] {
            assert!(ZipName::from_request(odd).is_err(), "{odd:?}");
        }
    }
}
