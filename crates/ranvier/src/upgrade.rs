//! Whether and how the code of one definition goes on with an execution that
//! began with another one.

use crate::flow::{Code, Does};
use crate::json::Json;
use crate::machine::adopt::{
    Adoption, Misfit, Names, PART, Values, Versions, Written, adopt, follow, is_meant,
};
use crate::machine::plan::{FIRST_VERSION, Kind, Node, Plan, Step};
use crate::machine::record::Record;
use crate::machine::state::{At, Done, Folded, Lane, Path, State};
use crate::step::Data;
use crate::store::{Position, Positions};
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

type Change = Arc<dyn Fn(&Json) -> Result<Json, String> + Send + Sync>;

fn change<P: Data, N: Data>(
    change: impl Fn(P) -> Result<N, String> + Send + Sync + 'static,
) -> Change {
    Arc::new(move |value| {
        // Without the value, which may be personal.
        let value = value.read::<P>();
        let value = value.map_err(|_| "the value of the old version cannot be read".to_owned())?;
        let changed = catch_unwind(AssertUnwindSafe(|| change(value)));
        let changed = changed.map_err(|_| "the function for the value panicked".to_owned())??;
        Json::of(&changed).map_err(|_| "the new value cannot be written as JSON".to_owned())
    })
}

/// How an execution of an older version goes on with the next one, see
/// [`Flow::upgrade`](crate::Flow::upgrade).
///
/// A step is named by its address, with the names of the lanes it is in:
/// `prepare/payment/charge`. For a lane of a list the number is a `*`:
/// `pack/*/weigh`. If nothing is said about a step, it is the same step with the
/// same value.
///
/// The functions change values that are in the journal. They must follow from
/// the value and nothing else. If one of them gives an error, the execution
/// waits, and nothing is written.
///
/// ```
/// # use ranvier::Upgrade;
/// Upgrade::from("1")
///     .value("charge", |cents: u32| Ok(format!("{cents} cents")))
///     .renamed("mail", "tell")
///     .removed("old-audit");
/// ```
#[derive(Clone)]
#[must_use]
pub struct Upgrade {
    pub(crate) from: String,
    names: Names,
    input: Option<Change>,
    values: Vec<(String, Change)>,
    positions: Vec<(String, Change)>,
    /// By their address in the version after.
    inserted: Vec<(String, Change)>,
}

impl fmt::Debug for Upgrade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Upgrade::from({:?})", self.from)
    }
}

fn find<'a>(changes: &'a [(String, Change)], address: &str) -> Option<&'a Change> {
    let mut meant = changes.iter().filter(|(meant, _)| is_meant(meant, address));
    meant.next().map(|(_, change)| change)
}

impl Upgrade {
    /// From this version to the next one that has an upgrade, or to that of the
    /// definition. A definition without a [`version`](crate::Flow::version) has
    /// version 1.
    pub fn from(version: &str) -> Self {
        Self {
            from: version.to_owned(),
            names: Names::default(),
            input: None,
            values: Vec::new(),
            positions: Vec::new(),
            inserted: Vec::new(),
        }
    }

    /// The step, or the lane, with this old address has another name. The new
    /// one is only the last part: `renamed("prepare/mail", "email")`. A step
    /// cannot move to another place.
    pub fn renamed(mut self, old: &str, new: &str) -> Self {
        self.names.renamed.insert(old.to_owned(), new.to_owned());
        self
    }

    /// The step with this old address is gone, also for an execution that has
    /// done it. A step with an undo cannot be removed from such an execution:
    /// nobody could undo it.
    pub fn removed(mut self, old: &str) -> Self {
        self.names.removed.push(old.to_owned());
        self
    }

    /// The step with this new address did not exist. An execution that is past
    /// its place has never done it. The function gets the value the step would
    /// have got, and gives the one for the next step; there is nothing to undo.
    /// If the execution has not come there, the step is done as any other.
    pub fn inserted<P: Data, N: Data>(
        mut self,
        new: &str,
        value: impl Fn(P) -> Result<N, String> + Send + Sync + 'static,
    ) -> Self {
        self.names.inserted.push(new.to_owned());
        self.inserted.push((new.to_owned(), change(value)));
        self
    }

    /// The input of the workflow is another one.
    pub fn input<P: Data, N: Data>(
        mut self,
        value: impl Fn(P) -> Result<N, String> + Send + Sync + 'static,
    ) -> Self {
        self.input = Some(change(value));
        self
    }

    /// The result of the step with this old address is another one. Its undo
    /// gets the new one as well. A list that lanes were made of must have as
    /// many items as before, in the same order.
    pub fn value<P: Data, N: Data>(
        mut self,
        old: &str,
        value: impl Fn(P) -> Result<N, String> + Send + Sync + 'static,
    ) -> Self {
        self.values.push((old.to_owned(), change(value)));
        self
    }

    /// How far a repeated transaction or a stream has come is told in another
    /// way. The step has this old address.
    pub fn position<P: Data, N: Data>(
        mut self,
        old: &str,
        value: impl Fn(P) -> Result<N, String> + Send + Sync + 'static,
    ) -> Self {
        self.positions.push((old.to_owned(), change(value)));
        self
    }
}

/// What a definition calls something.
enum Meant<'a> {
    Node(&'a Node),
    /// A lane, or a step that is done instead of another one.
    Other,
}

fn meant<'a>(plan: &'a Plan, address: &str) -> Option<Meant<'a>> {
    let (name, rest) = match address.split_once('/') {
        Some((name, rest)) => (name, Some(rest)),
        None => (address, None),
    };
    let instead = |node: &Node| match node {
        Node::Step(step) => step.instead.as_ref().is_some_and(|step| step.name == name),
        _ => false,
    };
    let Some(node) = plan.nodes.iter().find(|node| node.name() == name) else {
        let is_instead = rest.is_none() && plan.nodes.iter().any(instead);
        return is_instead.then_some(Meant::Other);
    };
    let Some(rest) = rest else {
        return Some(Meant::Node(node));
    };
    let (name, rest) = match rest.split_once('/') {
        Some((name, rest)) => (name, Some(rest)),
        None => (rest, None),
    };
    let lane = match node {
        Node::Step(_) => None,
        Node::All(all) => all
            .lanes
            .iter()
            .map(|lane| &lane.plan)
            .find(|lane| lane.name == name),
        Node::Each(each) => (name == "*").then_some(&each.lane.plan),
        Node::Choose(choose) => choose.arms.iter().find(|arm| arm.name == name),
    }?;
    match rest {
        Some(rest) => meant(lane, rest),
        None => Some(Meant::Other),
    }
}

/// Finds what is wrong with the upgrades of a definition when it is built.
///
/// # Panics
///
/// If one of them cannot be.
pub(crate) fn check(plan: &Plan, upgrades: &[Upgrade]) {
    let names: Vec<_> = upgrades
        .iter()
        .map(|upgrade| upgrade.names.clone())
        .collect();
    let workflow = &plan.name;
    for (index, upgrade) in upgrades.iter().enumerate() {
        let from = &upgrade.from;
        assert!(
            from != plan.version() && upgrades[..index].iter().all(|other| other.from != *from),
            "{workflow:?} has two ways on from version {from:?}"
        );
        // Those of the version before, then those of the version after.
        let of = |changes: &[(String, Change)]| -> Vec<String> {
            changes.iter().map(|(address, _)| address.clone()).collect()
        };
        let olds = [
            (upgrade.names.renamed.keys().cloned().collect(), index),
            (of(&upgrade.values), index),
            (of(&upgrade.positions), index),
            (upgrade.names.inserted.clone(), index + 1),
        ];
        for (kind, (addresses, since)) in olds.into_iter().enumerate() {
            for address in addresses {
                let Ok(now) = follow(&names[since..], &address) else {
                    assert!(
                        upgrade
                            .names
                            .removed
                            .iter()
                            .all(|gone| !is_meant(gone, &address)),
                        "the upgrade of {workflow:?} from {from:?} removes {address:?} and changes it"
                    );
                    continue; // A later version has removed it.
                };
                let fits = match (kind, meant(plan, &now)) {
                    (0, Some(_)) => true,
                    (1 | 3, Some(Meant::Node(Node::Step(_)))) => true,
                    (2, Some(Meant::Node(Node::Step(step)))) => {
                        matches!(step.kind, Kind::Rounds | Kind::Stream)
                    }
                    _ => false,
                };
                let what = ["step or lane", "step", "repeated step or stream", "step"][kind];
                assert!(
                    fits,
                    "the upgrade of {workflow:?} from {from:?} speaks of {address:?}, \
                     but the definition has no {what} {now:?}"
                );
            }
        }
    }
}

/// A definition, its code, and how older versions go on with it.
pub(crate) struct Known<A> {
    pub(crate) plan: Arc<Plan>,
    pub(crate) code: Arc<[Code<A>]>,
    pub(crate) upgrades: Arc<[Upgrade]>,
}

impl<A> Clone for Known<A> {
    fn clone(&self) -> Self {
        Self {
            plan: self.plan.clone(),
            code: self.code.clone(),
            upgrades: self.upgrades.clone(),
        }
    }
}

/// An execution as another definition sees it.
pub(crate) struct TakenOver {
    pub(crate) state: State,
    pub(crate) positions: Positions,
    /// What is to be written.
    pub(crate) record: Record,
}

/// The values of the new version, and which of them are to be written down.
struct Computed<'a> {
    upgrades: &'a [Upgrade],
    /// The largest value the store takes.
    limit: usize,
    changed: BTreeMap<String, Json>,
}

impl Computed<'_> {
    fn call(&self, change: &Change, value: &Json) -> Result<Json, String> {
        let changed = change(value)?;
        if changed.text().len() > self.limit {
            return Err("the new value is too large".to_owned());
        }
        Ok(changed)
    }

    /// The value of a step from the version `since` on, where it has this
    /// address.
    fn versions(&self, since: usize, address: &str, value: &Json) -> Result<Versions, String> {
        let mut address = Some(address.to_owned());
        let mut versions = vec![value.clone()];
        for upgrade in &self.upgrades[since..] {
            let before = versions.last().expect("there is one");
            let change = address.as_deref();
            let change = change.and_then(|address| find(&upgrade.values, address));
            let value = match change {
                Some(change) => self.call(change, before)?,
                None => before.clone(),
            };
            versions.push(value);
            address = address.and_then(|address| upgrade.names.follow(&address));
        }
        Ok(versions)
    }
}

impl Values for Computed<'_> {
    fn input(&mut self, input: &Json) -> Result<Versions, String> {
        let mut versions = vec![input.clone()];
        for upgrade in self.upgrades {
            let before = versions.last().expect("there is one");
            let value = match &upgrade.input {
                Some(change) => self.call(change, before)?,
                None => before.clone(),
            };
            versions.push(value);
        }
        Ok(versions)
    }

    fn passed(&mut self, old: &str, new: &str, output: &Json) -> Result<Versions, String> {
        let versions = self.versions(0, old, output)?;
        let last = versions.last().filter(|last| *last != output);
        self.changed
            .extend(last.map(|last| (new.to_owned(), last.clone())));
        Ok(versions)
    }

    fn removed(
        &mut self,
        old: &str,
        version: usize,
        output: &Json,
        value: &mut Versions,
    ) -> Result<(), String> {
        let versions = self.versions(0, old, output)?;
        value[..=version].clone_from_slice(&versions[..=version]);
        Ok(())
    }

    fn inserted(
        &mut self,
        (version, then): (usize, &str),
        new: &str,
        value: &mut Versions,
    ) -> Result<(), String> {
        let change = find(&self.upgrades[version].inserted, then);
        let change = change.ok_or("nothing says what it would have given")?;
        let first = self.call(change, &value[version + 1])?;
        let versions = self.versions(version + 1, then, &first)?;
        value[version + 1..].clone_from_slice(&versions);
        let last = versions.last().expect("there is one").clone();
        self.changed.insert(new.to_owned(), last);
        Ok(())
    }
}

/// The execution with the definition that is known here, which may be the one
/// it has already. Nothing begins. `limit` is the size of the largest value.
pub(crate) fn take_over<A>(
    known: &Known<A>,
    folded: &Folded,
    positions: &Positions,
    limit: usize,
) -> Result<TakenOver, Misfit> {
    let (old, new) = (&folded.plan, &known.plan);
    let upgrades = match old.version() {
        version if version == new.version() => &[],
        version => {
            let mut upgrades = known.upgrades.iter();
            let first = upgrades.position(|upgrade| upgrade.from == version);
            let why = || format!("there is no upgrade from its version {version:?}");
            &known.upgrades[first.ok_or_else(|| Misfit::new("", why()))?..]
        }
    };
    let names: Vec<_> = upgrades
        .iter()
        .map(|upgrade| upgrade.names.clone())
        .collect();
    let mut values = Computed {
        upgrades,
        limit,
        changed: BTreeMap::new(),
    };
    let state = adopt(old, new, &folded.state, &names, &mut values)?;
    // Whoever goes on with it here has nobody who takes the items.
    let is_over = state.cancel.is_some() || state.ended.is_some() || state.root.failed.is_some();
    if !is_over && state.needs_consumer(new) && !folded.state.needs_consumer(old) {
        return Err(Misfit::new("", STREAM));
    }
    let mut moved = Positions::new();
    let stream = old.stream().map(|node| old.nodes[node].name());
    let is_streaming = stream.filter(|_| folded.state.needs_consumer(old));
    for (step, position) in positions {
        let mut address = Some(step.clone());
        let mut value = position.value.clone();
        for upgrade in upgrades {
            let Some(before) = address else { break };
            if let Some(change) = find(&upgrade.positions, &before) {
                let changed = values.call(change, &value);
                value = changed.map_err(|why| Misfit::new(step, why))?;
            }
            address = upgrade.names.follow(&before);
        }
        let Some(address) = address else {
            // Items were handed out, and nobody would settle them.
            if is_streaming == Some(step) {
                return Err(Misfit::new(step, PART));
            }
            continue;
        };
        let position = Position {
            value,
            ..position.clone()
        };
        moved.insert(address, position);
    }
    let input = &state.root.input;
    let with = Adoption {
        names,
        input: (*input != folded.state.root.input).then(|| input.clone()),
        values: values.changed,
    };
    debug_assert_eq!(
        adopt(old, new, &folded.state, &with.names, &mut Written(&with)).as_ref(),
        Ok(&state),
        "whoever reads the journal comes to the same"
    );
    Reader {
        state: &state,
        positions: &moved,
        plan: new,
    }
    .lane(new, &known.code, &state.root, &mut Path::new())?;
    Ok(TakenOver {
        record: Record::Adopted {
            plan: new.fingerprint(),
            with,
        },
        state,
        positions: moved,
    })
}

const STREAM: &str = "the new definition has a stream ahead, and nobody would take its items";
const UNREAD: &str = "the new definition cannot read a value it needs";

/// Reads the values that the code will get, as far as they are known.
struct Reader<'a> {
    state: &'a State,
    positions: &'a Positions,
    plan: &'a Plan,
}

impl Reader<'_> {
    fn unread(&self, path: &Path, node: usize) -> Misfit {
        let at = At {
            path: path.clone(),
            node,
        };
        Misfit::new(&self.state.address(self.plan, &at), UNREAD)
    }

    fn lane<A>(
        &self,
        plan: &Plan,
        code: &[Code<A>],
        lane: &Lane,
        path: &mut Path,
    ) -> Result<(), Misfit> {
        use crate::machine::state::UndoState::{Did, Waived};
        for (node, done) in lane.done.iter().enumerate() {
            if let (
                Done::Step { output, undo, .. },
                Code::Step {
                    undo: Some(run), ..
                },
            ) = (done, &code[node])
                && !matches!(undo.state, Did | Waived)
                && run(lane.input_of(node), output).is_err()
            {
                return Err(self.unread(path, node));
            }
        }
        for (node, sub) in lane.subs() {
            for (index, (plan, lane, _)) in sub.parts(&plan.nodes[node]).enumerate() {
                path.push((node, index));
                self.lane(plan, code[node].lane(sub, index), lane, path)?;
                path.pop();
            }
        }
        let halts = self.state.halts(self.plan, path) || self.state.ended.is_some();
        if lane.sub.is_some() || lane.now.refused || lane.stops(halts) {
            return Ok(());
        }
        let nodes = plan.nodes.iter().zip(code).skip(lane.at);
        let mut value = lane.output().clone();
        for (node, (step, code)) in (lane.at..).zip(nodes) {
            let is_here = node == lane.at;
            let so_far = || {
                let at = At {
                    path: path.clone(),
                    node,
                };
                let address = self.state.address(self.plan, &at);
                let position = self.positions.get(&address);
                let position = position.map(|position| &position.value);
                position.or_else(|| self.state.signals.get(&address))
            };
            let instead = is_here && lane.now.instead;
            let so_far = if is_here { so_far() } else { None };
            match first(step, code, &value, instead, so_far) {
                First::Read => return Ok(()),
                // Nothing can be said about it at the place itself.
                First::Unread => return Err(self.unread_at(plan, path, node, is_here)),
                First::Gives(next) => value = next,
            }
        }
        match code.last() {
            Some(Code::End(reads)) if path.is_empty() && !reads(&value) => {
                Err(self.unread(path, plan.nodes.len() - 1))
            }
            _ => Ok(()),
        }
    }

    /// The place, or the name of a node after the one the lane is at.
    fn unread_at(&self, plan: &Plan, path: &Path, node: usize, is_here: bool) -> Misfit {
        if is_here {
            return self.unread(path, node);
        }
        let at = At {
            path: path.clone(),
            node: self.state.lane(self.plan, path).1.at,
        };
        let address = self.state.address(self.plan, &at);
        let lane = address.rfind('/').map_or("", |end| &address[..=end]);
        Misfit::new(&format!("{lane}{}", plan.nodes[node].name()), UNREAD)
    }
}

/// What is known before a node begins.
enum First {
    /// It can read what it gets. What it will give is not known.
    Read,
    Unread,
    /// It does nothing with its value, and gives this one if nothing comes.
    Gives(Json),
}

/// `so_far` is how far a repeated step has come, or the answer to a signal.
fn first<A>(
    node: &Node,
    code: &Code<A>,
    value: &Json,
    instead: bool,
    so_far: Option<&Json>,
) -> First {
    let all = |lanes: &mut dyn Iterator<Item = (&Plan, &Arc<[Code<A>]>, Json)>| {
        for (plan, code, mut value) in lanes {
            for (node, code) in plan.nodes.iter().zip(&**code) {
                match first(node, code, &value, false, None) {
                    First::Read => break,
                    First::Unread => return First::Unread,
                    First::Gives(next) => value = next,
                }
            }
        }
        First::Read
    };
    let of = |is_read: bool| if is_read { First::Read } else { First::Unread };
    match (node, code) {
        (
            _,
            Code::Step {
                instead: Some(run), ..
            },
        ) if instead => of(run(value, None).is_ok()),
        (
            _,
            Code::Step {
                does: Does::Run(run),
                ..
            },
        ) => of(run(value, so_far).is_ok()),
        (
            _,
            Code::Step {
                does: Does::Child(_),
                ..
            },
        ) => First::Read,
        (
            Node::Step(Step { kind, .. }),
            Code::Step {
                does: Does::Wait, ..
            },
        ) => First::Gives(match kind {
            Kind::Signal => {
                let answer = so_far.cloned().unwrap_or_else(Json::null);
                Json::list([value.clone(), answer])
            }
            _ => value.clone(),
        }),
        (Node::Choose(choose), Code::Choose { pick, arms }) => match pick(value) {
            Some(arm) => all(&mut std::iter::once((
                &choose.arms[arm],
                &arms[arm],
                value.clone(),
            ))),
            None => First::Unread,
        },
        (Node::All(node), Code::All(code)) => {
            let lanes = node.lanes.iter().zip(code);
            all(&mut lanes.map(|(lane, code)| (&lane.plan, code, value.clone())))
        }
        (Node::Each(node), Code::Each { lane, .. }) => match value.items() {
            Some(items) => all(&mut items.into_iter().map(|item| (&node.lane.plan, lane, item))),
            None => First::Unread,
        },
        _ => unreachable!("the code is that of the definition"),
    }
}

/// `1` is what a definition has that says nothing.
pub(crate) fn version(version: &str) -> Option<String> {
    (version != FIRST_VERSION).then(|| version.to_owned())
}
