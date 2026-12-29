//! Whether an application may go into production the way it is configured.
//!
//! [`check`] asks every part of it and says all at once what is in the way. What
//! somebody wants in spite of that is accepted by its id, until a day.

use crate::client::Client;
use crate::runner::Runner;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// What an application is started for: `development` or `production` in a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// Nothing is in the way, and the report says what would be.
    #[default]
    Development,
    /// Whatever is found has to be accepted.
    Production,
}

/// Something that does not belong into production.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Finding {
    /// A short name that does not change, such as `short-grace`.
    pub id: &'static str,
    /// What it is and why. Do not write the values of the configuration here.
    pub what: &'static str,
    /// Whether somebody can accept it.
    pub acceptable: bool,
}

impl Finding {
    /// Something that can be accepted.
    pub const fn new(id: &'static str, what: &'static str) -> Self {
        Self {
            id,
            what,
            acceptable: true,
        }
    }

    /// Something that nobody can accept.
    pub const fn fatal(id: &'static str, what: &'static str) -> Self {
        Self {
            acceptable: false,
            ..Self::new(id, what)
        }
    }
}

/// A part of the application that knows what is wrong with its configuration.
/// The application implements it for its own.
pub trait Reviewed {
    /// Everything that does not belong into production.
    fn review(&self) -> Vec<Finding>;
}

fn of_store(store: &impl Store) -> Option<Finding> {
    let what = "the journals are in the memory of the process and are gone with it";
    (!store.lends()).then_some(Finding::fatal("memory-store", what))
}

impl<S: Store> Reviewed for Client<S> {
    fn review(&self) -> Vec<Finding> {
        of_store(&self.store).into_iter().collect()
    }
}

impl<S: Store, A: Send + Sync + 'static> Reviewed for Runner<S, A> {
    fn review(&self) -> Vec<Finding> {
        let (is_short, is_silent) = self.weaknesses();
        let grace = "a step that must not be repeated can take longer than the grace, and waits for a person if the process ends meanwhile";
        let trouble = "no workflow tells of executions that fail or wait for a person";
        let found = [
            of_store(self.store()),
            is_short.then_some(Finding::new("short-grace", grace)),
            is_silent.then_some(Finding::new("silent-trouble", trouble)),
        ];
        found.into_iter().flatten().collect()
    }
}

/// Somebody answers for a [`Finding`] until a day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accepted {
    /// The id of the finding.
    pub id: String,
    /// Who answers for it.
    pub owner: String,
    /// Why.
    pub reason: String,
    /// The last day, such as `2027-03-31`, in UTC. Then it is in the way again.
    pub until: String,
}

/// What was found, and whether it is in the way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Judged {
    /// The id of the finding.
    pub id: &'static str,
    /// What it is.
    pub what: &'static str,
    /// Who has accepted it.
    pub accepted: Option<Accepted>,
    /// Why it is in the way.
    pub blocks: Option<&'static str>,
}

/// Everything that was found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Report {
    /// What it was looked at for.
    pub profile: Profile,
    /// All of it, also what was accepted.
    pub findings: Vec<Judged>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the configuration is not for production")?;
        for Judged {
            id, what, blocks, ..
        } in &self.findings
        {
            if let Some(why) = blocks {
                write!(f, "\n  {id}: {what} ({why})")?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for Report {}

/// The number of a day such as `2027-03-31`, from 1970 on.
fn day(text: &str) -> Option<i64> {
    let mut parts = text.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + i64::from(is_leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if text.len() != 10 || !(1..=12).contains(&month) || !(1..=days).contains(&day) {
        return None;
    }
    // Years that begin in March end with the day that not all of them have.
    let (year, month) = (year - i64::from(month < 3), (month + 9) % 12);
    let days = year * 365 + year / 4 - year / 100 + year / 400;
    Some(days + (month * 153 + 2) / 5 + day - 719_469)
}

fn judge(finding: Finding, accepted: &[Accepted], today: i64) -> Judged {
    let mut own = accepted.iter().filter(|accepted| accepted.id == finding.id);
    let (first, second) = (own.next(), own.next());
    let blocks = match first {
        _ if !finding.acceptable => Some("this cannot be accepted"),
        None => Some("nobody has accepted it"),
        Some(_) if second.is_some() => Some("it is accepted twice"),
        Some(it) if it.owner.trim().is_empty() => Some("nobody answers for it"),
        Some(it) if it.reason.trim().is_empty() => Some("it is accepted without a reason"),
        Some(it) => match day(&it.until) {
            None => Some("the day it is accepted until is not a day"),
            Some(last) if last < today => Some("it was accepted until a day that is over"),
            Some(_) => None,
        },
    };
    Judged {
        id: finding.id,
        what: finding.what,
        accepted: first.cloned(),
        blocks,
    }
}

/// Asks all parts of an application what does not belong into production.
///
/// # Errors
///
/// In production, the same report if anything in it is in the way. Do not start
/// then.
pub fn check(
    profile: Profile,
    parts: &[&dyn Reviewed],
    accepted: &[Accepted],
) -> Result<Report, Report> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let today = since.unwrap_or_default().as_secs() / 86_400;
    let mut findings: Vec<Judged> = Vec::new();
    for finding in parts.iter().flat_map(|part| part.review()) {
        // Two parts can say the same.
        if findings.iter().all(|other| other.id != finding.id) {
            findings.push(judge(finding, accepted, today as i64));
        }
    }
    let is_blocked = findings.iter().any(|finding| finding.blocks.is_some());
    let report = Report { profile, findings };
    if is_blocked && profile == Profile::Production {
        return Err(report);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::Flow;
    use crate::runner::Flows;
    use crate::step::{Cx, Failure};
    use crate::store::MemoryStore;
    use crate::trouble::Trouble;
    use std::time::Duration;

    struct Own(Vec<Finding>);

    impl Reviewed for Own {
        fn review(&self) -> Vec<Finding> {
            self.0.clone()
        }
    }

    fn accepted(id: &str, until: &str) -> Accepted {
        Accepted {
            id: id.into(),
            owner: "kim".into(),
            reason: "until the certificate is there".into(),
            until: until.into(),
        }
    }

    #[test]
    fn chk_001_everything_at_once() {
        let own = Own(vec![
            Finding::new("open-port", "it listens without TLS"),
            Finding::fatal("default-password", "it has the password of the example"),
        ]);
        let fine = Own(Vec::new());
        let same = Own(own.0[..1].to_vec());
        let parts: [&dyn Reviewed; 3] = [&own, &fine, &same];
        let report = check(Profile::Production, &parts, &[]).unwrap_err();
        let found: Vec<_> = report
            .findings
            .iter()
            .map(|it| (it.id, it.blocks))
            .collect();
        let expected = [
            ("open-port", Some("nobody has accepted it")),
            ("default-password", Some("this cannot be accepted")),
        ];
        assert_eq!(found, expected);
        let text = "the configuration is not for production
  open-port: it listens without TLS (nobody has accepted it)
  default-password: it has the password of the example (this cannot be accepted)";
        assert_eq!(report.to_string(), text);
        // The same is said while it is developed, and nothing is in the way.
        let relaxed = check(Profile::Development, &parts, &[]).unwrap();
        assert_eq!(relaxed.findings, report.findings);
        assert!(check(Profile::Production, &[&fine], &[]).is_ok());

        for (word, profile) in [
            ("\"development\"", Profile::Development),
            ("\"production\"", Profile::Production),
        ] {
            assert_eq!(serde_json::from_str::<Profile>(word).unwrap(), profile);
        }
        assert!(serde_json::from_str::<Profile>("\"prod\"").is_err());
    }

    #[test]
    fn chk_002_what_somebody_answers_for() {
        let port = Finding::new("open-port", "it listens without TLS");
        let password = Finding::fatal("default-password", "it has the password of the example");
        let later = || accepted("open-port", "9999-12-31");
        let report = check(Profile::Production, &[&Own(vec![port])], &[later()]).unwrap();
        assert_eq!(
            report.findings[0].accepted,
            Some(later()),
            "it stays in the report"
        );
        assert_eq!(report.findings[0].blocks, None);

        let nobody = Accepted {
            owner: " ".into(),
            ..later()
        };
        let silent = Accepted {
            reason: String::new(),
            ..later()
        };
        let today = day("2027-03-31").unwrap();
        for (accepted, blocks) in [
            (vec![accepted("open-port", "2027-03-31")], None),
            (
                vec![accepted("open-port", "2027-03-30")],
                Some("it was accepted until a day that is over"),
            ),
            (vec![later(), later()], Some("it is accepted twice")),
            (vec![nobody], Some("nobody answers for it")),
            (vec![silent], Some("it is accepted without a reason")),
            (
                vec![accepted("open-port", "soon")],
                Some("the day it is accepted until is not a day"),
            ),
            (
                vec![accepted("open", "2027-03-31")],
                Some("nobody has accepted it"),
            ),
        ] {
            assert_eq!(judge(port, &accepted, today).blocks, blocks);
        }
        let fatal = judge(
            password,
            &[accepted("default-password", "9999-12-31")],
            today,
        );
        assert_eq!(fatal.blocks, Some("this cannot be accepted"));
    }

    #[test]
    fn chk_002_days() {
        for (text, number) in [
            ("1970-01-01", Some(0)),
            ("1970-02-28", Some(58)),
            ("1970-03-01", Some(59)),
            ("2000-02-29", Some(11_016)),
            ("2000-03-01", Some(11_017)),
            ("2026-12-29", Some(20_816)),
            ("2027-13-01", None),
            ("2027-00-01", None),
            ("2027-01-32", None),
            ("2027-04-31", None),
            ("2027-02-29", None),
            ("2100-02-29", None),
            ("2028-02-29", Some(21_243)),
            ("2027-1-1", None),
            ("2027-01-1x", None),
            ("", None),
        ] {
            assert_eq!(day(text), number, "{text}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn chk_003_a_runner_and_its_store() {
        async fn step(_: Cx<()>, _: u32) -> Result<u32, Failure> {
            Ok(1)
        }
        async fn tell(_: Cx<()>, _: Trouble) -> Result<u32, Failure> {
            Ok(1)
        }
        let minutes = |count: u64| Duration::from_secs(60 * count);
        let client = Client::new(MemoryStore::new());
        let flow = Flow::<(), u32, _, _, _>::new("w").step("a", step);
        let flow = flow.timeout(minutes(2)).build();
        let runner = Runner::new(&client, (), Flows::new().with(flow.clone()));
        let ids = |part: &dyn Reviewed| -> Vec<_> {
            part.review().iter().map(|finding| finding.id).collect()
        };
        assert_eq!(ids(&client), ["memory-store"]);
        assert!(!client.review()[0].acceptable);
        assert_eq!(ids(&runner), ["memory-store", "silent-trouble"]);
        let runner = runner.grace(minutes(1));
        let all = ["memory-store", "short-grace", "silent-trouble"];
        assert_eq!(ids(&runner), all);
        let tells = Flow::<(), Trouble, _, _, _>::new("tell").step("a", tell);
        let tells = tells.timeout(minutes(1)).build();
        let flows = Flows::new().with(flow).on_trouble(tells);
        let runner = Runner::new(&client, (), flows).grace(minutes(2));
        assert_eq!(ids(&runner), ["memory-store"]);
    }
}
