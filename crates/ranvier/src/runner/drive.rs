//! One execution, as long as this runner has something to do with it.

use super::attempt::{Key, Said, Word, attempt};
use super::{BEAT, READ_AGAIN, Read, Shared, Told};
use crate::caller::Actor;
use crate::client::{Prepared, StartError};
use crate::codec::{self, Seal};
use crate::flow::{Code, Does, Ready};
use crate::json::Json;
use crate::machine::decide::Answered;
use crate::machine::next::{Answer, next};
use crate::machine::plan::{Kind, Node, Plan, Step, UndoKind};
use crate::machine::record::{Cause, End, Record, Request, Started, Time};
use crate::machine::state::{At, Done, Folded, Lane, State};
use crate::machine::view::{Due, Phase};
use crate::step::{Attempt, Cx, Stop};
use crate::store::{
    self, Appended, Beside, Birth, Call, Change, Ends, Head, Loaded, Position, Positions, Result,
    Store, StoreError, read,
};
use crate::stream::{Mark, Outflow, Outlet};
use crate::trace::Traces;
use crate::trouble::is_alert;
use crate::upgrade::{Known, take_over};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{Id, JoinError, JoinSet};
use tracing::{Instrument, Span};
use uuid::Uuid;

/// How many executions one write starts at most. More would keep the lock of
/// this one for too long.
const STARTS_AT_ONCE: usize = 100;

pub(super) struct Drive<S: Store, A> {
    shared: Arc<Shared<S, A>>,
    id: String,
    revision: u64,
    /// How many records there are.
    records: u64,
    seal: Option<Seal>,
    /// What waits for a person according to its row, by step and reason.
    held: Vec<(String, String)>,
    plan: Arc<Plan>,
    code: Arc<[Code<A>]>,
    started: Started,
    state: State,
    /// Of the executions it waits for. Whenever one of them ends, this one gets
    /// a new revision and is read again.
    ends: Ends,
    positions: Positions,
    /// The runner it belongs to, as far as this one has read.
    owner: Option<Uuid>,
    /// The first write takes the execution over: from this moment on the
    /// attempts of the runner before are lost.
    takes_over: Option<TakesOver<S>>,
    /// The first record, if it was taken over from another definition.
    adopted: Option<Record>,
    /// How often the runner had exchanged a definition when this one was looked
    /// up, and whether the runner had it still.
    exchanges: usize,
    is_known: bool,
    /// Another runner has taken it over with another version. What the attempts
    /// here give is not what the steps of that one give.
    is_foreign: bool,
    /// The highest revision anybody has heard of.
    heard: watch::Receiver<u64>,
    attempts: JoinSet<Said<S>>,
    open: HashMap<Key, Open>,
    /// Answers that are not written yet. They are kept as they are and not as
    /// records: what they mean depends on what others write meanwhile.
    answers: Vec<Said<S>>,
    /// The consumer of a stream, who is in this process or nowhere.
    outlet: Option<Outlet>,
    /// How far the stream says it has come. Not written yet.
    marks: Vec<Mark>,
    marked: mpsc::UnboundedReceiver<Mark>,
    marker: mpsc::UnboundedSender<Mark>,
    /// Whether what follows from the end of the process is decided.
    knows_the_end: bool,
    /// Writes in a row that the store did not take.
    failures: u32,
}

/// An attempt whose answer is not written yet.
struct Open {
    stop: watch::Sender<Option<Stop>>,
    /// Nothing if it never began.
    task: Option<Id>,
    needs_sql: bool,
    /// Hands out items.
    streams: bool,
}

enum TakesOver<S: Store> {
    /// An execution that is not in the store yet, and whom to tell.
    New(Birth, oneshot::Sender<Told>),
    /// One that belonged to nobody, or to a runner without a sign of life.
    Claimed(Option<S::Hold>, Option<Uuid>),
}

/// An attempt that may begin once its record is written.
struct Launch<A> {
    key: Key,
    ready: Ready<A>,
    limit: Duration,
    idle: Option<Duration>,
    streams: bool,
    /// Empty until the record is there that has it.
    idempotency_key: String,
    needs_sql: bool,
}

/// What to write next, and what follows from it.
struct Decided<A> {
    state: State,
    records: Vec<Record>,
    launches: Vec<Launch<A>>,
    head: Head,
    /// The answers that are in it, by their place in the list.
    answers: Vec<usize>,
    /// What waits for a person then.
    held: Vec<(String, String)>,
    /// How many of the marks are in it.
    marks: usize,
    /// When it was decided.
    now: Time,
    /// The executions that its steps start or ask to cancel.
    beside: Vec<Beside>,
    /// There is more to begin at once.
    has_more: bool,
    /// The drive is over with this write.
    leaves: bool,
}

/// How many attempts are under way in the lanes of every `each`, by its place.
#[derive(Default)]
struct Crowds(HashMap<At, usize>);

impl<S: Store, A: Send + Sync + 'static> Drive<S, A> {
    pub(super) fn new(
        shared: &Arc<Shared<S, A>>,
        new: Prepared,
        heard: watch::Receiver<u64>,
        tell: oneshot::Sender<Told>,
        outlet: Option<Outlet>,
    ) -> Option<Self> {
        let Known { plan, code, .. } = shared.flow(&new.started.plan)?;
        let (marker, marked) = mpsc::unbounded_channel();
        Some(Self {
            id: new.id,
            revision: 0,
            records: 0,
            seal: new.seal,
            held: Vec::new(),
            state: State::new(&plan, new.started.input.clone()),
            plan,
            code,
            started: new.started,
            ends: Ends::default(),
            positions: Positions::new(),
            owner: Some(shared.id),
            takes_over: Some(TakesOver::New(new.birth, tell)),
            adopted: None,
            exchanges: 0,
            is_known: true,
            is_foreign: false,
            heard,
            attempts: JoinSet::new(),
            open: HashMap::new(),
            answers: Vec::new(),
            outlet,
            marks: Vec::new(),
            marked,
            marker,
            knows_the_end: false,
            failures: 0,
            shared: shared.clone(),
        })
    }

    pub(super) fn claimed(
        shared: &Arc<Shared<S, A>>,
        loaded: Loaded,
        (folded, ends, code): Read<A>,
        hold: Option<S::Hold>,
        heard: watch::Receiver<u64>,
    ) -> Self {
        let (marker, marked) = mpsc::unbounded_channel();
        Self {
            shared: shared.clone(),
            id: loaded.id,
            revision: loaded.revision,
            records: loaded.records.len() as u64,
            seal: loaded.seal,
            held: held(&loaded.head, &folded),
            plan: folded.plan,
            code,
            started: folded.started,
            state: folded.state,
            ends,
            positions: loaded.head.positions,
            owner: Some(shared.id),
            takes_over: Some(TakesOver::Claimed(hold, loaded.head.owner)),
            adopted: None,
            exchanges: 0,
            is_known: true,
            is_foreign: false,
            heard,
            attempts: JoinSet::new(),
            open: HashMap::new(),
            answers: Vec::new(),
            outlet: None,
            marks: Vec::new(),
            marked,
            marker,
            knows_the_end: false,
            failures: 0,
        }
    }

    /// With this record in its first write.
    pub(super) fn after(self, adopted: Option<Record>) -> Self {
        Self { adopted, ..self }
    }

    /// Goes on with what the runner has now for this definition.
    fn look_at_the_code(&mut self) {
        let exchanges = self.shared.exchanges.load(Ordering::SeqCst);
        if exchanges == self.exchanges {
            return;
        }
        self.exchanges = exchanges;
        let known = self.shared.flow(&self.plan.fingerprint());
        self.is_known = known.is_some();
        if let Some(known) = known {
            (self.plan, self.code) = (known.plan, known.code);
        }
    }

    /// Whether it goes on with the definition that the runner has instead by
    /// now. Nothing more begins with the old one then.
    ///
    /// A stream goes on to its end: its consumer is here. And an attempt that was
    /// under way can lead to where the new one has no place for it: an execution
    /// must not be left without any definition.
    fn is_replaced(&self, state: &State, positions: &Positions) -> bool {
        if self.is_known || self.has_consumer() && state.needs_consumer(&self.plan) {
            return false;
        }
        let Some(known) = self.shared.named(&self.plan.name) else {
            return false;
        };
        let folded = Folded {
            plan: self.plan.clone(),
            started: self.started.clone(),
            state: state.clone(),
        };
        take_over(&known, &folded, positions, self.shared.store.value_limit()).is_ok()
    }

    fn is_mine(&self) -> bool {
        self.owner == Some(self.shared.id)
    }

    /// Goes on until there is nothing to do now; the time of the next thing, if
    /// that is known.
    pub(super) async fn run(mut self) -> Option<Time> {
        loop {
            self.look_at_the_code();
            self.forget_what_is_undone();
            self.forget_late_marks();
            let decided = self.decide();
            let seen = decided.now;
            // A position changes without a record.
            let is_written = decided.records.is_empty()
                && decided.marks == 0
                && decided.answers.is_empty()
                && self.takes_over.is_none()
                && !decided.leaves;
            if !is_written {
                let (leaves, wake_at) = (decided.leaves, decided.head.wake_at);
                let has_more = decided.has_more;
                match self.write(decided).await {
                    Written::Yes if leaves => {
                        if !self.is_known {
                            self.shared.strangers.notify_one();
                        }
                        return wake_at;
                    }
                    Written::Yes => {}
                    Written::Changed => continue,
                    Written::Never => return None,
                }
                if !self.answers.is_empty() || has_more {
                    continue;
                }
            }
            if self.open.is_empty() && !self.is_mine() {
                return None;
            }
            self.ask_to_stop();
            self.wait(seen).await;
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
        records.extend(self.adopted.clone());
        let write = |state: &mut State, records: &mut Vec<Record>, record: Record| {
            state
                .apply(plan, &record)
                .expect("what the state machine decides fits");
            records.push(record);
        };
        let mut positions = self.positions.clone();
        let mut launches = Vec::new();
        let mut unread = None;
        for mark in &self.marks {
            put(
                &mut positions,
                &self.stream_key(mark.attempt),
                &mark.position,
            );
        }
        let answers = self.for_one_write();
        for Said { key, word, .. } in answers.iter().map(|&index| &self.answers[index]) {
            let at = is_open(&state, plan, key).filter(|_| !self.is_foreign);
            // Who has gone first is the cause of the end.
            if at.is_some()
                && self.streams(key)
                && !self.has_consumer()
                && !matches!(word, Word::Answer(Answered::Ok(_)))
                && state.cancel.is_none()
            {
                write(&mut state, &mut records, consumer_left());
            }
            let written = match (word, at) {
                (Word::Answer(answered), Some(at)) => {
                    self.records_of(&state, &at, key, answered.clone(), now)
                }
                (Word::Answer(answered), None) => {
                    let answered = answered.clone();
                    let plan = (!self.is_foreign).then_some(plan);
                    state.late(plan, &key.step, key.undo, key.attempt, answered, now)
                }
                (Word::More(value), Some(at)) => {
                    put(&mut positions, key, value);
                    state
                        .progress(plan, &key.step)
                        .expect("the step is under way");
                    let launch = self.launch(&state, &at, &positions, key.attempt);
                    match launch {
                        Ok(launch) if self.asks(&state, key).is_none() => {
                            launches.push(launch);
                            Vec::new()
                        }
                        // A round that cannot be read is found again below.
                        _ => self.records_of(&state, &at, key, Answered::Stopped, now),
                    }
                }
                (Word::Lost, Some(at)) => self.lost(&state, &at, key.undo, self.shared.id, now),
                (Word::Escaped, Some(_)) => vec![escaped(key)],
                (_, None) => Vec::new(),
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
        if self.is_mine() && self.lacks_a_consumer(&state) {
            write(&mut state, &mut records, consumer_left());
        }
        let mut beside = Vec::new();
        let mut has_more = false;
        // What could begin, if there were not enough others under way.
        let mut crowded_out = HashSet::new();
        while self.is_mine() {
            let mut goes_on = false;
            let is_replaced = self.is_replaced(&state, &positions);
            let todo = next(plan, &state);
            let mut crowds = self.crowds(&state, &todo);
            crowded_out.clear();
            for answer in todo {
                let begins = |time: Option<Time>| {
                    let may_begin = !is_replaced && self.shared.may_begin();
                    may_begin && time.is_none_or(|time| time <= now)
                };
                if let Answer::Wait { at, .. } | Answer::StopChild { at } = &answer
                    && let Some(answered) = self.arrived(&state, at, now)
                {
                    let is_ok = matches!(answered, Answered::Ok(_));
                    for record in state.answer(plan, at, answered, now) {
                        write(&mut state, &mut records, record);
                    }
                    goes_on = true;
                    if is_ok {
                        continue;
                    }
                    // What else there was to do may be wrong now.
                    break;
                }
                match answer {
                    Answer::End(end) if !is_replaced => {
                        if let (End::Completed { value }, Some(Code::End(reads))) =
                            (&end, self.code.last())
                            && !reads(value)
                        {
                            let (path, node) = (Vec::new(), plan.nodes.len() - 1);
                            unread.get_or_insert_with(|| state.address(plan, &At { path, node }));
                            continue;
                        }
                        write(&mut state, &mut records, Record::Ended(end))
                    }
                    Answer::Choose { at } if begins(None) => {
                        let (_, code, lane) = self.node(&state, &at);
                        let Code::Choose { pick, .. } = code else {
                            unreachable!("only a choice is made")
                        };
                        let Some(arm) = pick(lane.input_of(at.node)) else {
                            unread.get_or_insert_with(|| state.address(plan, &at));
                            continue;
                        };
                        let record = state.choose(plan, &at, arm);
                        write(&mut state, &mut records, record);
                    }
                    Answer::Drop { at } => {
                        let step = state.address(plan, &at);
                        write(&mut state, &mut records, Record::Interrupted { step });
                    }
                    Answer::StopChild { .. } if beside.len() >= STARTS_AT_ONCE => {
                        has_more = true;
                        continue;
                    }
                    Answer::StopChild { at } => {
                        let id = state.lane(plan, &at.path).1.now.child.clone();
                        let by = state.cancel.clone();
                        beside.push(Beside::Cancel {
                            id: id.unwrap_or_default(),
                            by: by.unwrap_or_else(|| Actor::library("parent")),
                        });
                        let step = state.address(plan, &at);
                        write(&mut state, &mut records, Record::ToldChild { step });
                    }
                    Answer::Run { at, not_before } if begins(not_before) => {
                        if !crowds.admit(&self.limits(&state, &at)) {
                            crowded_out.insert(at);
                            continue;
                        }
                        let (step, code, lane) = self.find(&state, &at);
                        let does = match code {
                            Code::Step { does, .. } if !lane.now.instead => does,
                            _ => &Does::Wait,
                        };
                        let waits = step.kind(lane.now.instead).waits();
                        if waits && beside.len() >= STARTS_AT_ONCE {
                            has_more = true;
                            continue;
                        }
                        let input = lane.input_of(at.node).clone();
                        if !waits {
                            let attempt = lane.now.attempt + 1;
                            match self.launch(&state, &at, &positions, attempt) {
                                Ok(launch) => launches.push(launch),
                                Err(_) => {
                                    unread.get_or_insert_with(|| state.address(plan, &at));
                                    continue;
                                }
                            }
                        }
                        let of = (&*self.id, &*self.started.key);
                        let record = state.begin(plan, &at, of, now);
                        if let (
                            Does::Child(plan),
                            Record::Began {
                                child: Some(id), ..
                            },
                        ) = (does, &record)
                        {
                            beside.push(Beside::Start(Box::new(self.child(plan, id, input))));
                        }
                        write(&mut state, &mut records, record);
                        if !waits {
                            continue;
                        }
                    }
                    Answer::Undo { at, not_before } if begins(not_before) => {
                        if !crowds.admit(&self.limits(&state, &at)) {
                            crowded_out.insert(at);
                            continue;
                        }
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
            if self.lacks_a_consumer(&state) {
                write(&mut state, &mut records, consumer_left());
                goes_on = true;
            }
            if !goes_on {
                break;
            }
        }
        // The key is in the record: a later attempt has that of the first one.
        for launch in &mut launches {
            if launch.idempotency_key.is_empty() {
                launch.idempotency_key = begun_with(&records, &launch.key);
            }
        }

        let answered = |key: &Key| {
            let mut answers = answers.iter().map(|&index| &self.answers[index].key);
            answers.any(|other| other == key)
        };
        let is_free = |answer: &Answer| match answer {
            Answer::Run { at, .. } | Answer::Undo { at, .. } => !crowded_out.contains(at),
            _ => true,
        };
        let todo = next(plan, &state).into_iter().filter(is_free).collect();
        let view = state.view_of(plan, todo);
        // Whoever waits for items is in this process and nowhere else, and so is
        // a definition that was replaced and has to go on.
        let streams = self.has_consumer() && state.needs_consumer(plan) && !view.stands;
        let is_left = !self.is_known
            && self.is_mine()
            && state.ended.is_none()
            && !self.is_replaced(&state, &positions);
        let stays = (streams || is_left) && unread.is_none() && !self.shared.stops();
        let is_quiet = launches.is_empty() && self.open.keys().all(answered);
        let leaves = is_quiet && !stays && !has_more;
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
            positions,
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
        let waits = view.waits.into_iter().map(|it| (it.step, it.reason));
        let row = (head.phase == Phase::Held).then(|| in_words(&head));
        Decided {
            held: waits.chain(row).collect(),
            state,
            records,
            launches,
            head,
            answers,
            marks: self.marks.len(),
            now,
            beside,
            has_more,
            leaves,
        }
    }

    fn streams(&self, key: &Key) -> bool {
        self.open.get(key).is_some_and(|open| open.streams)
    }

    /// What a step gives that waited, if it is over.
    fn arrived(&self, state: &State, at: &At, now: Time) -> Option<Answered> {
        match &state.lane(&self.plan, &at.path).1.now.child {
            Some(child) => self.ends.0.get(child).cloned().map(End::answer),
            None => state.arrived(&self.plan, at, now).map(Answered::Ok),
        }
    }

    /// The first write of an execution that a step waits for.
    fn child(&self, plan: &Arc<Plan>, id: &str, input: Json) -> Change {
        let started = Started {
            plan: plan.fingerprint(),
            input,
            key: Uuid::new_v4().simple().to_string(),
            sealed_by: self.started.sealed_by.clone(),
            caller: self.started.caller.clone(),
            trace: self.started.trace.clone(),
            parent: Some(self.id.clone()),
            restarts: None,
        };
        let (id, plan) = (id.to_owned(), plan.clone());
        let birth = Birth {
            plan,
            belongs: true,
        };
        let seal = self.seal.as_ref();
        let seal = seal.map(|seal| seal.of_child(&started.key));
        Prepared {
            id,
            started,
            birth,
            seal,
        }
        .change()
    }

    /// Every `each` around a place, and how many attempts it lets go on.
    fn limits(&self, state: &State, at: &At) -> Vec<(At, usize)> {
        let (mut code, mut limits) = (&self.code, Vec::new());
        for (depth, &(node, index)) in at.path.iter().enumerate() {
            if let Code::Each { at_once, .. } = &code[node] {
                let path = at.path[..depth].to_vec();
                limits.push((At { path, node }, *at_once));
            }
            let lane = state.lane(&self.plan, &at.path[..depth]).1;
            let sub = lane.sub_at(node).expect("a path leads through lanes");
            code = code[node].lane(sub, index);
        }
        limits
    }

    fn crowds(&self, state: &State, todo: &[Answer]) -> Crowds {
        let mut crowds = Crowds::default();
        for answer in todo {
            let at = match answer {
                Answer::Busy { at } | Answer::UndoBusy { at } | Answer::StopChild { at } => at,
                // An execution is at work; a signal or a time is not.
                Answer::Wait { at, .. }
                    if state.lane(&self.plan, &at.path).1.now.child.is_some() =>
                {
                    at
                }
                _ => continue,
            };
            for (each, _) in self.limits(state, at) {
                *crowds.0.entry(each).or_default() += 1;
            }
        }
        crowds
    }

    fn stream_key(&self, attempt: u32) -> Key {
        let stream = self.plan.stream().map(|node| self.plan.nodes[node].name());
        Key {
            step: stream.unwrap_or_default().to_owned(),
            undo: false,
            attempt,
        }
    }

    fn has_consumer(&self) -> bool {
        self.outlet
            .as_ref()
            .is_some_and(|outlet| !outlet.is_closed())
    }

    /// Whether this is a stream that would go on, but nobody will take its
    /// items. While it hands them out, the step itself learns that.
    fn lacks_a_consumer(&self, state: &State) -> bool {
        let root = &state.root;
        let goes_on = state.needs_consumer(&self.plan)
            && state.ended.is_none()
            && state.cancel.is_none()
            && root.failed.is_none();
        let hands_out = root.now.open && root.now.kind == Some(Kind::Stream);
        goes_on
            && !hands_out
            && (!self.has_consumer() || self.shared.stops() || state.view(&self.plan).stands)
    }

    /// The answers that can be written together: only one can bring its own
    /// transaction.
    fn for_one_write(&self) -> Vec<usize> {
        let mut has_work = false;
        let fits = |&index: &usize| {
            let brings = self.answers[index].work.is_some();
            let fits = !(brings && has_work);
            has_work |= brings;
            fits
        };
        (0..self.answers.len()).filter(fits).collect()
    }

    /// An answer with a transaction, to an attempt that was closed without it:
    /// it is rolled back, so that nothing has happened.
    fn forget_what_is_undone(&mut self) {
        let is_undone = |said: &Said<S>| {
            let needs_sql = self.open.get(&said.key).is_some_and(|open| open.needs_sql);
            needs_sql && is_open(&self.state, &self.plan, &said.key).is_none()
        };
        let undone: Vec<_> = self
            .answers
            .extract_if(.., |said| is_undone(said))
            .collect();
        for said in undone {
            self.open.remove(&said.key);
        }
    }

    /// A step that is not waited for any more hears nothing about its marks.
    fn forget_late_marks(&mut self) {
        let marks = std::mem::take(&mut self.marks).into_iter();
        let is_open =
            |mark: &Mark| is_open(&self.state, &self.plan, &self.stream_key(mark.attempt));
        self.marks = marks.filter(|mark| is_open(mark).is_some()).collect();
    }

    fn records_of(
        &self,
        state: &State,
        at: &At,
        key: &Key,
        answered: Answered,
        now: Time,
    ) -> Vec<Record> {
        if key.undo {
            vec![state.answer_undo(&self.plan, at, answered, now)]
        } else {
            state.answer(&self.plan, at, answered, now)
        }
    }

    fn lost(&self, state: &State, at: &At, undo: bool, by: Uuid, now: Time) -> Vec<Record> {
        if undo {
            vec![state.lose_undo(&self.plan, at, &by.to_string(), now)]
        } else {
            state.lose(&self.plan, at, &by.to_string(), now)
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
                    records.extend(self.lost(state, at, undo, before.unwrap_or_default(), now));
                }
                // The confirmation of the write was lost, so that this runner
                // never began the effect.
                _ => {
                    let key = key(state, plan, at, undo);
                    records.extend(self.records_of(state, at, &key, Answered::Stopped, now));
                }
            }
        }
        records
    }

    fn launch(
        &self,
        state: &State,
        at: &At,
        positions: &Positions,
        attempt: u32,
    ) -> serde_json::Result<Launch<A>> {
        let (step, code, lane) = self.find(state, at);
        let run = match code {
            Code::Step {
                instead: Some(run), ..
            } if lane.now.instead => run,
            Code::Step {
                does: Does::Run(run),
                ..
            } => run,
            _ => unreachable!("only steps that do something are launched"),
        };
        let address = state.address(&self.plan, at);
        let position = positions.get(&address).map(|position| &position.value);
        Ok(Launch {
            ready: run(lane.input_of(at.node), position)?,
            key: Key {
                step: address,
                undo: false,
                attempt,
            },
            limit: step.policy(lane.now.instead).timeout,
            idle: step.policy.idle,
            streams: step.kind == Kind::Stream,
            idempotency_key: lane.now.key.clone().unwrap_or_default(),
            needs_sql: matches!(step.kind(lane.now.instead), Kind::Tx | Kind::Rounds),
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
            idle: None,
            streams: false,
            idempotency_key: undo.key.clone().unwrap_or_default(),
            needs_sql: step.undo == Some(UndoKind::Tx),
        })
    }

    /// A node, its code, and the lane it is in.
    fn node<'a>(&'a self, state: &'a State, at: &At) -> (&'a Node, &'a Code<A>, &'a Lane) {
        let (mut plan, mut lane, mut code) = (&*self.plan, &state.root, &self.code);
        for &(node, index) in &at.path {
            let sub = lane.sub_at(node).expect("a path leads through lanes");
            code = code[node].lane(sub, index);
            (plan, lane) = (sub.plan(&plan.nodes[node], index).0, &sub.lanes[index]);
        }
        (&plan.nodes[at.node], &code[at.node], lane)
    }

    /// The same for a step.
    fn find<'a>(&'a self, state: &'a State, at: &At) -> (&'a Step, &'a Code<A>, &'a Lane) {
        match self.node(state, at) {
            (Node::Step(step), code, lane) => (step, code, lane),
            _ => unreachable!("only steps are begun and undone"),
        }
    }

    async fn write(&mut self, decided: Decided<A>) -> Written {
        let mut answers = decided.answers.iter().copied();
        let with = answers.find(|&index| self.answers[index].work.is_some());
        let (hold, birth) = match (&mut self.takes_over, with) {
            (Some(TakesOver::Claimed(hold, _)), _) => (hold.take(), None),
            (Some(TakesOver::New(birth, _)), _) => (None, Some(birth.clone())),
            (None, Some(index)) => (self.answers[index].work.take(), None),
            (None, None) => (None, None),
        };
        let troubles = !is_alert(&self.started)
            && (decided.head.phase == Phase::Failed && self.state.ended.is_none()
                || decided.held.iter().any(|held| !self.held.contains(held)));
        let change = Change {
            id: self.id.clone(),
            expect: self.revision,
            write: Uuid::new_v4(),
            after: self.records,
            seal: self.seal.clone(),
            troubles,
            calls: match &decided.head {
                _ if troubles => Call::Troubled,
                head if head.stands => Call::Waiters,
                // It is let go of while there is something to do.
                Head {
                    owner: None,
                    wake_at: Some(time),
                    ..
                } if *time <= self.shared.now() => Call::Runners,
                _ => Call::Nobody,
            },
            wakes: match decided.records.last() {
                Some(Record::Ended(_)) => self.started.parent.clone(),
                _ => None,
            },
            records: decided.records,
            head: decided.head,
            birth,
            beside: decided.beside,
        };
        let appended = store::write(&self.shared.store, hold, &change).await;
        let is_written = match &appended {
            Ok(appended) => matches!(appended, Appended::Written),
            Err(error) => {
                tracing::warn!(execution = self.id, %error, "a write was not confirmed");
                let store = &self.shared.store;
                let ask = || store.is_written(&change.id, change.write);
                self.shared.until_it_answers(ask).await
            }
        };
        if !is_written {
            let told = match &appended {
                Ok(Appended::NotAccepting) => Told::Refused(StartError::NotAccepting),
                Ok(Appended::NotSealed) => Told::Refused(StartError::CodecRequired),
                _ => Told::Not,
            };
            let took_part = told == Told::Not && !matches!(appended, Ok(Appended::Changed(_)));
            if let Some(index) = with {
                self.not_committed(index, appended);
            }
            if took_part {
                self.failures += 1;
                let pause = Duration::from_millis(100 << self.failures.min(6));
                tokio::time::sleep(pause.min(BEAT)).await;
            }
            if let Some(TakesOver::New(_, tell)) = self
                .takes_over
                .take_if(|takes| matches!(takes, TakesOver::New(..)))
            {
                _ = tell.send(told);
                return Written::Never;
            }
            return if self.refresh().await {
                Written::Changed
            } else {
                Written::Never
            };
        }
        if change.head.phase.has_ended() {
            let (workflow, state) = (&self.plan.name, change.head.phase.word());
            let end = tracing::info_span!(
                target: "ranvier::execution", "end",
                otel.name = format!("{workflow} {state}"), execution = self.id, workflow, state,
            );
            Traces::follow(&end, self.started.trace.as_deref());
        }
        self.failures = 0;
        self.revision += 1;
        self.records += change.records.len() as u64;
        self.held = decided.held;
        self.state = decided.state;
        self.positions = change.head.positions;
        self.owner = change.head.owner;
        self.adopted = None;
        if let Some(TakesOver::New(_, tell)) = self.takes_over.take() {
            _ = tell.send(Told::Begins);
        }
        for mark in self.marks.drain(..decided.marks) {
            _ = mark.written.send(());
        }
        if !self.state.needs_consumer(&self.plan) {
            // The consumer sees the end of the items.
            self.outlet = None;
        }
        for index in decided.answers.into_iter().rev() {
            let said = self.answers.remove(index);
            self.open.remove(&said.key);
        }
        for launch in decided.launches {
            self.begin(launch);
        }
        Written::Yes
    }

    /// What an answer means whose transaction was not committed.
    fn not_committed(&mut self, index: usize, appended: Result<Appended<S::Hold>>) {
        let said = &mut self.answers[index];
        match appended {
            Ok(Appended::Changed(hold)) => said.work = hold,
            Ok(Appended::RolledBack { code, conflict }) => {
                let reason = format!("its transaction was rolled back ({code})");
                said.word = Word::Answer(if conflict {
                    Answered::Temporary(reason)
                } else {
                    Answered::Accident(Cause::Fault, reason)
                });
            }
            Ok(Appended::Escaped) => said.word = Word::Escaped,
            Ok(Appended::Written | Appended::NotAccepting | Appended::NotSealed) | Err(_) => {
                said.word = Word::Lost
            }
        }
    }

    /// Begins an attempt that is in the journal.
    fn begin(&mut self, launch: Launch<A>) {
        let (stop, stopped) = watch::channel(None);
        let key = launch.key.clone();
        let (needs_sql, streams) = (launch.needs_sql, launch.streams);
        // The last look before the effect: the write may have taken long.
        if !self.shared.may_begin() {
            let open = Open {
                stop,
                task: None,
                needs_sql,
                streams,
            };
            self.open.insert(key.clone(), open);
            self.answers.push(Said::only(key, Answered::Stopped));
            return;
        }
        let values = self.shared.store.value_limit();
        let outlet = self.outlet.as_ref().filter(|_| streams);
        let outflow = outlet.map(|outlet| {
            let marker = self.marker.clone();
            Arc::new(Outflow::new(
                outlet,
                marker,
                values,
                launch.limit,
                launch.idle,
            ))
        });
        let mark = self.positions.get(&self.stream_key(0).step);
        let mark = mark.filter(|_| self.plan.stream().is_some());
        let cx = Cx::new(
            self.shared.app.clone(),
            Attempt {
                execution: self.id.clone(),
                key: launch.idempotency_key,
                number: launch.key.attempt,
                caller: self.started.caller.clone(),
                input: self.started.input.clone(),
                stop: stopped,
                outflow,
                mark: mark.map(|position| position.value.clone()),
            },
        );
        let shared = self.shared.clone();
        let Launch {
            key: of,
            ready,
            limit,
            ..
        } = launch;
        let span = self.span(&of);
        let work = async move {
            let said = attempt(&shared, of, ready, cx, limit, needs_sql).await;
            Span::current().record("outcome", said.word.word());
            said
        };
        let work = work.instrument(span);
        let task = Some(self.attempts.spawn(work).id());
        let open = Open {
            stop,
            task,
            needs_sql,
            streams,
        };
        self.open.insert(key, open);
    }

    /// What an attempt does belongs to the trace of whoever has started the execution.
    fn span(&self, key: &Key) -> Span {
        let (workflow, step) = (&self.plan.name, &key.step);
        let name = step.rsplit('/').next().unwrap_or_default();
        let span = tracing::info_span!(
            target: "ranvier::step", "step",
            otel.name = format!("{workflow} {name}"),
            execution = self.id, workflow, step, attempt = key.attempt, undo = key.undo,
            outcome = tracing::field::Empty,
        );
        Traces::follow(&span, self.started.trace.as_deref());
        span
    }

    fn was_asked(&self, key: &Key) -> bool {
        let open = self.open.get(key);
        open.is_some_and(|open| open.stop.borrow().is_some())
    }

    fn take(&mut self, done: Result<Said<S>, JoinError>) {
        match done {
            // Whoever asked may have taken it back since.
            Ok(said)
                if matches!(said.word, Word::Answer(Answered::Interrupted))
                    && self.was_asked(&said.key) =>
            {
                self.answers.push(Said::only(said.key, Answered::Stopped));
            }
            Ok(said) => self.answers.push(said),
            // It panicked while its future was dropped.
            Err(error) => {
                let is_it = |(_, open): &(&Key, &Open)| open.task == Some(error.id());
                if let Some((key, _)) = self.open.iter().find(is_it) {
                    let reason = "it panicked".to_owned();
                    let answered = Answered::Accident(Cause::Fault, reason);
                    self.answers.push(Said::only(key.clone(), answered));
                }
            }
        }
    }

    /// Reads again what others wrote. False if the execution is gone or cannot
    /// be read, or another runner has it and nothing is left to do here.
    async fn refresh(&mut self) -> bool {
        let (shared, seal) = (&self.shared, self.seal.as_ref());
        // With the connection that is here already: when every connection of a
        // pool waits for this, there is no other one.
        let mut work = self.answers.iter_mut().find_map(|said| said.work.as_mut());
        let found = match &mut work {
            Some(work) => load(shared, Some(work), &self.id, seal).await.ok(),
            None => None,
        };
        let again = || load(shared, None, &self.id, seal);
        let found = match found {
            Some(found) => found,
            None => shared.until_it_answers(again).await,
        };
        let Some((loaded, folded)) = found else {
            return false;
        };
        // With its next sign of life the runner finds that nobody drives it, and
        // sets it aside.
        let Ok((folded, ends)) = folded else {
            return false;
        };
        self.revision = loaded.revision;
        self.records = loaded.records.len() as u64;
        self.held = held(&loaded.head, &folded);
        // What the store has is without retries and time limits.
        if folded.plan.fingerprint() != self.plan.fingerprint() {
            self.is_foreign |= folded.plan.version() != self.plan.version();
            self.plan = folded.plan;
        }
        self.state = folded.state;
        self.ends = ends;
        self.positions = loaded.head.positions;
        if let Some(TakesOver::Claimed(..)) = self.takes_over.take() {
            return false; // Somebody was faster.
        }
        self.owner = loaded.head.owner;
        self.is_mine() || !self.open.is_empty()
    }

    /// Tells the steps that are under way what is asked of them.
    fn ask_to_stop(&self) {
        for (key, Open { stop, .. }) in &self.open {
            let why = self.asks(&self.state, key);
            stop.send_if_modified(|now| {
                let is_new = why.is_some() && *now != why;
                if is_new {
                    *now = why;
                }
                is_new
            });
        }
    }

    /// Why an attempt is to stop, if it is.
    fn asks(&self, state: &State, key: &Key) -> Option<Stop> {
        let is_cancelled = || !self.has_consumer() || state.cancel.is_some();
        match is_open(state, &self.plan, key) {
            // It goes on when the process ends, as long as somebody listens.
            _ if self.streams(key) && is_cancelled() => Some(Stop::Cancel),
            _ if self.shared.stops() => Some(Stop::Shutdown),
            Some(at) if !key.undo => {
                let lane = state.lane(&self.plan, &at.path).1;
                if lane.stops(state.cancel.is_some()) {
                    Some(Stop::Cancel)
                } else if lane.stops(state.halts(&self.plan, &at.path)) {
                    Some(Stop::Refused)
                } else {
                    state.paused.then_some(Stop::Pause)
                }
            }
            _ => state.paused.then_some(Stop::Pause),
        }
    }

    /// Until an attempt has an answer, somebody else writes, another lane has
    /// something to do, or the process ends. `seen` is when it was asked last
    /// what there is to do.
    async fn wait(&mut self, seen: Time) {
        let due = self.state.view(&self.plan).due;
        let pause = match due {
            Some(Due::At(time)) if self.is_mine() && time > seen => self.shared.until(time),
            // It did not begin: the runner may not at the moment, or this build
            // cannot read a value.
            Some(_) if self.is_mine() => BEAT,
            _ => Duration::MAX,
        };
        tokio::select! {
            Some(done) = self.attempts.join_next() => self.take(done),
            Some(mark) = self.marked.recv() => self.marks.push(mark),
            () = left(self.outlet.as_ref()) => self.outlet = None,
            _ = self.heard.changed() => {}
            () = sleep(pause) => {}
            () = self.shared.grace_is_over() => {
                self.attempts.abort_all();
                self.attempts = JoinSet::new();
                for (key, open) in &self.open {
                    let reason = "the process ended before the step did".to_owned();
                    // A transaction ends with its step, and items end with the
                    // process.
                    let answered = if open.needs_sql || open.streams {
                        Answered::Stopped
                    } else {
                        Answered::Accident(Cause::Fault, reason)
                    };
                    self.answers.push(Said::only(key.clone(), answered));
                }
            }
            () = self.shared.stop_begins(), if !self.knows_the_end => self.knows_the_end = true,
        }
        while let Ok(mark) = self.marked.try_recv() {
            self.marks.push(mark);
        }
        while let Some(done) = self.attempts.try_join_next() {
            self.take(done);
        }
    }
}

/// The step a row is about, and why.
fn in_words(head: &Head) -> (String, String) {
    let of = |text: &Option<String>| text.clone().unwrap_or_default();
    (of(&head.step), of(&head.reason))
}

/// What a row that was read says about steps that wait for a person.
fn held(head: &Head, folded: &Folded) -> Vec<(String, String)> {
    if head.phase != Phase::Held {
        return Vec::new();
    }
    let waits = folded.state.view(&folded.plan).waits.into_iter();
    let waits = waits.map(|it| (it.step, it.reason));
    waits.chain([in_words(head)]).collect()
}

enum Written {
    Yes,
    /// Somebody else wrote first. What to do is decided again.
    Changed,
    /// The execution is not for this runner any more.
    Never,
}

/// An error is only that the store does not answer: to ask again is of no use for
/// a journal that cannot be read.
async fn load<S: Store, A>(
    shared: &Shared<S, A>,
    mut hold: Option<&mut S::Hold>,
    id: &str,
    seal: Option<&Seal>,
) -> Result<Option<(Loaded, Result<(Folded, Ends)>)>> {
    let Some(mut loaded) = shared.store.load(hold.as_deref_mut(), id).await? else {
        return Ok(None);
    };
    let read = async {
        // The key is here already: nobody has to be asked for it.
        codec::open(&shared.store, &mut loaded, seal).await?;
        let folded = read(&shared.store, hold.as_deref_mut(), &mut loaded).await?;
        let ends = shared.ends(hold, &folded, seal).await?;
        Ok((folded, ends))
    };
    match read.await {
        Err(StoreError::Unavailable) => Err(StoreError::Unavailable),
        folded => Ok(Some((loaded, folded))),
    }
}

/// Nobody can say what a step did that ended its transaction itself.
fn escaped(key: &Key) -> Record {
    Record::Escaped {
        step: key.step.clone(),
        undo: key.undo,
        reason: "it ended its transaction itself, and what it did may be there".to_owned(),
    }
}

impl Crowds {
    /// Whether one more attempt may begin within these limits. It counts then.
    fn admit(&mut self, limits: &[(At, usize)]) -> bool {
        let has_room = |(each, limit): &(At, usize)| self.0.get(each).is_none_or(|n| n < limit);
        let is_admitted = limits.iter().all(has_room);
        if is_admitted {
            for (each, _) in limits {
                *self.0.entry(each.clone()).or_default() += 1;
            }
        }
        is_admitted
    }
}

fn consumer_left() -> Record {
    Record::Requested {
        what: Request::Cancel,
        by: Actor::library("stream"),
    }
}

/// Ends when the consumer is gone.
async fn left(outlet: Option<&Outlet>) {
    match outlet {
        Some(outlet) => outlet.closed().await,
        None => std::future::pending().await,
    }
}

fn put(positions: &mut Positions, key: &Key, value: &Json) {
    let count = positions
        .get(&key.step)
        .map_or(0, |position| position.count);
    let position = Position {
        value: value.clone(),
        attempt: key.attempt,
        count: count + 1,
    };
    positions.insert(key.step.clone(), position);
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
