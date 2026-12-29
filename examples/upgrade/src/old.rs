//! Version 1, as it ran until yesterday. It is only here to have something to
//! go on with: a program has one version of a workflow.

use super::{DAY, Office, PAID};
use ranvier::{Answer, Cx, Failure, Flow, Workflow};

async fn book(cx: Cx<Office>, place: String) -> Result<u32, Failure> {
    cx.does(format!("book a room in {place}"));
    Ok(7)
}

async fn cancel(cx: Cx<Office>, _: String, number: u32) -> Result<(), Failure> {
    cx.does(format!("cancel the room {number}"));
    Ok(())
}

async fn fax(cx: Cx<Office>, number: u32) -> Result<u32, Failure> {
    cx.does(format!("send a fax about the room {number}"));
    Ok(number)
}

async fn ticket(
    _: Cx<Office>,
    (number, paid): (u32, Option<Answer<u32>>),
) -> Result<String, Failure> {
    match paid {
        Some(_) => Ok(format!("a ticket for the room {number}")),
        None => Err(Failure::refused("nobody paid")),
    }
}

pub(crate) fn trip() -> Workflow<Office, String, String> {
    Flow::new("trip")
        .step("book", book)
        .undo(cancel)
        .step("fax", fax)
        .wait_for(&PAID, DAY)
        .step("ticket", ticket)
        .build()
}
