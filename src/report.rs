//! What a command found, for people and for programs.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::text::ProgramText;
pub use crate::why::Why;

pub(crate) mod fit;

/// The lines of a text in at most `width` columns; a line that fits stays as it is.
#[must_use]
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    fit::wrap(text, width)
}

/// How one thing stands. The order is from best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Looked at, and good.
    Ok,
    /// Could not be looked at. Never the same as good.
    Unknown,
    /// Works, but deserves attention.
    Warn,
    /// Must be fixed.
    Fail,
}

impl Outcome {
    pub(crate) fn mark(self) -> &'static str {
        match self {
            Self::Ok => "ok  ",
            Self::Unknown => "?   ",
            Self::Warn => "warn",
            Self::Fail => "FAIL",
        }
    }
}

/// How full a disk is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct DiskUse {
    /// The used percentage, as `df` rounds it.
    pub used_percent: u8,
    /// What is free, in bytes.
    pub free: u64,
}

/// One thing that was looked at.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Finding {
    /// What was looked at.
    pub label: String,
    /// How it stands.
    pub outcome: Outcome,
    /// What was seen, or what to do.
    pub detail: ProgramText,
    /// The moment that it is about, such as that of the last backup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<u64>,
    /// How full the disk is, for a finding about one. Numbers of Orcargo itself, so a viewer gets them too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<DiskUse>,
    /// Nothing is set that could tell. That is no question that went without an answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_check: bool,
}

impl Finding {
    /// A new finding.
    pub fn new(label: impl Into<String>, outcome: Outcome, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            outcome,
            detail: detail.into().into(),
            time: None,
            disk: None,
            no_check: false,
        }
    }

    /// Something that nothing is set for, so it cannot be known.
    pub fn no_check(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            no_check: true,
            ..Self::new(label, Outcome::Unknown, detail)
        }
    }
}

/// One container of a service, or a service without one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Service {
    /// The name in the Compose file.
    pub service: String,
    /// The container, empty when there is none.
    pub container: String,
    /// The version part of the image.
    pub version: String,
    /// What Docker says: `running`, `exited` and so on.
    pub state: String,
    /// `healthy`, `unhealthy`, `starting`, or `no check`.
    pub health: String,
    /// How long it has been so, in Docker's words.
    pub since: String,
    /// The ports of the machine it holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<u16>,
    /// How it stands.
    pub outcome: Outcome,
    /// What Docker could say about a service that is not well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
}

/// The result of a command.
#[derive(Debug, Deserialize, Serialize)]
pub struct Report {
    /// The version of this format; it changes when a field changes its meaning or goes away.
    pub format: u32,
    /// The command.
    pub command: String,
    /// The name of the stack.
    pub name: String,
    /// The name of the environment.
    pub environment: String,
    /// The worst of everything below.
    pub outcome: Outcome,
    /// The services; only `status` fills it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<Service>,
    /// Everything else.
    pub findings: Vec<Finding>,
}

impl Report {
    /// A report whose outcome is the worst one in it.
    #[must_use]
    pub fn new(
        command: &'static str,
        name: &str,
        environment: &str,
        services: Vec<Service>,
        findings: Vec<Finding>,
    ) -> Self {
        let outcome = services
            .iter()
            .map(|service| service.outcome)
            .chain(findings.iter().map(|finding| finding.outcome))
            .max()
            .unwrap_or(Outcome::Unknown);
        Self {
            format: 1,
            command: command.to_owned(),
            name: name.to_owned(),
            environment: environment.to_owned(),
            outcome,
            services,
            findings,
        }
    }

    /// The report as text for a pipe or a file, which programs may read.
    #[must_use]
    pub fn text(&self) -> String {
        self.render(false, false, None)
    }

    /// An interactive report with labelled sections and optional colour. With the `width` of the
    /// terminal, no line is longer than that.
    #[must_use]
    pub fn terminal_text(&self, color: bool, width: Option<usize>) -> String {
        self.render(true, color, width)
    }

    fn render(&self, terminal: bool, color: bool, width: Option<usize>) -> String {
        let mut rows: Vec<Vec<&str>> = Vec::new();
        let ports: Vec<_> = if terminal {
            self.services
                .iter()
                .map(|service| {
                    service
                        .ports
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .collect()
        } else {
            Vec::new()
        };
        if terminal && !self.services.is_empty() {
            rows.push(vec![
                "",
                "Service",
                "Container",
                "Version",
                "State",
                "Health",
                "Since",
                "Ports",
            ]);
        }
        for (position, service) in self.services.iter().enumerate() {
            let name = if service.container.is_empty() {
                &service.service
            } else {
                &service.container
            };
            let mut row = vec![
                service.outcome.mark(),
                name,
                &service.version,
                &service.state,
                &service.health,
                &service.since,
            ];
            if terminal {
                row.insert(1, &service.service);
                row.push(ports.get(position).map_or("", String::as_str));
            }
            rows.push(row);
        }
        // `config` has no name when the file cannot be read, and no environment when it looks at all.
        let title = format!("{}  {}", self.name, self.environment);
        let title = title.trim();
        let mut text = String::new();
        if terminal {
            let command = format!("orcargo {}", self.command);
            text = heading(&command, &self.name, &self.environment, color, width);
        } else if !title.is_empty() {
            text = format!("{title}\n\n");
        }
        // Service, container and version; in the other table, what was looked at.
        let fit = |names| width.map(|width| Fit { width, names });
        text.push_str(&table(&rows, color, fit(&[1, 2, 3])));
        if !rows.is_empty() {
            text.push('\n');
        }
        self.explanations(&mut text, width);
        let mut rows: Vec<Vec<&str>> = self
            .findings
            .iter()
            .map(|finding| vec![finding.outcome.mark(), &finding.label, &finding.detail])
            .collect();
        if terminal && !rows.is_empty() {
            rows.insert(0, vec!["", "Check", "Details"]);
        }
        text.push_str(&table(&rows, color, fit(&[1])));
        text.push('\n');
        text.push_str(&self.summary());
        text.push('\n');
        text
    }

    fn explanations(&self, text: &mut String, width: Option<usize>) {
        for service in &self.services {
            let Some(why) = &service.why else { continue };
            let heading = format!("{}: {}", service.service, why.reason);
            for (indent, line) in
                std::iter::once(("  ", heading)).chain(why.details().map(|line| ("    ", line)))
            {
                if let Some(width) = width {
                    for part in fit::wrap(&line, width.saturating_sub(indent.len())) {
                        let _ = writeln!(text, "{indent}{part}");
                    }
                } else {
                    let _ = writeln!(text, "{indent}{line}");
                }
            }
            text.push('\n');
        }
    }

    fn summary(&self) -> String {
        let count = |outcome| {
            self.services
                .iter()
                .filter(|s| s.outcome == outcome)
                .count()
                + self
                    .findings
                    .iter()
                    .filter(|f| f.outcome == outcome)
                    .count()
        };
        let mut parts = Vec::new();
        for (outcome, words) in [
            (Outcome::Fail, "to fix"),
            (Outcome::Warn, "to look at"),
            (Outcome::Unknown, "not checked"),
        ] {
            let number = count(outcome);
            if number > 0 {
                parts.push(format!("{number} {words}"));
            }
        }
        if self.services.is_empty() && self.findings.is_empty() {
            "Nothing was checked.".to_owned()
        } else if parts.is_empty() {
            "Everything is good.".to_owned()
        } else {
            format!("{}.", parts.join(", "))
        }
    }
}

/// The first lines of a report in a terminal: the command, and what it looked at.
pub(crate) fn heading(
    command: &str,
    name: &str,
    environment: &str,
    color: bool,
    width: Option<usize>,
) -> String {
    let (mut name, mut environment) = (name.to_owned(), environment.to_owned());
    let mut between = "  ·  ";
    if let Some(width) = width {
        environment = fit::shorten(&environment, width / 3);
        let beside = fit::columns(&environment) + 2;
        let mut taken = fit::columns(command) + fit::columns(between) + beside;
        // Too narrow for one line: what was looked at goes under the command.
        if width.saturating_sub(taken) < 8 && fit::columns(&name) + taken > width {
            between = "\n  ";
            taken = 2 + beside;
        }
        name = fit::shorten(&name, width.saturating_sub(taken));
    }
    let title = format!("{name}  {environment}");
    let title = title.trim();
    let target = if title.is_empty() {
        String::new()
    } else {
        format!("{between}{title}")
    };
    format!("{}{target}\n\n", paint(command, "1", color))
}

/// How a table is made to fit a terminal.
#[derive(Clone, Copy)]
pub(crate) struct Fit<'a> {
    /// The columns of the terminal.
    pub width: usize,
    /// Which columns of the table are names, which may be shortened in the middle.
    pub names: &'a [usize],
}

fn styled(mark: &str, width: usize, color: bool) -> String {
    let style = match mark.trim() {
        "ok" => "32",
        "FAIL" => "1;31",
        "warn" => "33",
        "?" => "2",
        _ => "",
    };
    paint(&format!("{mark:<width$}"), style, color).into_owned()
}

/// Lines the columns up; the last column keeps its own width, or wraps under itself to fit.
pub(crate) fn table(rows: &[Vec<&str>], color: bool, fit: Option<Fit<'_>>) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    // What a program reads is lined up by characters, as it always was.
    let measure = |cell: &str| match fit {
        Some(_) => fit::columns(cell),
        None => cell.chars().count(),
    };
    let mut widths: Vec<usize> = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| measure(cell))
                .max()
                .unwrap_or(0)
        })
        .collect();
    if let Some(fit) = fit {
        let Some(narrowed) = fit::narrow(widths, fit.names, fit.width) else {
            return stacked(rows, color, fit);
        };
        widths = narrowed;
    }
    let mut text = String::new();
    for row in rows {
        let mut line = String::from("  ");
        for (position, (cell, &width)) in row.iter().zip(&widths).enumerate() {
            let cell = match fit {
                Some(fit) if position + 1 == columns => {
                    let indent = 2 + widths.iter().take(position).map(|w| w + 2).sum::<usize>();
                    let lines = fit::wrap(cell, fit.width.saturating_sub(indent));
                    lines.join(&format!("\n{}", " ".repeat(indent))).into()
                }
                Some(fit) if fit.names.contains(&position) => fit::shorten(cell, width).into(),
                _ => std::borrow::Cow::Borrowed(*cell),
            };
            let padding = " ".repeat(width.saturating_sub(measure(&cell)));
            if position == 0 {
                line.push_str(&styled(&cell, width, color));
            } else {
                line.push_str(&cell);
                line.push_str(&padding);
            }
            line.push_str("  ");
        }
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

/// A table for a terminal that is too narrow for columns: each row has its mark and first name on a
/// line, and the rest under it. A first row without a mark holds the names of the columns.
fn stacked(rows: &[Vec<&str>], color: bool, fit: Fit<'_>) -> String {
    const INDENT: &str = "        ";
    let Fit { width, names } = fit;
    let header = rows.first().filter(|row| row.first() == Some(&""));
    let room = width.saturating_sub(INDENT.len());
    let mut text = String::new();
    for row in rows.iter().skip(usize::from(header.is_some())) {
        let [mark, first, rest @ ..] = row.as_slice() else {
            continue;
        };
        let first = fit::shorten(first, room);
        // Writing to a String cannot fail.
        let _ = writeln!(text, "  {}  {first}", styled(mark, 4, color));
        let rest = match (rest, header) {
            ([only], _) => (*only).to_owned(),
            (_, header) => rest
                .iter()
                .enumerate()
                .filter(|(_, cell)| !cell.is_empty())
                .map(|(position, cell)| {
                    let head = header.and_then(|row| row.get(position + 2));
                    let head = head.unwrap_or(&"").to_lowercase();
                    let cell = if names.contains(&(position + 2)) {
                        fit::shorten(cell, room.saturating_sub(head.len() + 2))
                    } else {
                        (*cell).to_owned()
                    };
                    format!("{head} {cell}")
                })
                .collect::<Vec<_>>()
                .join(", "),
        };
        for line in fit::wrap(&rest, room) {
            let _ = writeln!(text, "{INDENT}{line}");
        }
    }
    text
}

pub(crate) fn paint<'a>(text: &'a str, style: &str, color: bool) -> std::borrow::Cow<'a, str> {
    if color && !style.is_empty() {
        format!("\x1b[{style}m{text}\x1b[0m").into()
    } else {
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_report_labels_columns_and_keeps_uncertainty_visible() {
        let report = Report::new("status", "shop", "dev", Vec::new(), Vec::new());
        assert!(report
            .terminal_text(false, None)
            .contains("orcargo status  ·  shop  dev"));
        assert!(report.text().contains("Nothing was checked."));
        let service = Service {
            service: "web".to_owned(),
            container: "shop-web-1".to_owned(),
            version: "1.2".to_owned(),
            state: "running".to_owned(),
            health: "healthy".to_owned(),
            since: "one minute".to_owned(),
            ports: vec![8080],
            outcome: Outcome::Ok,
            why: None,
        };
        let report = Report::new("status", "shop", "dev", vec![service], Vec::new());
        for word in ["Service", "Container", "Ports", "8080", "shop-web-1"] {
            assert!(report.terminal_text(false, None).contains(word));
        }
        assert!(report.terminal_text(true, None).contains("\x1b[32m"));
        assert!(!report.text().contains('\x1b'));
    }

    #[test]
    fn a_report_in_a_terminal_fits_it_and_keeps_what_is_wrong() {
        let long = "n".repeat(90);
        let service = Service {
            service: long.clone(),
            container: format!("{long}-1"),
            version: "1.2".to_owned(),
            state: "restarting".to_owned(),
            health: "unhealthy".to_owned(),
            since: "Up 3 days".to_owned(),
            ports: vec![8080, 8443],
            outcome: Outcome::Fail,
            why: None,
        };
        let why = "the migration step stopped; run `orcargo rollback --database keep` to start \
                   the version before, or see /var/lib/shop/logs/of/the/migration/that/stopped.log \
                   店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店店";
        let findings = vec![
            Finding::new("last update", Outcome::Fail, why),
            Finding::new(long.clone(), Outcome::Warn, "short"),
        ];
        let report = Report::new("status", &long, "production", vec![service], findings);
        for width in [30, 60, 80, 120, 200] {
            let text = report.terminal_text(false, Some(width));
            for line in text.lines() {
                assert!(fit::columns(line) <= width, "{width}: {line}\n{text}");
            }
            let joined: String = text.split_whitespace().collect();
            for said in ["restarting", "unhealthy", "rollback", "8443", "stopped.log"] {
                assert!(joined.contains(said), "{width} lost {said}\n{text}");
            }
        }
        // What a program reads is not fitted to anything.
        assert!(report.text().contains(why));
        assert!(report.text().contains(&format!("{long}-1")));
    }

    #[test]
    fn a_report_that_fits_is_the_same_at_any_width() {
        let findings = vec![Finding::new("disk", Outcome::Ok, "41% used")];
        let report = Report::new("status", "shop", "dev", Vec::new(), findings);
        assert_eq!(
            report.terminal_text(false, Some(80)),
            report.terminal_text(false, None)
        );
    }

    #[test]
    fn the_worst_finding_decides() {
        let report = |outcomes: &[Outcome]| {
            let findings = outcomes
                .iter()
                .map(|outcome| Finding::new("x", *outcome, ""))
                .collect();
            Report::new("check", "shop", "dev", Vec::new(), findings).outcome
        };
        assert_eq!(report(&[Outcome::Ok, Outcome::Unknown]), Outcome::Unknown);
        assert_eq!(report(&[Outcome::Fail, Outcome::Warn]), Outcome::Fail);
        assert_eq!(report(&[]), Outcome::Unknown);
    }

    #[test]
    fn what_was_not_checked_is_said() {
        let findings = vec![
            Finding::new("disk", Outcome::Ok, "41% used"),
            Finding::new("backup", Outcome::Unknown, "not set up"),
        ];
        let text = Report::new("status", "shop", "dev", Vec::new(), findings).text();
        assert!(text.contains("  ok    disk    41% used\n"), "{text}");
        assert!(text.ends_with("1 not checked.\n"), "{text}");
    }
}
