//! Starting executions at certain times.

use crate::caller::{Actor, Caller};
use crate::client::{Client, StartError, checked_input};
use crate::flow::{Workflow, checked};
use crate::json::Json;
use crate::machine::record::Time;
use crate::mode::Mode;
use crate::runner::{BEAT, DEAD_AFTER, Flows, Shared};
use crate::schedule::{Advance, Entry, Missed, Overlap, Rule};
use crate::step::Data;
use crate::store::{self, Appended, Beside, Changed, Result, Store, StoreError};
use croner::Cron;
use croner::parser::{CronParser, FixedTimeRule, Seconds, Year};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use sha2::{Digest, Sha256};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast::error::RecvError;

/// A time that was longer ago is one that was missed.
const LATE: i64 = 60_000;

/// The times at which a workflow is started, see [`Flows::schedule`].
#[derive(Clone, Debug)]
pub struct Schedule {
    name: String,
    rule: Rule,
    cron: Cron,
    zone: TimeZone,
}

/// One time of a [`Schedule`]: what the input of an execution is made from.
///
/// It is the time of the plan, and not the one at which the execution begins.
/// That can be later, if no runner was there.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Tick {
    /// The time.
    pub at: SystemTime,
    /// The same in the time zone of the schedule: `2027-01-31T00:10:00+09:00`.
    pub local: String,
}

impl Schedule {
    /// Times such as `10 0 * * *` in a time zone such as `Asia/Seoul`: minute,
    /// hour, day of the month, month and day of the week. If both days are
    /// given, one of them is enough.
    ///
    /// Where the clocks change, a schedule with fixed minutes and hours runs
    /// once a day still: right after a time that does not exist, and at the
    /// first one of two. One that runs all the time, such as every ten minutes,
    /// follows the time that really passes.
    ///
    /// The name follows the rules of [`Flow::new`](crate::Flow::new) and has to
    /// stay the same: the store knows by it what was started already.
    ///
    /// # Panics
    ///
    /// If the name is not allowed, the expression or the time zone cannot be
    /// read, or there is no such time.
    pub fn cron(name: &str, cron: &str, zone: &str) -> Self {
        let parser = CronParser::builder()
            .seconds(Seconds::Disallowed)
            .year(Year::Disallowed)
            .fixed_time_rule(FixedTimeRule::NoWildcard)
            .build();
        let rule = Rule {
            cron: cron.to_owned(),
            zone: zone.to_owned(),
            overlap: Overlap::default(),
            missed: Missed::default(),
            tenant: None,
        };
        let schedule = Self {
            name: checked(name),
            rule,
            cron: parser
                .parse(cron)
                .unwrap_or_else(|why| panic!("{cron:?} is no cron expression: {why}")),
            zone: TimeZone::get(zone)
                .unwrap_or_else(|why| panic!("{zone:?} is no time zone: {why}")),
        };
        let some = Time(1_767_225_600_000);
        assert!(schedule.after(some).is_some(), "{cron:?} never comes");
        schedule
    }

    /// What happens if the execution before has not ended.
    #[must_use]
    pub fn overlap(mut self, overlap: Overlap) -> Self {
        self.rule.overlap = overlap;
        self
    }

    /// What happens to times that were missed.
    #[must_use]
    pub fn missed(mut self, missed: Missed) -> Self {
        self.rule.missed = missed;
        self
    }

    /// Starts the executions in this tenant. Without one they belong to none, and
    /// only callers for all tenants see them.
    #[must_use]
    pub fn tenant(mut self, tenant: impl Into<String>) -> Self {
        self.rule.tenant = Some(tenant.into());
        self
    }

    fn zoned(&self, time: Time) -> Option<ZonedDateTime> {
        let time = Timestamp::from_millisecond(time.0).ok()?;
        Some(time.to_zoned_datetime(self.zone.clone()))
    }

    /// The first time after this one.
    fn after(&self, time: Time) -> Option<Time> {
        let next = self.cron.find_next_occurrence(&self.zoned(time)?, false);
        let next = next.ok()?.timestamp().as_millisecond();
        // Below a second the search is not exact.
        (next > time.0).then_some(Time(next))
    }

    /// The last time up to this one, but none before `due`, which is one.
    fn last(&self, due: Time, now: Time) -> Time {
        let last = self.zoned(now).and_then(|now| {
            let last = self.cron.find_previous_occurrence(&now, true).ok()?;
            Some(Time(last.timestamp().as_millisecond()))
        });
        last.filter(|last| *last <= now)
            .map_or(due, |last| last.max(due))
    }

    fn tick(&self, time: Time) -> Tick {
        let local = self.zoned(time);
        let local = local.map(|local| local.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string());
        let since = Duration::from_millis(u64::try_from(time.0).unwrap_or(0));
        Tick {
            at: UNIX_EPOCH + since,
            local: local.unwrap_or_default(),
        }
    }
}

/// The same for everybody who has the same times for the same workflow.
fn fingerprint(schedule: &Schedule, workflow: &str) -> String {
    let text = serde_json::to_vec(&(&schedule.name, workflow, &schedule.rule));
    let hash = Sha256::digest(text.expect("texts"));
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

type Input = dyn Fn(Tick, usize) -> Result<Json, StartError> + Send + Sync;

/// A schedule with what it starts.
pub(crate) struct Timed {
    schedule: Schedule,
    workflow: String,
    fingerprint: String,
    input: Box<Input>,
}

impl<A> Flows<A> {
    /// Starts a workflow at certain times, with an input that is made from the
    /// time. However many runners have this, every time is one execution, also
    /// if a process dies meanwhile. Its id is `~`, the name of the schedule, `@`
    /// and the time.
    ///
    /// [`Workflow::allow`] is not asked: this is in the code of the application.
    /// The caller is `ranvier:schedule:` and the name.
    ///
    /// If another version of the application has other times under the same name,
    /// those of the store hold until no living runner has them any more.
    ///
    /// # Panics
    ///
    /// If the workflow was not [added](Self::with) before, or there is a schedule
    /// with the same name.
    #[must_use]
    pub fn schedule<I: Data, O>(
        mut self,
        schedule: Schedule,
        workflow: &Workflow<A, I, O>,
        input: impl Fn(Tick) -> I + Send + Sync + 'static,
    ) -> Self {
        let (name, workflow) = (&schedule.name, &workflow.plan.name);
        assert!(
            self.named(workflow).is_some(),
            "the schedule {name:?} starts {workflow:?}, which was not added before"
        );
        assert!(
            self.timed.iter().all(|timed| timed.schedule.name != *name),
            "two schedules have the name {name:?}"
        );
        let timed = Timed {
            workflow: workflow.clone(),
            fingerprint: fingerprint(&schedule, workflow),
            input: Box::new(move |tick, limit| {
                let input = catch_unwind(AssertUnwindSafe(|| input(tick)));
                checked_input(&input.map_err(|_| StartError::BadInput)?, limit)
            }),
            schedule,
        };
        self.timed.push(Arc::new(timed));
        self
    }

    /// The fingerprints of the schedules.
    pub(crate) fn schedules(&self) -> Vec<String> {
        let all = self.timed.iter();
        all.map(|timed| timed.fingerprint.clone()).collect()
    }
}

impl Timed {
    fn advance(&self, before: Option<&Entry>, next: Time) -> Advance {
        Advance {
            name: self.schedule.name.clone(),
            workflow: self.workflow.clone(),
            rule: self.schedule.rule.clone(),
            fingerprint: self.fingerprint.clone(),
            before: before.map(|entry| (entry.fingerprint.clone(), entry.next)),
            next,
            last: None,
            skips: false,
        }
    }
}

/// Starts what is due, as long as the runner runs.
pub(crate) async fn schedules_of<S: Store, A: Send + Sync + 'static>(shared: Arc<Shared<S, A>>) {
    let mut changes = shared.store.changes();
    let timed = shared.timed();
    loop {
        let next = match shared.takes_new() {
            true => shared.start_due(&timed).await,
            false => None,
        };
        let pause = next.map_or(BEAT, |next| shared.until(next).min(BEAT));
        let set = async {
            loop {
                match changes.recv().await {
                    Ok(Changed::One { .. }) => {}
                    Ok(Changed::Anything) | Err(RecvError::Lagged(_)) => return,
                    Err(RecvError::Closed) => std::future::pending().await,
                }
            }
        };
        tokio::select! {
            () = tokio::time::sleep(pause) => {}
            () = shared.mode_is_new.notified() => {}
            () = set => {}
        }
    }
}

impl<S: Store, A> Shared<S, A> {
    /// Starts what is due, and gives the next time.
    async fn start_due(&self, timed: &[Arc<Timed>]) -> Option<Time> {
        let entries = match self.store.schedules(DEAD_AFTER).await {
            Ok(entries) => entries,
            Err(error) => {
                tracing::warn!(%error, "cannot look for what is due");
                return None;
            }
        };
        let mut first = None;
        for timed in timed {
            let name = &timed.schedule.name;
            let entry = entries.iter().find(|entry| entry.name == *name);
            match self.tend(timed, entry).await {
                Ok(next) => first = [first, next].into_iter().flatten().min(),
                Err(error) => {
                    tracing::error!(name, %error, "a schedule could not start its workflow yet");
                }
            }
        }
        first
    }

    /// Does what is to be done for one schedule. Gives its next time, if that is
    /// known here.
    async fn tend(&self, timed: &Timed, entry: Option<&Entry>) -> Result<Option<Time>, StartError> {
        let (now, schedule) = (self.now(), &timed.schedule);
        let never = || StoreError::Corrupt("its next time cannot be found".into());
        let next = schedule.after(now).ok_or_else(never)?;
        let set = async |advance: Advance| {
            let is_set = self.store.set_schedule(&advance).await?;
            Ok(is_set.then_some(advance.next))
        };
        let Some(entry) = entry else {
            return set(timed.advance(None, next)).await;
        };
        let is_own = entry.fingerprint == timed.fingerprint;
        if entry.held || !is_own && entry.has_runner {
            return Ok(None);
        }
        let Some(due) = entry.next else {
            return set(timed.advance(Some(entry), next)).await;
        };
        if !is_own {
            // A time that the other one has not come to is not lost.
            let since = Time(due.min(now).0 - 1);
            let next = schedule.after(since).ok_or_else(never)?;
            return set(timed.advance(Some(entry), next)).await;
        }
        if due > now {
            return Ok(Some(due));
        }
        let last = schedule.last(due, now);
        let mut advance = timed.advance(Some(entry), next);
        let is_missed = schedule.rule.missed == Missed::Skip && now.0 - last.0 > LATE;
        advance.skips = schedule.rule.overlap == Overlap::Skip && entry.is_running;
        if is_missed || advance.skips {
            return set(advance).await;
        }
        self.start(timed, last, advance).await
    }

    async fn start(
        &self,
        timed: &Timed,
        time: Time,
        mut advance: Advance,
    ) -> Result<Option<Time>, StartError> {
        let name = &timed.schedule.name;
        let Some(known) = self.named(&timed.workflow) else {
            return Err(StoreError::Corrupt("its workflow is gone".into()).into());
        };
        let mut caller = Caller::new(Actor::library(&format!("schedule:{name}")).subject);
        caller.tenant.clone_from(&timed.schedule.rule.tenant);
        let at = Timestamp::from_millisecond(time.0);
        let at = at.map_err(|error| StoreError::Corrupt(error.to_string()))?;
        let id = format!("~{name}@{at}");
        let input = (timed.input)(timed.schedule.tick(time), self.store.value_limit())?;
        let client = Client::new(self.store.clone()).by(caller);
        let new = client.prepare_json(&known.plan, &id, input).await?;
        let next = advance.next;
        advance.last = Some(id.clone());
        let mut change = new.change();
        change
            .beside
            .push(Beside::Advance(Box::new(advance.clone())));
        match store::write(&self.store, None, &change).await? {
            Appended::Written => Ok(Some(next)),
            Appended::NotAccepting => Ok(None),
            Appended::NotSealed => Err(StartError::CodecRequired),
            // Another runner was first. Or the clock was set back, and this time
            // has had its execution.
            Appended::Changed(_) if self.store.load(None, &id).await?.is_some() => {
                self.store.set_schedule(&advance).await?;
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn takes_new(&self) -> bool {
        self.may_begin() && self.mode() == Mode::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Time {
        let time: Timestamp = text.parse().unwrap();
        Time(time.as_millisecond())
    }

    /// Some times after this one, in the time zone of the schedule.
    fn times(cron: &str, zone: &str, since: &str, count: usize) -> Vec<String> {
        let schedule = Schedule::cron("s", cron, zone);
        let mut time = at(since);
        let mut times = Vec::new();
        for _ in 0..count {
            time = schedule.after(time).unwrap();
            times.push(schedule.tick(time).local);
        }
        times
    }

    /// It is in stores. With another one the times of a schedule would be taken for new.
    #[test]
    fn jrn_008_the_fingerprint_of_a_schedule() {
        let plain = Schedule::cron("s", "0 3 * * *", "Asia/Seoul");
        let full = plain.clone().overlap(Overlap::Start);
        let full = full.missed(Missed::Skip).tenant("t");
        assert_eq!(
            fingerprint(&plain, "w"),
            "1b1a37f709a65490cb71c56987bbaba4e6a460f841f1235396ee93f5ab0f9eec"
        );
        assert_eq!(
            fingerprint(&full, "w"),
            "e303e030933553e00a225e5aa10fb0d978c5d43e3ef7a659e0bc84bc6280852e"
        );
    }

    #[test]
    fn sch_004_where_the_clocks_change() {
        // They go from 2:00 to 3:00 on 14 March 2027, and back on 7 November.
        let new_york = "America/New_York";
        let (spring, autumn) = ("2027-03-13T12:00:00Z", "2027-11-06T12:00:00Z");
        assert_eq!(
            times("30 2 * * *", new_york, spring, 2),
            ["2027-03-14T03:00:00-04:00", "2027-03-15T02:30:00-04:00"]
        );
        assert_eq!(
            times("30 1 * * *", new_york, autumn, 2),
            ["2027-11-07T01:30:00-04:00", "2027-11-08T01:30:00-05:00"]
        );
        // Some fixed hours are fixed as well.
        assert_eq!(
            times("30 1,13 * * *", new_york, autumn, 4)[1..],
            [
                "2027-11-07T01:30:00-04:00",
                "2027-11-07T13:30:00-05:00",
                "2027-11-08T01:30:00-05:00"
            ]
        );
        assert_eq!(
            times("*/30 * * * *", new_york, "2027-11-07T05:00:00Z", 5),
            [
                "2027-11-07T01:30:00-04:00",
                "2027-11-07T01:00:00-05:00",
                "2027-11-07T01:30:00-05:00",
                "2027-11-07T02:00:00-05:00",
                "2027-11-07T02:30:00-05:00"
            ]
        );
        assert_eq!(
            times("*/30 * * * *", new_york, "2027-03-14T06:30:00Z", 2),
            ["2027-03-14T03:00:00-04:00", "2027-03-14T03:30:00-04:00"]
        );
        // The last one before a moment is the same one.
        for (cron, now, last) in [
            ("30 1 * * *", "2027-11-07T07:00:00Z", "2027-11-07T05:30:00Z"),
            ("30 2 * * *", "2027-03-14T08:00:00Z", "2027-03-14T07:00:00Z"),
            ("30 2 * * *", "2027-03-14T07:00:00Z", "2027-03-14T07:00:00Z"),
        ] {
            let schedule = Schedule::cron("s", cron, new_york);
            let due = at("2027-01-01T00:00:00Z");
            assert_eq!(schedule.last(due, at(now)), at(last), "{cron} at {now}");
        }
    }

    #[test]
    fn sch_004_the_time_zone_counts() {
        let nightly = times("10 0 * * *", "Asia/Seoul", "2026-12-29T15:09:59.999Z", 2);
        let expected = ["2026-12-30T00:10:00+09:00", "2026-12-31T00:10:00+09:00"];
        assert_eq!(nightly, expected);
        let after = times("10 0 * * *", "Asia/Seoul", "2026-12-29T15:10:00Z", 1);
        assert_eq!(after, expected[1..]);
        // Either of the days is enough.
        let days = times("0 9 1 * MON", "UTC", "2027-02-01T10:00:00Z", 5);
        assert_eq!(
            days[3..],
            ["2027-03-01T09:00:00+00:00", "2027-03-08T09:00:00+00:00"]
        );
        // One that comes every four years.
        let leap = times("0 0 29 2 *", "UTC", "2027-01-01T00:00:00Z", 1);
        assert_eq!(leap, ["2028-02-29T00:00:00+00:00"]);
    }

    #[test]
    fn what_is_no_schedule() {
        for (name, cron, zone) in [
            ("a/b", "0 0 * * *", "UTC"),
            ("a", "0 0 * *", "UTC"),
            ("a", "0 0 0 * * *", "UTC"),
            ("a", "61 0 * * *", "UTC"),
            ("a", "0 0 30 2 *", "UTC"),
            ("a", "0 0 * * *", "Mars/Base"),
        ] {
            let made = catch_unwind(|| Schedule::cron(name, cron, zone));
            assert!(made.is_err(), "{name} {cron} {zone}");
        }
    }
}
