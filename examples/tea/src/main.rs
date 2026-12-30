//! Tea has to draw for three minutes, also if somebody stops the program meanwhile. There is no
//! database server: the journal is in a file.
//!
//! ```text
//! cargo run -p example-tea -- sencha
//! ^C
//! cargo run -p example-tea -- sencha
//! ```

#![expect(clippy::print_stdout, reason = "it is a program for a terminal")]

mod sqlite;
#[cfg(test)]
mod tests;

use ranvier::{Client, Cx, End, Failure, Flow, Flows, Outcome, Runner, ShelfStore, Workflow};
use sqlite::File;
use std::error::Error;
use std::path::Path;
use std::time::Duration;
use tokio::sync::oneshot;

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const MINUTE: Duration = Duration::from_secs(60);

async fn pour(_: Cx<()>, tea: String) -> std::result::Result<String, Failure> {
    println!("Pour hot water on the {tea}. It takes three minutes.");
    Ok(tea)
}

async fn serve(_: Cx<()>, tea: String) -> std::result::Result<String, Failure> {
    Ok(format!("The {tea} is ready."))
}

fn tea() -> Workflow<(), String, String> {
    Flow::new("tea")
        .step("pour", pour)
        .sleep("draw", 3 * MINUTE)
        .step("serve", serve)
        .build()
}

async fn store(path: &Path) -> Result<ShelfStore<File>> {
    Ok(ShelfStore::on(File::open(path).await?))
}

#[tokio::main]
async fn main() -> Result {
    let name = std::env::args().nth(1).unwrap_or_else(|| "tea".to_owned());
    let tea = tea();
    let client = Client::new(store(Path::new("tea.db")).await?);
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = Runner::new(&client, (), Flows::new().with(tea.clone()));
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));

    // If it was started before, it goes on where it was.
    client.start(&tea, &name, &name).await?;
    tokio::select! {
        outcome = client.wait(&tea, &name) => match outcome? {
            Outcome::Ended(End::Completed(said)) => println!("{said}"),
            other => println!("{other:?}"),
        },
        _ = tokio::signal::ctrl_c() => println!("It goes on drawing. Come back for it."),
    }
    _ = stop.send(());
    Ok(runner.await??)
}
