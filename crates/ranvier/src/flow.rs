//! Definitions: names and kinds for the state machine, and the code beside them.

#![allow(private_interfaces)] // only in the sealed traits of lanes

use crate::json::Json;
use crate::machine::decide::Answered;
use crate::machine::plan::{
    All, Instead, Kind, LanePlan, Node, Plan, Policy, Retry, Step, UndoKind, check_name,
};
use crate::machine::record::Cause;
use crate::step::{Cx, Data, Failure};
use crate::store::Work;
use crate::stream::Items;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A step whose input was read: what is left is its effect. It gets a
/// transaction if its effect is one.
pub(crate) type Ready<A> = Box<dyn FnOnce(Cx<A>, Option<Work>) -> BoxFuture<'static, Given> + Send>;
/// Reads the input of a step, and how far it has come if it has rounds. An
/// error means that this build does not understand the value; nothing has begun
/// then.
pub(crate) type Run<A> =
    Arc<dyn Fn(&Json, Option<&Json>) -> serde_json::Result<Ready<A>> + Send + Sync>;
/// The same for an undo, which gets the input and the result of its step.
pub(crate) type RunUndo<A> =
    Arc<dyn Fn(&Json, &Json) -> serde_json::Result<Ready<A>> + Send + Sync>;

/// What the code of a step gives back.
#[derive(Debug, PartialEq)]
pub(crate) enum Given {
    Answer(Answered),
    /// A round is done, and the next one goes on from here.
    #[cfg_attr(not(feature = "postgres"), allow(dead_code))]
    More(Json),
}

/// The code of a [`Plan`], node by node.
pub(crate) enum Code<A> {
    Step {
        run: Run<A>,
        instead: Option<Run<A>>,
        undo: Option<RunUndo<A>>,
    },
    Lanes(Vec<Arc<[Code<A>]>>),
}

/// A workflow that takes an `I` and gives an `O`, and uses the resources `A` of
/// the application. It is cheap to clone.
///
/// A workflow can be a lane of another one, see [`Flow::all`]. It has no
/// journal of its own then, but is a part of the execution around it.
pub struct Workflow<A, I, O> {
    pub(crate) plan: Arc<Plan>,
    pub(crate) code: Arc<[Code<A>]>,
    types: PhantomData<fn(I) -> O>,
}

impl<A, I, O> Clone for Workflow<A, I, O> {
    fn clone(&self) -> Self {
        Self {
            plan: self.plan.clone(),
            code: self.code.clone(),
            types: PhantomData,
        }
    }
}

impl<A, I, O> std::fmt::Debug for Workflow<A, I, O> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Workflow({:?})", self.plan.name)
    }
}

impl<A, I, O> Workflow<A, I, O> {
    /// As a lane: a refusal in it does not undo the whole execution, but only
    /// what this lane did, and the next step gets an `Err`.
    pub fn optional(self) -> Optional<Self> {
        Optional(self)
    }
}

/// A workflow whose last step hands out items of the type `T`, see
/// [`Flow::stream`]. It is cheap to clone.
pub struct StreamWorkflow<A, I, T, O> {
    pub(crate) plan: Arc<Plan>,
    pub(crate) code: Arc<[Code<A>]>,
    pub(crate) buffer: usize,
    types: PhantomData<fn(I) -> (T, O)>,
}

impl<A, I, T, O> Clone for StreamWorkflow<A, I, T, O> {
    fn clone(&self) -> Self {
        Self {
            plan: self.plan.clone(),
            code: self.code.clone(),
            buffer: self.buffer,
            types: PhantomData,
        }
    }
}

impl<A, I, T, O> std::fmt::Debug for StreamWorkflow<A, I, T, O> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StreamWorkflow({:?})", self.plan.name)
    }
}

impl<A, I, T, O> StreamWorkflow<A, I, T, O> {
    /// The time limit of the stream from its beginning to its end, 5 minutes if
    /// there is none. The time it waits for the consumer counts.
    ///
    /// # Panics
    ///
    /// If the limit is 0 or more than 100 years.
    #[must_use]
    pub fn timeout(mut self, limit: Duration) -> Self {
        self.policy().timeout = checked_limit(limit);
        self
    }

    /// The time limit from one item to the next one, and to the first one. The
    /// time it waits for the consumer does not count. There is none if this is
    /// not set.
    ///
    /// # Panics
    ///
    /// If the limit is 0 or more than 100 years.
    #[must_use]
    pub fn idle(mut self, limit: Duration) -> Self {
        self.policy().idle = Some(checked_limit(limit));
        self
    }

    /// How many items may wait for the consumer, 64 if not set. If there are
    /// more, the step waits.
    ///
    /// # Panics
    ///
    /// If it is 0.
    #[must_use]
    pub fn buffer(self, items: usize) -> Self {
        assert!(items > 0, "a stream needs room for one item");
        Self {
            buffer: items,
            ..self
        }
    }

    fn policy(&mut self) -> &mut Policy {
        match Arc::make_mut(&mut self.plan).nodes.last_mut() {
            Some(Node::Step(step)) => &mut step.policy,
            _ => unreachable!("its last node is a step"),
        }
    }
}

/// A limit that a clock can show. One that it cannot show would be none.
fn checked_limit(limit: Duration) -> Duration {
    const LONGEST: Duration = Duration::from_secs(100 * 366 * 24 * 60 * 60);
    assert!(!limit.is_zero(), "a time limit of 0 lets nothing happen");
    assert!(limit <= LONGEST, "a time limit is at most 100 years");
    limit
}

/// A lane that may be refused, see [`Workflow::optional`].
pub struct Optional<W>(W);

/// The refusal of an optional lane that has undone what it did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    /// The address of the step that was refused.
    pub step: String,
    /// The reason it gave.
    pub reason: String,
}

mod sealed {
    use super::{Code, LanePlan};
    use std::sync::Arc;

    pub trait Lane<A> {
        fn part(self) -> (LanePlan, Arc<[Code<A>]>);
    }
    pub trait Lanes<A> {
        fn parts(self) -> Vec<(LanePlan, Arc<[Code<A>]>)>;
    }
}

/// A workflow, or an optional one, that runs beside others.
pub trait Lane<A, I>: sealed::Lane<A> {
    /// What the next step gets from this lane.
    type Out: Data;
}

impl<A, I, O> sealed::Lane<A> for Workflow<A, I, O> {
    fn part(self) -> (LanePlan, Arc<[Code<A>]>) {
        (
            LanePlan {
                plan: Arc::unwrap_or_clone(self.plan),
                optional: false,
            },
            self.code,
        )
    }
}
impl<A, I, O: Data> Lane<A, I> for Workflow<A, I, O> {
    type Out = O;
}
impl<A, I, O> sealed::Lane<A> for Optional<Workflow<A, I, O>> {
    fn part(self) -> (LanePlan, Arc<[Code<A>]>) {
        let (lane, code) = self.0.part();
        (
            LanePlan {
                optional: true,
                ..lane
            },
            code,
        )
    }
}
impl<A, I, O: Data> Lane<A, I> for Optional<Workflow<A, I, O>> {
    type Out = Result<O, Refusal>;
}

/// Two to eight lanes as a tuple. Their results are a tuple in the same order.
pub trait Lanes<A, I>: sealed::Lanes<A> {
    /// What the next step gets.
    type Out: Data;
}

macro_rules! lanes {
    ($($lane:ident)+) => {
        impl<A, $($lane: sealed::Lane<A>),+> sealed::Lanes<A> for ($($lane,)+) {
            #[allow(non_snake_case)]
            fn parts(self) -> Vec<(LanePlan, Arc<[Code<A>]>)> {
                let ($($lane,)+) = self;
                vec![$($lane.part()),+]
            }
        }
        impl<A, I, $($lane: Lane<A, I>),+> Lanes<A, I> for ($($lane,)+) {
            type Out = ($($lane::Out,)+);
        }
    };
}
lanes!(L1 L2);
lanes!(L1 L2 L3);
lanes!(L1 L2 L3 L4);
lanes!(L1 L2 L3 L4 L5);
lanes!(L1 L2 L3 L4 L5 L6);
lanes!(L1 L2 L3 L4 L5 L6 L7);
lanes!(L1 L2 L3 L4 L5 L6 L7 L8);

/// What the last node of a definition is, and so which policies it can have.
/// A policy that means nothing, such as an undo for lanes, does not compile.
pub mod node {
    /// Nothing yet.
    #[derive(Debug)]
    pub struct Start;
    /// A step with an effect outside.
    #[derive(Debug)]
    pub struct Step;
    /// A step whose effect is a transaction.
    #[cfg(feature = "postgres")]
    #[derive(Debug)]
    pub struct Sql;
    /// A step that repeats a transaction.
    #[cfg(feature = "postgres")]
    #[derive(Debug)]
    pub struct Rounds;
    /// Lanes.
    #[derive(Debug)]
    pub struct Lanes;

    /// It has attempts of its own.
    pub trait Tries {}
    impl Tries for Step {}
    /// Its effect is outside of the database.
    pub trait IsStep {}
    impl IsStep for Step {}
    /// It can be undone.
    pub trait Undoes {}
    impl Undoes for Step {}
    /// It can be refused.
    pub trait Refuses {}
    impl Refuses for Step {}

    #[cfg(feature = "postgres")]
    mod sql {
        use super::*;
        impl Tries for Sql {}
        impl Undoes for Sql {}
        impl Refuses for Sql {}
        impl Tries for Rounds {}
        impl Refuses for Rounds {}
    }
}

/// A workflow that is being defined. `I` is its input, `O` the value so far,
/// `P` the input of the last step, and `K` what the last step is.
#[allow(clippy::type_complexity)]
pub struct Flow<A, I, O, P, K> {
    plan: Plan,
    code: Vec<Code<A>>,
    types: PhantomData<(fn(I, P) -> O, K)>,
}

impl<A: Send + Sync + 'static, I: Data> Flow<A, I, I, I, node::Start> {
    /// Begins the definition of the workflow with this name.
    ///
    /// # Panics
    ///
    /// If the name is not allowed. This holds for the name of every step, too:
    /// 1 to 100 bytes without `/`, `*`, `~`, `@`, spaces and control
    /// characters, and not a number.
    pub fn new(name: &'static str) -> Self {
        Self {
            plan: Plan {
                name: checked(name),
                version: None,
                nodes: Vec::new(),
            },
            code: Vec::new(),
            types: PhantomData,
        }
    }
}

fn checked(name: &str) -> String {
    match check_name(name) {
        Ok(()) => name.to_owned(),
        Err(why) => panic!("the name {name:?} {why}"),
    }
}

const LONGEST_REASON: usize = 4096;
const NOT_WRITTEN: &str = "its result cannot be written to the journal";
const NOT_READ: &str = "its result cannot be read back from the journal";

/// A reason is read by people, and by everybody who reads the journal.
pub(crate) fn cut(mut reason: String) -> String {
    if reason.len() > LONGEST_REASON {
        reason.truncate(reason.floor_char_boundary(LONGEST_REASON));
        reason.push('…');
    }
    reason
}

/// The answer of a step, written the way the next one will read it.
pub(crate) fn answered<T: Data>(result: Result<T, Failure>) -> Answered {
    match result {
        Ok(value) => match Json::of(&value) {
            Err(_) => Answered::Accident(Cause::Fault, NOT_WRITTEN.to_owned()),
            Ok(json) if json.read::<T>().is_err() => {
                Answered::Accident(Cause::Fault, NOT_READ.to_owned())
            }
            Ok(json) => Answered::Ok(json),
        },
        Err(Failure::Refused(reason)) => Answered::Refused(cut(reason)),
        Err(Failure::Temporary(reason)) => Answered::Temporary(cut(reason)),
        Err(Failure::Later(reason, after)) => Answered::Later(cut(reason), after),
        Err(Failure::Unknown(reason)) => Answered::Unknown(cut(reason)),
        Err(Failure::Interrupted) => Answered::Interrupted,
    }
}

fn plain<A, P, O, F, Fut>(run: F) -> Run<A>
where
    A: Send + Sync + 'static,
    P: Data,
    O: Data,
    F: Fn(Cx<A>, P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, Failure>> + Send + 'static,
{
    let run = Arc::new(run);
    Arc::new(move |input, _| {
        let input = input.read::<P>()?;
        let run = run.clone();
        Ok(Box::new(move |cx, _| {
            Box::pin(async move { Given::Answer(answered(run(cx, input).await)) })
        }))
    })
}

impl<A: Send + Sync + 'static, I: Data, O: Data, P: Data, K> Flow<A, I, O, P, K> {
    fn with<N, L>(mut self, node: Node, code: Code<A>) -> Flow<A, I, N, O, L> {
        self.plan.nodes.push(node);
        self.code.push(code);
        Flow {
            plan: self.plan,
            code: self.code,
            types: PhantomData,
        }
    }

    fn last(&mut self) -> (&mut Step, &mut Code<A>) {
        match (self.plan.nodes.last_mut(), self.code.last_mut()) {
            (Some(Node::Step(step)), Some(code)) => (step, code),
            _ => unreachable!("the types let only steps have policies"),
        }
    }

    /// A sign for changes that the definition does not show, such as another
    /// type of a value. An execution goes on only with the version it began
    /// with.
    #[must_use]
    pub fn version(mut self, version: &'static str) -> Self {
        self.plan.version = Some(version.to_owned());
        self
    }

    /// Ends the definition.
    ///
    /// # Panics
    ///
    /// If two steps have the same name.
    pub fn build(self) -> Workflow<A, I, O> {
        let mut names = std::collections::BTreeSet::new();
        for node in &self.plan.nodes {
            let instead = match node {
                Node::Step(step) => step.instead.as_ref().map(|instead| instead.name.as_str()),
                _ => None,
            };
            for name in [Some(node.name()), instead].into_iter().flatten() {
                assert!(
                    names.insert(name),
                    "two steps of {:?} have the name {name:?}",
                    self.plan.name
                );
            }
        }
        Workflow {
            plan: Arc::new(self.plan),
            code: self.code.into(),
            types: PhantomData,
        }
    }

    /// A step with an effect outside of the database. Unless it is
    /// [`repeatable`](Self::repeatable), its effect must not happen twice.
    pub fn step<N, F, Fut>(self, name: &'static str, run: F) -> Flow<A, I, N, O, node::Step>
    where
        N: Data,
        F: Fn(Cx<A>, O) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<N, Failure>> + Send + 'static,
    {
        self.with_step(name, Kind::Once, plain(run))
    }

    fn with_step<N, L>(self, name: &'static str, kind: Kind, run: Run<A>) -> Flow<A, I, N, O, L> {
        let step = Step {
            name: checked(name),
            kind,
            undo: None,
            instead: None,
            hold_on_refusal: false,
            policy: Policy::default(),
        };
        let code = Code::Step {
            run,
            instead: None,
            undo: None,
        };
        self.with(Node::Step(step), code)
    }

    /// The last step of a workflow that hands out items, one after the other, to
    /// a consumer in the same process, see [`Local::open`](crate::Local::open).
    ///
    /// Its only effect is to hand out items, and the items are not in the
    /// journal. It is not tried again. If it does not succeed or nobody takes
    /// the items any more, the steps before it are undone: whatever costs money
    /// or changes something belongs into one of those.
    pub fn stream<T, N, Q, F, Fut>(self, name: &'static str, run: F) -> StreamWorkflow<A, I, T, N>
    where
        T: Send + 'static,
        N: Data,
        Q: Data,
        F: Fn(Cx<A>, O, Items<T, Q>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<N, Failure>> + Send + 'static,
    {
        let run = Arc::new(run);
        let run: Run<A> = Arc::new(move |input, _| {
            let input = input.read::<O>()?;
            let run = run.clone();
            Ok(Box::new(move |cx, _| {
                let attempt = cx.of_attempt();
                let outflow = attempt.outflow.clone();
                let outflow = outflow.expect("the runner has a consumer for this step");
                let items = Items::new(outflow.clone(), attempt.number, attempt.stop.clone());
                let step = run(cx, input, items);
                Box::pin(async move {
                    let answered = answered(step.await);
                    Given::Answer(outflow.accident().unwrap_or(answered))
                })
            }))
        });
        let flow = self.with_step::<N, node::Lanes>(name, Kind::Stream, run);
        let Workflow { plan, code, .. } = flow.build();
        StreamWorkflow {
            plan,
            code,
            buffer: 64,
            types: PhantomData,
        }
    }

    /// Runs these workflows at the same time, each with the value so far, and
    /// goes on with the tuple of their results when all are finished. If one is
    /// refused, the others finish the step they are at, and all of them are
    /// undone.
    ///
    /// # Panics
    ///
    /// If two lanes have the same name.
    pub fn all<L: Lanes<A, O>>(
        self,
        name: &'static str,
        lanes: L,
    ) -> Flow<A, I, L::Out, O, node::Lanes> {
        let (lanes, code): (Vec<_>, Vec<_>) = lanes.parts().into_iter().unzip();
        for (index, lane) in lanes.iter().enumerate() {
            let same = lanes[..index]
                .iter()
                .any(|other| other.plan.name == lane.plan.name);
            assert!(
                !same,
                "two lanes of {name:?} have the name {:?}",
                lane.plan.name
            );
        }
        self.with(
            Node::All(All {
                name: checked(name),
                lanes,
            }),
            Code::Lanes(code),
        )
    }

    // The rest belongs to the step before it.

    /// The effect of the step may happen again, even at the same time, as if it
    /// had happened once. If its answer is lost, it is done again.
    #[must_use]
    pub fn repeatable(mut self) -> Self
    where
        K: node::IsStep,
    {
        let step = self.last().0;
        match &mut step.instead {
            Some(instead) => instead.kind = Kind::Repeatable,
            None => step.kind = Kind::Repeatable,
        }
        self
    }

    /// Tries the step again after [`Failure::Temporary`].
    #[must_use]
    pub fn retry(mut self, retry: Retry) -> Self
    where
        K: node::Tries,
    {
        self.policy().retry = retry;
        self
    }

    /// The time limit of one attempt, 5 minutes if there is none. To exceed it
    /// is an accident and not a refusal: nobody knows what happened.
    ///
    /// # Panics
    ///
    /// If the limit is 0 or more than 100 years.
    #[must_use]
    pub fn timeout(mut self, limit: Duration) -> Self
    where
        K: node::Tries,
    {
        self.policy().timeout = checked_limit(limit);
        self
    }

    /// The policy that comes last: that of the step, or of what is done instead.
    fn policy(&mut self) -> &mut Policy {
        let step = self.last().0;
        match &mut step.instead {
            Some(instead) => &mut instead.policy,
            None => &mut step.policy,
        }
    }

    /// Undoes the step if a later one fails or the execution is cancelled. It
    /// gets the input and the result of the step, and has the retries and the
    /// time limit of the step. It also undoes what was done instead.
    ///
    /// # Panics
    ///
    /// If the step has an undo already.
    #[must_use]
    pub fn undo<F, Fut>(self, run: F) -> Self
    where
        K: node::Undoes,
        F: Fn(Cx<A>, P, O) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Failure>> + Send + 'static,
    {
        self.undo_as(UndoKind::Once, run)
    }

    /// The same for an undo that may happen again: it is repeated if its answer
    /// is lost.
    ///
    /// # Panics
    ///
    /// If the step has an undo already.
    #[must_use]
    pub fn undo_repeatable<F, Fut>(self, run: F) -> Self
    where
        K: node::Undoes,
        F: Fn(Cx<A>, P, O) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Failure>> + Send + 'static,
    {
        self.undo_as(UndoKind::Repeatable, run)
    }

    fn undo_as<F, Fut>(mut self, kind: UndoKind, run: F) -> Self
    where
        F: Fn(Cx<A>, P, O) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Failure>> + Send + 'static,
    {
        let run = Arc::new(run);
        let undo: RunUndo<A> = Arc::new(move |input, output| {
            let (input, output) = (input.read::<P>()?, output.read::<O>()?);
            let run = run.clone();
            Ok(Box::new(move |cx, _| {
                Box::pin(async move { Given::Answer(answered(run(cx, input, output).await)) })
            }))
        });
        self.set_undo(kind, undo);
        self
    }

    fn set_undo(&mut self, kind: UndoKind, run: RunUndo<A>) {
        let (step, code) = self.last();
        assert!(
            step.undo.is_none(),
            "the step {:?} has two undos",
            step.name
        );
        step.undo = Some(kind);
        if let Code::Step { undo, .. } = code {
            *undo = Some(run);
        }
    }

    /// If the step is finally refused, waits for a person instead of undoing.
    #[must_use]
    pub fn hold_on_refusal(mut self) -> Self
    where
        K: node::Refuses,
    {
        self.last().0.hold_on_refusal = true;
        self
    }

    /// What is done with the same input if the step is refused. Retries and a
    /// time limit that follow belong to this one.
    ///
    /// # Panics
    ///
    /// If the step has one already.
    pub fn or_else<F, Fut>(mut self, name: &'static str, run: F) -> Flow<A, I, O, P, node::Step>
    where
        K: node::Undoes,
        F: Fn(Cx<A>, P) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<O, Failure>> + Send + 'static,
    {
        let (step, code) = self.last();
        assert!(
            step.instead.is_none(),
            "the step {:?} has two that are done instead",
            step.name
        );
        step.instead = Some(Instead {
            name: checked(name),
            kind: Kind::Once,
            policy: Policy::default(),
        });
        if let Code::Step { instead, .. } = code {
            *instead = Some(plain(run));
        }
        Flow {
            plan: self.plan,
            code: self.code,
            types: PhantomData,
        }
    }
}

#[cfg(feature = "postgres")]
mod sql {
    use super::*;
    use crate::step::Round;
    use crate::store::Tx;

    const LENT: &str = "the runner lends a transaction to this kind of step";

    impl<A: Send + Sync + 'static, I: Data, O: Data, P: Data, K> Flow<A, I, O, P, K> {
        /// A step whose effect is SQL with this [`Tx`] and nothing else. It
        /// happens exactly once: it is committed together with its result, or
        /// not at all.
        pub fn step_tx<N, F, Fut>(self, name: &'static str, run: F) -> Flow<A, I, N, O, node::Sql>
        where
            N: Data,
            F: Fn(Cx<A>, Tx, O) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<N, Failure>> + Send + 'static,
        {
            let run = Arc::new(run);
            let run: Run<A> = Arc::new(move |input, _| {
                let input = input.read::<O>()?;
                let run = run.clone();
                Ok(Box::new(move |cx, tx| {
                    let step = run(cx, tx.expect(LENT), input);
                    Box::pin(async move { Given::Answer(answered(step.await)) })
                }))
            });
            self.with_step(name, Kind::Tx, run)
        }

        /// A step that repeats a transaction until it says [`Round::Done`].
        /// Every round is committed together with how far it has come, and the
        /// next one goes on from there, in this process or another one. Between
        /// two rounds the step can stop. Retries count from the last round, and
        /// the time limit is that of one round.
        ///
        /// Once a round is committed, the step cannot be refused any more: a
        /// refusal waits for a person.
        pub fn repeat_tx<N, Q, F, Fut>(
            self,
            name: &'static str,
            run: F,
        ) -> Flow<A, I, N, O, node::Rounds>
        where
            N: Data,
            Q: Data,
            F: Fn(Cx<A>, Tx, O, Option<Q>) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<Round<Q, N>, Failure>> + Send + 'static,
        {
            let run = Arc::new(run);
            let run: Run<A> = Arc::new(move |input, position| {
                let input = input.read::<O>()?;
                let position = position.map(Json::read::<Q>).transpose()?;
                let run = run.clone();
                Ok(Box::new(move |cx, tx| {
                    let step = run(cx, tx.expect(LENT), input, position);
                    Box::pin(async move {
                        match step.await {
                            Ok(Round::Done(value)) => Given::Answer(answered(Ok(value))),
                            Ok(Round::More(position)) => match answered(Ok(position)) {
                                Answered::Ok(position) => Given::More(position),
                                accident => Given::Answer(accident),
                            },
                            Err(failure) => Given::Answer(answered::<N>(Err(failure))),
                        }
                    })
                }))
            });
            self.with_step(name, Kind::Rounds, run)
        }

        /// Undoes the step with SQL. It is committed together with the journal,
        /// so that it happens exactly once.
        ///
        /// # Panics
        ///
        /// If the step has an undo already.
        #[must_use]
        pub fn undo_tx<F, Fut>(mut self, run: F) -> Self
        where
            K: node::Undoes,
            F: Fn(Cx<A>, Tx, P, O) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<(), Failure>> + Send + 'static,
        {
            let run = Arc::new(run);
            let undo: RunUndo<A> = Arc::new(move |input, output| {
                let (input, output) = (input.read::<P>()?, output.read::<O>()?);
                let run = run.clone();
                Ok(Box::new(move |cx, tx| {
                    let step = run(cx, tx.expect(LENT), input, output);
                    Box::pin(async move { Given::Answer(answered(step.await)) })
                }))
            });
            self.set_undo(UndoKind::Tx, undo);
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Start = Flow<(), u32, u32, u32, node::Start>;

    async fn add(_: Cx<()>, value: u32) -> Result<u32, Failure> {
        Ok(value + 1)
    }
    async fn back(_: Cx<()>, _: u32, _: u32) -> Result<(), Failure> {
        Ok(())
    }

    #[test]
    fn def_005_the_plan_of_a_flow() {
        let lane = Start::new("mail").step("send", add).build();
        let minute = Duration::from_secs(60);
        let flow = Start::new("order")
            .version("2")
            .step("charge", add)
            .retry(Retry::attempts(3))
            .undo(back)
            .or_else("invoice", add)
            .repeatable()
            .timeout(minute)
            .hold_on_refusal()
            .all("tell", (lane.clone(), lane_named("post").optional()))
            .build();
        let plan = serde_json::to_string(&*flow.plan).unwrap();
        assert_eq!(
            plan,
            concat!(
                r#"{"name":"order","version":"2","nodes":[{"step":{"name":"charge","undo":"once","#,
                r#""instead":{"name":"invoice","kind":"repeatable"},"hold_on_refusal":true}},"#,
                r#"{"all":{"name":"tell","lanes":[{"plan":{"name":"mail","nodes":[{"step":{"name":"send"}}]}},"#,
                r#"{"plan":{"name":"post","nodes":[{"step":{"name":"send"}}]},"optional":true}]}}]}"#
            )
        );
        let Node::Step(step) = &flow.plan.nodes[0] else {
            panic!("no step")
        };
        assert_eq!(
            (step.policy(false).retry, step.policy(true).retry),
            (Retry::attempts(3), Retry::attempts(1))
        );
        assert_eq!(
            (step.policy(false).timeout, step.policy(true).timeout),
            (5 * minute, minute)
        );
        assert_eq!(flow.code.len(), 2);
        let kinds = (step.kind(false), step.kind(true));
        assert_eq!(kinds, (Kind::Once, Kind::Repeatable));
    }

    fn lane_named(name: &'static str) -> Workflow<(), u32, u32> {
        Start::new(name).step("send", add).build()
    }

    #[test]
    fn def_006_a_wrong_definition_is_found_when_it_is_built() {
        fn panics(build: impl FnOnce() + std::panic::UnwindSafe) -> String {
            let panic = std::panic::catch_unwind(build).unwrap_err();
            *panic.downcast::<String>().unwrap()
        }
        assert_eq!(
            panics(|| drop(Start::new("a b"))),
            r#"the name "a b" contains a space or a control character"#
        );
        assert_eq!(
            panics(|| drop(Start::new("w").step("1", add))),
            r#"the name "1" is a number, which is the name of a lane of a list"#
        );
        let twice = || drop(Start::new("w").step("a", add).step("a", add).build());
        assert_eq!(panics(twice), r#"two steps of "w" have the name "a""#);
        let twice = || {
            drop(
                Start::new("w")
                    .step("a", add)
                    .step("b", add)
                    .or_else("a", add)
                    .build(),
            )
        };
        assert_eq!(panics(twice), r#"two steps of "w" have the name "a""#);
        let twice = || drop(Start::new("w").all("a", (lane_named("x"), lane_named("x"))));
        assert_eq!(panics(twice), r#"two lanes of "a" have the name "x""#);
        assert_eq!(
            panics(|| drop(
                Start::new("w")
                    .step("a", add)
                    .undo(back)
                    .undo_repeatable(back)
            )),
            r#"the step "a" has two undos"#
        );
        let twice = || {
            drop(
                Start::new("w")
                    .step("a", add)
                    .or_else("b", add)
                    .or_else("c", add),
            )
        };
        assert_eq!(
            panics(twice),
            r#"the step "a" has two that are done instead"#
        );
    }

    #[test]
    fn def_008_a_limit_that_cannot_be() {
        async fn none(_: Cx<()>, _: u32, _: Items<u32>) -> Result<u32, Failure> {
            Ok(0)
        }
        let panics = |build: &dyn Fn()| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)).is_err()
        };
        let year = Duration::from_secs(365 * 24 * 60 * 60);
        let stream = || Start::new("w").step("a", add).stream("s", none);
        for (limit, is_wrong) in [
            (Duration::ZERO, true),
            (Duration::from_nanos(1), false),
            (100 * year, false),
            (101 * year, true),
            (Duration::MAX, true),
        ] {
            let step = || drop(Start::new("w").step("a", add).timeout(limit));
            assert_eq!(panics(&step), is_wrong);
            assert_eq!(panics(&|| drop(stream().timeout(limit))), is_wrong);
            assert_eq!(panics(&|| drop(stream().idle(limit))), is_wrong);
        }
        assert!(panics(&|| drop(stream().buffer(0))));
        let limited = stream().timeout(year).idle(2 * year).buffer(3);
        let Some(Node::Step(step)) = limited.plan.nodes.last() else {
            panic!("no step")
        };
        assert_eq!(step.policy.timeout, year);
        assert_eq!(step.policy.idle, Some(2 * year));
        assert_eq!(limited.buffer, 3);
        assert_eq!(limited.plan.fingerprint(), stream().plan.fingerprint());
    }

    #[test]
    fn stp_015_a_long_reason_is_cut() {
        let reason = |length| match answered::<()>(Err(Failure::refused("é".repeat(length)))) {
            Answered::Refused(reason) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(reason(2048).len(), 4096);
        assert_eq!(reason(2049), "é".repeat(2048) + "…");
    }

    #[test]
    fn stp_013_a_value_goes_through_the_journal() {
        #[derive(Serialize, Deserialize)]
        struct Skips {
            #[serde(skip_serializing)]
            #[allow(dead_code)]
            gone: u32,
        }
        let not_read = answered(Ok(Skips { gone: 1 }));
        assert_eq!(not_read, Answered::Accident(Cause::Fault, NOT_READ.into()));
        let keys = std::collections::BTreeMap::from([((1, 2), 3)]);
        assert!(Json::of(&keys).is_err());
        let map = std::collections::HashMap::<Vec<u8>, u8>::from([(vec![1], 2)]);
        assert_eq!(
            answered(Ok(map)),
            Answered::Accident(Cause::Fault, NOT_WRITTEN.into())
        );
        assert_eq!(answered(Ok(7)), Answered::Ok(Json::of(&7).unwrap()));
    }
}
