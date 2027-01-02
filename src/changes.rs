//! Finished changes since a saved place in the history and the job files.

use serde::{Deserialize, Serialize};

use crate::history::{Ending, History, Kind};
use crate::job::Job;
use crate::notice::{AskedBy, ChangeKind, Ended};

const DAY: u64 = 24 * 60 * 60;

/// How far the history and job files have been read for endings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Told {
    /// Bytes of the history file.
    pub(crate) history: u64,
    /// The last job number covered.
    pub(crate) job: u64,
}

/// Finds new endings, oldest first, and returns the cursor that covers them.
#[must_use]
pub(crate) fn since(history: &str, jobs: &[Job], told: &Told, now: u64) -> (Vec<Ended>, Told) {
    let mut next = Told {
        history: u64::try_from(history.len()).unwrap_or(u64::MAX),
        job: told.job,
    };
    let Some(prefix) = usize::try_from(told.history)
        .ok()
        .and_then(|n| history.get(..n))
    else {
        return (Vec::new(), next);
    };
    let jobs = jobs
        .iter()
        .position(|job| job.running)
        .and_then(|running| jobs.get(..running))
        .unwrap_or(jobs);
    if let Some(last) = jobs.last() {
        next.job = last.id;
    }
    let mut builds = jobs
        .iter()
        .filter(|job| job.finished.is_some() && job.problem.is_some() && job.is_build())
        .peekable();

    let grew = prefix.len() != history.len();
    if !grew && builds.peek().is_none() {
        return (Vec::new(), next);
    }
    let whole = History::parse(history);
    let builds: Vec<_> = builds
        .filter_map(|job| {
            let finished = job.finished?;
            if whole
                .attempts
                .iter()
                .any(|attempt| (job.started..=finished).contains(&attempt.started))
            {
                return None;
            }
            Some(Ended {
                change: ChangeKind::Build,
                ending: Ending::Failed,
                from: None,
                to: job.builds(),
                proven: None,
                asked: job.by.as_ref().map(AskedBy::of),
                by_itself: false,
                started: job.started,
                finished,
            })
        })
        .collect();
    let mut ended = if grew {
        history_endings(whole, &History::parse(prefix))
    } else {
        Vec::new()
    };
    ended.extend(builds);
    ended.retain(|change| now.saturating_sub(change.finished) <= DAY);
    ended.sort_by_key(|change| change.finished);
    (ended, next)
}

fn history_endings(whole: History, before: &History) -> Vec<Ended> {
    let attempts = whole
        .attempts
        .into_iter()
        .enumerate()
        .filter_map(|(place, attempt)| {
            let (finished, ending) = (attempt.finished?, attempt.ending?);
            if before
                .attempts
                .get(place)
                .is_some_and(|attempt| attempt.finished.is_some())
            {
                return None;
            }
            Some(Ended {
                change: match attempt.kind {
                    Kind::Update => ChangeKind::Update,
                    Kind::Rollback => ChangeKind::Rollback,
                    Kind::Install => ChangeKind::Install,
                },
                ending,
                from: (attempt.kind != Kind::Install || ending == Ending::Restored)
                    .then_some(attempt.from),
                to: Some(attempt.to),
                proven: attempt.proven,
                asked: attempt.by.as_ref().map(AskedBy::of),
                by_itself: attempt.by_itself,
                started: attempt.started,
                finished,
            })
        });
    let restores = whole
        .restores
        .into_iter()
        .enumerate()
        .filter_map(|(place, restore)| {
            let finished = restore.finished?;
            let succeeded = restore.succeeded?;
            if before
                .restores
                .get(place)
                .is_some_and(|restore| restore.finished.is_some())
            {
                return None;
            }
            Some(Ended {
                change: ChangeKind::Restore,
                ending: if succeeded {
                    Ending::Succeeded
                } else {
                    Ending::Failed
                },
                from: None,
                to: None,
                proven: restore.proven,
                asked: restore.by.as_ref().map(AskedBy::of),
                by_itself: false,
                started: restore.started,
                finished,
            })
        });
    let backups = whole
        .backups
        .into_iter()
        .enumerate()
        .filter_map(|(place, backup)| {
            let finished = backup.finished?;
            if backup.succeeded != Some(false)
                || before
                    .backups
                    .get(place)
                    .is_some_and(|backup| backup.finished.is_some())
            {
                return None;
            }
            Some(Ended {
                change: ChangeKind::Backup,
                ending: Ending::Failed,
                from: None,
                to: None,
                proven: None,
                asked: backup.by.as_ref().map(AskedBy::of),
                by_itself: false,
                started: backup.started,
                finished,
            })
        });
    attempts.chain(restores).chain(backups).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(kind: &str, time: u64) -> String {
        format!(
            r#"{{"event":"started","kind":"{kind}","time":{time},"from":"1.0","to":"1.1","first":{time},"before":null}}"#
        )
    }

    fn finished(time: u64) -> String {
        format!(
            r#"{{"event":"finished","time":{time},"ending":"succeeded","message":"private program text","proven":true}}"#
        )
    }

    fn backup(time: u64) -> String {
        format!(r#"{{"event":"backup_started","time":{time},"by":{{"kind":"schedule"}}}}"#)
    }

    fn backed_up(time: u64, succeeded: bool) -> String {
        format!(r#"{{"event":"backup_finished","time":{time},"succeeded":{succeeded}}}"#)
    }

    fn restore(time: u64) -> String {
        format!(
            r#"{{"event":"restore_started","time":{time},"backup":"sample.sql","made":1,"version":"1.0","kept":null}}"#
        )
    }

    fn restored(time: u64, succeeded: bool) -> String {
        format!(
            r#"{{"event":"restore_finished","time":{time},"succeeded":{succeeded},"message":"private program text"}}"#
        )
    }

    fn build(id: u64, started: u64, finished: Option<u64>, running: bool) -> Job {
        Job {
            id,
            started,
            finished,
            running,
            title: "Build 1.1".to_owned(),
            by: Some(crate::asker::Asker::Commit),
            problem: finished.map(|_| "private program text".into()),
            ..Job::default()
        }
    }

    #[test]
    fn returns_each_finished_kind_once() {
        let history = [
            attempt("update", 100),
            finished(101),
            attempt("rollback", 102),
            finished(103),
            attempt("install", 104),
            finished(105),
            restore(106),
            restored(107, true),
            restore(108),
            restored(109, false),
            backup(110),
            backed_up(111, true),
            backup(112),
            backed_up(113, false),
            attempt("update", 114),
            restore(115),
            backup(116),
        ]
        .join("\n");
        let jobs = [build(1, 117, Some(118), false)];
        let (ended, next) = since(&history, &jobs, &Told::default(), 120);
        let got: Vec<_> = ended
            .iter()
            .map(|one| (one.change, one.ending, one.finished))
            .collect();
        assert_eq!(
            got,
            [
                (ChangeKind::Update, Ending::Succeeded, 101),
                (ChangeKind::Rollback, Ending::Succeeded, 103),
                (ChangeKind::Install, Ending::Succeeded, 105),
                (ChangeKind::Restore, Ending::Succeeded, 107),
                (ChangeKind::Restore, Ending::Failed, 109),
                (ChangeKind::Backup, Ending::Failed, 113),
                (ChangeKind::Build, Ending::Failed, 118),
            ]
        );
        assert_eq!(ended[5].asked, Some(AskedBy::Schedule));
        assert_eq!(ended[6].asked, Some(AskedBy::Commit));
        assert_eq!(ended[6].to.as_ref().unwrap().to_string(), "1.1");
        assert_eq!(
            next,
            Told {
                history: history.len() as u64,
                job: 1
            }
        );
        assert_eq!(since(&history, &[], &next, 121), (Vec::new(), next));
    }

    #[test]
    fn sees_an_appended_end_in_the_same_second() {
        let before = [
            attempt("update", 100),
            finished(101),
            attempt("rollback", 101),
        ]
        .join("\n");
        let (first, at) = since(&before, &[], &Told::default(), 101);
        assert_eq!(first.len(), 1);
        let whole = format!("{before}\n{}", finished(101));
        let (later, next) = since(&whole, &[], &at, 101);
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].change, ChangeKind::Rollback);
        assert_eq!(since(&whole, &[], &next, 101).0, []);
    }

    #[test]
    fn sees_a_last_line_once_it_is_complete() {
        let partial = format!(
            "{}\n{}",
            backup(100),
            r#"{"event":"backup_finished","time":101,"succeeded":fal"#
        );
        let (first, at) = since(&partial, &[], &Told::default(), 101);
        assert_eq!(first, []);
        let complete = format!("{partial}se}}");
        let (later, next) = since(&complete, &[], &at, 102);
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].change, ChangeKind::Backup);
        assert_eq!(since(&complete, &[], &next, 103).0, []);
    }

    #[test]
    fn unusable_history_places_start_again_without_moving_the_job_cursor() {
        let history = format!("é\n{}\n{}", backup(100), backed_up(101, false));
        let jobs = [build(8, 102, Some(103), false)];
        let next = Told {
            history: history.len() as u64,
            job: 7,
        };
        let longer = format!("{history}\n{}", backup(102));
        let (_, before) = since(&longer, &[], &Told { history: 0, job: 7 }, 103);
        for at in [Told { history: 1, job: 7 }, before] {
            assert_eq!(since(&history, &jobs, &at, 104), (Vec::new(), next));
        }
    }

    #[test]
    fn skips_old_endings_but_keeps_recent_and_future_ones() {
        let hour = 3_600;
        let now = 26 * hour;
        let history = [
            backup(1),
            backed_up(now - 25 * hour, false),
            backup(2 * hour),
            backed_up(now - 23 * hour, false),
            backup(now),
            backed_up(now + hour, false),
        ]
        .join("\n");
        let (ended, _) = since(&history, &[], &Told::default(), now);
        let times: Vec<_> = ended.iter().map(|one| one.finished).collect();
        assert_eq!(times, [now - 23 * hour, now + hour]);
    }

    #[test]
    fn only_build_failures_without_a_later_attempt_are_told() {
        let history = attempt("update", 101);
        let at = Told {
            history: history.len() as u64,
            job: 0,
        };
        let jobs = [
            build(1, 100, Some(105), false),
            build(2, 101, Some(106), false),
            build(3, 102, Some(107), false),
            build(4, 108, None, false),
            Job {
                problem: None,
                ..build(5, 109, Some(110), false)
            },
        ];
        let (ended, next) = since(&history, &jobs, &at, 111);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].finished, 107);
        assert_eq!(next.job, 5);
    }

    #[test]
    fn an_attempt_after_a_build_ended_does_not_hide_its_failure() {
        let history = attempt("update", 105);
        let jobs = [build(1, 100, Some(103), false)];
        let (ended, _) = since(&history, &jobs, &Told::default(), 106);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].change, ChangeKind::Build);
    }

    #[test]
    fn the_first_running_job_holds_the_cursor() {
        let jobs = [
            build(1, 100, Some(101), false),
            build(2, 102, None, true),
            build(3, 103, Some(104), false),
        ];
        let (first, at) = since("", &jobs, &Told::default(), 104);
        assert_eq!(first.len(), 1);
        assert_eq!(at.job, 1);
        let jobs = [
            build(2, 102, Some(105), false),
            build(3, 103, Some(104), false),
        ];
        let (later, next) = since("", &jobs, &at, 106);
        let times: Vec<_> = later.iter().map(|one| one.finished).collect();
        assert_eq!(times, [104, 105]);
        assert_eq!(next.job, 3);
    }
}
