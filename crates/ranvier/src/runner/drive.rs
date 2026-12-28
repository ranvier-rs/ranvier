//! One execution, as long as this runner has something to do with it.

use super::attempt::{Key, attempt};
use super::{BEAT, READ_AGAIN, Read, Shared};
use crate::client::Prepared;
use crate::flow::{Code, Ready};
use crate::machine::decide::Answered;
use crate::machine::next::{Answer, next};
use crate::machine::plan::{Node, Plan, Step};
use crate::machine::record::{Cause, Record, Started, Time};
use crate::machine::state::{At, Done, Lane, State};
use crate::machine::view::{Due, Phase};
use crate::step::{Attempt, Cx, Stop};
use crate::store::{Change, Head, Loaded, Positions, Result, Store, read};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{oneshot, watch};
use tokio::task::{Id, JoinError, JoinSet};
use uuid::Uuid;

pub(super) struct Drive<S: Store, A> {
    shared: Arc<Shared<S, A>>,
    id: String,
    revision: u64,
    plan: Arc<Plan>,
    code: Arc<[Code<A>]>,
    started: Started,
    state: State,
    positions: Positions,
    /// The runner it belongs to, as far as this one has read.
    owner: Option<Uuid>,
    /// The first write takes the execution over: from this moment on the
    /// attempts of the runner before are lost.
    takes_over: Option<TakesOver<S>>,
    /// The highest revision anybody has heard of.
    heard: watch::Receiver<u64>,
    attempts: JoinSet<(Key, Answered)>,
    open: HashMap<Key, Open>,
    /// Answers that are not written yet. They are kept as they are and not as
    /// records: what they mean depends on what others write meanwhile.
    answers: Vec<(Key, Answered)>,
}

/// An attempt whose answer is not written yet.
struct Open {
    stop: watch::Sender<Option<Stop>>,
    /// Nothing if it never began.
    task: Option<Id>,
}

enum TakesOver<S: Store> {
    /// An execution that is not in the store yet, and whom to tell.
    New(Arc<Plan>, oneshot::Sender<Result<bool>>),
    /// One that belonged to nobody, or to a runner without a sign of life.
    Claimed(Option<S::Hold>, Option<Uuid>),
}

/// An attempt that may begin once its record is written.
struct Launch<A> {
    key: Key,
    ready: Ready<A>,
    limit: Duration,
    idempotency_key: String,
}

/// What to write next, and what follows from it.
struct Decided<A> {
    state: State,
    records: Vec<Record>,
    launches: Vec<Launch<A>>,
    head: Head,
    /// The drive is over with this write.
    leaves: bool,
}

impl<S: Store, A: Send + Sync + 'static> Drive<S, A> {
    pub(super) fn new(
        shared: &Arc<Shared<S, A>>,
        new: Prepared,
        heard: watch::Receiver<u64>,
        tell: oneshot::Sender<Result<bool>>,
    ) -> Option<Self> {
        let (plan, code) = shared.flow(&new.started.plan)?;
        Some(Self {
            id: new.id,
            revision: 0,
            state: State::new(&plan, new.started.input.clone()),
            plan,
            code,
            started: new.started,
            positions: Positions::new(),
            owner: Some(shared.id),
            takes_over: Some(TakesOver::New(new.plan, tell)),
            heard,
            attempts: JoinSet::new(),
            open: HashMap::new(),
            answers: Vec::new(),
            shared: shared.clone(),
        })
    }

    pub(super) fn claimed(
        shared: &Arc<Shared<S, A>>,
        loaded: Loaded,
        (folded, code): Read<A>,
        hold: Option<S::Hold>,
        heard: watch::Receiver<u64>,
    ) -> Self {
        Self {
            shared: shared.clone(),
            id: loaded.id,
            revision: loaded.revision,
            plan: folded.plan,
            code,
            started: folded.started,
            state: folded.state,
            positions: loaded.head.positions,
            owner: Some(shared.id),
            takes_over: Some(TakesOver::Claimed(hold, loaded.head.owner)),
            heard,
            attempts: JoinSet::new(),
            open: HashMap::new(),
            answers: Vec::new(),
        }
    }

    fn is_mine(&self) -> bool {
        self.owner == Some(self.shared.id)
    }

    /// Goes on until there is nothing to do now; the time of the next thing, if
    /// that is known.
    pub(super) async fn run(mut self) -> Option<Time> {
        loop {
            let decided = self.decide();
            let is_written =
                decided.records.is_empty() && self.takes_over.is_none() && !decided.leaves;
            if !is_written {
                let (leaves, wake_at) = (decided.leaves, decided.head.wake_at);
                match self.write(decided).await {
                    Written::Yes if leaves => return wake_at,
                    Written::Yes | Written::Changed => {}
                    Written::Never => return None,
                }
                if !self.answers.is_empty() {
                    continue;
                }
            }
            if self.open.is_empty() && !self.is_mine() {
                return None;
            }
            self.ask_to_stop();
            self.wait().await;
            if *self.heard.borrow_and_update() > self.revision && !self.refresh().await {
                return None;
            }
        }
    }

    /// Everything that follows from the state and the answers, as one write.
    fn decide(&self) -> Decided<A> {
        let now = self.shared.now();
        let plan = &*self.plan;
        let mut state = self.state.clone();
        let mut records = Vec::new();
        if let Some(TakesOver::New(..)) = self.takes_over {
            records.push(Record::Started(self.started.clone()));
        }
        let write = |state: &mut State, records: &mut Vec<Record>, record: Record| {
            state
                .apply(plan, &record)
                .expect("what the state machine decides fits");
            records.push(record);
        };
        for (key, answered) in &self.answers {
            let answered = answered.clone();
            let written = match is_open(&state, plan, key) {
                Some(at) if key.undo => vec![state.answer_undo(plan, &at, answered, now)],
                Some(at) => state.answer(plan, &at, answered, now),
                None => state.late(plan, &key.step, key.undo, key.attempt, answered, now),
            };
            written
                .into_iter()
                .for_each(|record| write(&mut state, &mut records, record));
        }
        if self.is_mine() {
            for record in self.forgotten(&state, now) {
                write(&mut state, &mut records, record);
            }
        }
        let mut launches = Vec::new();
        let mut unread = None;
        while self.is_mine() {
            let mut goes_on = false;
            for answer in next(plan, &state) {
                let begins = |time: Option<Time>| {
                    time.is_none_or(|time| time <= now) && self.shared.may_begin()
                };
                match answer {
                    Answer::End(end) => write(&mut state, &mut records, Record::Ended(end)),
                    Answer::Run { at, not_before } if begins(not_before) => {
                        match self.launch(&state, &at) {
                            Ok(launch) => {
                                launches.push(launch);
                                let record = state.begin(plan, &at, &self.started.key);
                                write(&mut state, &mut records, record);
                            }
                            Err(_) => _ = unread.get_or_insert_with(|| state.address(plan, &at)),
                        }
                        continue;
                    }
                    Answer::Undo { at, not_before } if begins(not_before) => {
                        match self.launch_undo(&state, &at) {
                            Ok(launch) => {
                                launches.push(launch);
                                let record = state.begin_undo(plan, &at, &self.started.key);
                                write(&mut state, &mut records, record);
                            }
                            Err(_) => _ = unread.get_or_insert_with(|| state.address(plan, &at)),
                        }
                        continue;
                    }
                    _ => continue,
                }
                goes_on = true;
            }
            if !goes_on {
                break;
            }
        }
        // The key is in the record: a later attempt has that of the first one.
        for launch in &mut launches {
            launch.idempotency_key = begun_with(&records, &launch.key);
        }

        let answered = |key: &Key| self.answers.iter().any(|(other, _)| other == key);
        let leaves = launches.is_empty() && self.open.keys().all(answered);
        let view = state.view(plan);
        let mut head = Head {
            phase: view.phase,
            step: view.step,
            reason: view.reason,
            stands: view.stands,
            wake_at: view.due.map(|due| match due {
                Due::Now => now,
                Due::At(time) => time,
            }),
            owner: if self.is_mine() && leaves {
                None
            } else {
                self.owner
            },
            plan: self.plan.fingerprint(),
            positions: self.positions.clone(),
        };
        if let Some(step) = unread
            && leaves
        {
            head.phase = Phase::Held;
            head.step = Some(step);
            head.reason = Some("this build cannot read a value the step needs".to_owned());
            head.stands = true;
            head.wake_at = Some(now.after(READ_AGAIN));
        }
        Decided {
            state,
            records,
            launches,
            head,
            leaves,
        }
    }

    /// Attempts of this execution that nobody works on.
    fn forgotten(&self, state: &State, now: Time) -> Vec<Record> {
        let plan = &*self.plan;
        let mut records = Vec::new();
        for answer in next(plan, state) {
            let (at, undo) = match &answer {
                Answer::Busy { at } => (at, false),
                Answer::UndoBusy { at } => (at, true),
                _ => continue,
            };
            if self.open.contains_key(&key(state, plan, at, undo)) {
                continue;
            }
            match &self.takes_over {
                Some(TakesOver::Claimed(_, before)) => {
                    let before = before.map_or_else(|| "nobody".to_owned(), |id| id.to_string());
                    if undo {
                        records.push(state.lose_undo(plan, at, &before, now));
                    } else {
                        records.extend(state.lose(plan, at, &before, now));
                    }
                }
                // The confirmation of the write was lost, so that this runner
                // never began the effect.
                _ if undo => records.push(state.answer_undo(plan, at, Answered::Stopped, now)),
                _ => records.extend(state.answer(plan, at, Answered::Stopped, now)),
            }
        }
        records
    }

    fn launch(&self, state: &State, at: &At) -> serde_json::Result<Launch<A>> {
        let (step, code, lane) = self.find(state, at);
        let Code::Step { run, instead, .. } = code else {
            unreachable!("only steps begin")
        };
        let run = if lane.now.instead {
            instead.as_ref().unwrap_or(run)
        } else {
            run
        };
        Ok(Launch {
            key: Key {
                step: state.address(&self.plan, at),
                undo: false,
                attempt: lane.now.attempt + 1,
            },
            ready: run(lane.input_of(at.node))?,
            limit: step.policy(lane.now.instead).timeout,
            idempotency_key: String::new(),
        })
    }

    fn launch_undo(&self, state: &State, at: &At) -> serde_json::Result<Launch<A>> {
        let (step, code, lane) = self.find(state, at);
        let (
            Code::Step {
                undo: Some(run), ..
            },
            Some(Done::Step { output, undo, .. }),
        ) = (code, lane.done.get(at.node))
        else {
            unreachable!("only steps with an undo are undone")
        };
        Ok(Launch {
            key: Key {
                step: state.address(&self.plan, at),
                undo: true,
                attempt: undo.attempt + 1,
            },
            ready: run(lane.input_of(at.node), output)?,
            limit: step.policy.timeout,
            idempotency_key: String::new(),
        })
    }

    /// A step, its code, and the lane it is in.
    fn find<'a>(&'a self, state: &'a State, at: &At) -> (&'a Step, &'a Code<A>, &'a Lane) {
        let mut code = &self.code;
        for &(node, index) in &at.path {
            let Code::Lanes(lanes) = &code[node] else {
                unreachable!("a path leads through lanes")
            };
            code = &lanes[index];
        }
        let (plan, lane) = state.lane(&self.plan, &at.path);
        let Node::Step(step) = &plan.nodes[at.node] else {
            unreachable!("only steps have code of their own")
        };
        (step, &code[at.node], lane)
    }

    async fn write(&mut self, decided: Decided<A>) -> Written {
        let (hold, birth) = match &mut self.takes_over {
            Some(TakesOver::Claimed(hold, _)) => (hold.take(), None),
            Some(TakesOver::New(plan, _)) => (None, Some(plan.clone())),
            None => (None, None),
        };
        let change = Change {
            id: self.id.clone(),
            expect: self.revision,
            write: Uuid::new_v4(),
            records: decided.records,
            head: decided.head,
            birth,
        };
        let written = match self.shared.store.append(hold, &change).await {
            Ok(written) => written.is_ok(),
            Err(error) => {
                tracing::warn!(execution = self.id, %error, "a write was not confirmed");
                let store = &self.shared.store;
                let ask = || store.is_written(&change.id, change.write);
                self.shared.until_it_answers(ask).await
            }
        };
        if !written {
            if let Some(TakesOver::New(_, tell)) = self
                .takes_over
                .take_if(|takes| matches!(takes, TakesOver::New(..)))
            {
                _ = tell.send(Ok(false));
                return Written::Never;
            }
            return if self.refresh().await {
                Written::Changed
            } else {
                Written::Never
            };
        }
        self.revision += 1;
        self.state = decided.state;
        self.owner = change.head.owner;
        if let Some(TakesOver::New(_, tell)) = self.takes_over.take() {
            _ = tell.send(Ok(true));
        }
        for (key, _) in std::mem::take(&mut self.answers) {
            self.open.remove(&key);
        }
        for launch in decided.launches {
            self.begin(launch);
        }
        Written::Yes
    }

    /// Begins an attempt that is in the journal.
    fn begin(&mut self, launch: Launch<A>) {
        let (stop, stopped) = watch::channel(None);
        let key = launch.key.clone();
        // The last look before the effect: the write may have taken long.
        if !self.shared.may_begin() {
            self.open.insert(key.clone(), Open { stop, task: None });
            self.answers.push((key, Answered::Stopped));
            return;
        }
        let cx = Cx::new(
            self.shared.app.clone(),
            Attempt {
                execution: self.id.clone(),
                key: launch.idempotency_key,
                number: launch.key.attempt,
                caller: self.started.caller.clone(),
                input: self.started.input.clone(),
                stop: stopped,
            },
        );
        let limit = self.shared.store.value_limit();
        let work = attempt(launch.ready, cx, launch.limit, limit);
        let task = self.attempts.spawn(async move { (launch.key, work.await) });
        let task = Some(task.id());
        self.open.insert(key, Open { stop, task });
    }

    fn was_asked(&self, key: &Key) -> bool {
        let open = self.open.get(key);
        open.is_some_and(|open| open.stop.borrow().is_some())
    }

    fn take(&mut self, done: Result<(Key, Answered), JoinError>) {
        match done {
            // Whoever asked may have taken it back since.
            Ok((key, Answered::Interrupted)) if self.was_asked(&key) => {
                self.answers.push((key, Answered::Stopped));
            }
            Ok(answer) => self.answers.push(answer),
            // It panicked while its future was dropped.
            Err(error) => {
                let is_it = |(_, open): &(&Key, &Open)| open.task == Some(error.id());
                if let Some((key, _)) = self.open.iter().find(is_it) {
                    let reason = "it panicked".to_owned();
                    let answered = Answered::Accident(Cause::Fault, reason);
                    self.answers.push((key.clone(), answered));
                }
            }
        }
    }

    /// Reads again what others wrote. False if the execution is gone, or
    /// another runner has it and nothing is left to do here.
    async fn refresh(&mut self) -> bool {
        let store = &self.shared.store;
        let again = || async {
            match store.load(None, &self.id).await? {
                Some(loaded) => read(store, &loaded)
                    .await
                    .map(|folded| Some((loaded, folded))),
                None => Ok(None),
            }
        };
        let Some((loaded, folded)) = self.shared.until_it_answers(again).await else {
            return false;
        };
        self.revision = loaded.revision;
        self.plan = folded.plan;
        self.state = folded.state;
        self.positions = loaded.head.positions;
        if let Some(TakesOver::Claimed(..)) = self.takes_over.take() {
            // Somebody was faster.
            self.owner = loaded.head.owner.filter(|owner| *owner != self.shared.id);
            return false;
        }
        self.owner = loaded.head.owner;
        self.is_mine() || !self.open.is_empty()
    }

    /// Tells the steps that are under way what is asked of them.
    fn ask_to_stop(&self) {
        for (key, Open { stop, .. }) in &self.open {
            let why = match is_open(&self.state, &self.plan, key) {
                _ if self.shared.stops() => Some(Stop::Shutdown),
                Some(at) if !key.undo => {
                    let lane = self.state.lane(&self.plan, &at.path).1;
                    if lane.stops(self.state.cancel.is_some()) {
                        Some(Stop::Cancel)
                    } else if lane.stops(self.state.halts(&self.plan, &at.path)) {
                        Some(Stop::Refused)
                    } else {
                        self.state.paused.then_some(Stop::Pause)
                    }
                }
                _ => self.state.paused.then_some(Stop::Pause),
            };
            stop.send_if_modified(|now| {
                let is_new = why.is_some() && *now != why;
                if is_new {
                    *now = why;
                }
                is_new
            });
        }
    }

    /// Until an attempt has an answer, somebody else writes, another lane has
    /// something to do, or the process ends.
    async fn wait(&mut self) {
        let due = self.state.view(&self.plan).due;
        let pause = match due {
            Some(Due::At(time)) if self.is_mine() => self.shared.until(time),
            // The runner may not begin at the moment.
            Some(Due::Now) if self.is_mine() => BEAT,
            _ => Duration::MAX,
        };
        tokio::select! {
            Some(done) = self.attempts.join_next() => self.take(done),
            _ = self.heard.changed() => {}
            () = sleep(pause) => {}
            () = self.shared.grace_is_over() => {
                self.attempts.abort_all();
                self.attempts = JoinSet::new();
                for key in self.open.keys() {
                    let reason = "the process ended before the step did".to_owned();
                    self.answers.push((key.clone(), Answered::Accident(Cause::Fault, reason)));
                }
            }
            () = self.shared.stop_begins(), if !self.open.values().all(|open| *open.stop.borrow() == Some(Stop::Shutdown)) => {}
        }
        while let Some(done) = self.attempts.try_join_next() {
            self.take(done);
        }
    }
}

enum Written {
    Yes,
    /// Somebody else wrote first. What to do is decided again.
    Changed,
    /// The execution is not for this runner any more.
    Never,
}

async fn sleep(pause: Duration) {
    if pause == Duration::MAX {
        std::future::pending().await
    } else {
        tokio::time::sleep(pause).await;
    }
}

fn key(state: &State, plan: &Plan, at: &At, undo: bool) -> Key {
    let lane = state.lane(plan, &at.path).1;
    let attempt = match lane.done.get(at.node) {
        Some(Done::Step { undo, .. }) => undo.attempt,
        _ => lane.now.attempt,
    };
    Key {
        step: state.address(plan, at),
        undo,
        attempt,
    }
}

/// Where this attempt is waited for, if it still is.
fn is_open(state: &State, plan: &Plan, key: &Key) -> Option<At> {
    let at = state.at(plan, &key.step)?;
    let lane = state.lane(plan, &at.path).1;
    let is_open = match lane.done.get(at.node) {
        Some(Done::Step { undo, .. }) => key.undo && undo.open && undo.attempt == key.attempt,
        Some(Done::Lanes { .. }) => false,
        None => !key.undo && lane.now.open && lane.now.attempt == key.attempt,
    };
    is_open.then_some(at)
}

/// The idempotency key in the record of this attempt.
fn begun_with(records: &[Record], launch: &Key) -> String {
    let found = records.iter().rev().find_map(|record| match record {
        Record::Began { step, key, .. } if !launch.undo && *step == launch.step => Some(key),
        Record::UndoBegan { step, key, .. } if launch.undo && *step == launch.step => Some(key),
        _ => None,
    });
    found.cloned().unwrap_or_default()
}
