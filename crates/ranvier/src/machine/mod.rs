//! The state machine. It knows a definition and a journal and nothing else: no
//! clock, no store, no runner. Everything the library promises about steps is
//! decided here.
//!
//! - [`plan`]: a definition without its code.
//! - [`record`]: what is written to the journal.
//! - [`state`]: a journal folded into where the execution stands.
//! - [`next`]: what there is to do now.
//! - [`decide`]: what an event means. The answer is written down and holds
//!   from then on, whatever a later definition says.
//! - [`adopt`]: whether another definition can go on with an execution.

pub(crate) mod adopt;
pub(crate) mod decide;
pub(crate) mod next;
pub(crate) mod plan;
pub(crate) mod record;
pub(crate) mod state;
pub(crate) mod view;
pub(crate) mod wait;

#[cfg(test)]
pub(crate) mod explore;
#[cfg(test)]
mod rules;
