//! The program as people run it, and an Inspector as services have it.

#![expect(clippy::unwrap_used, reason = "all of this is tests")]

mod files;
mod mcp;
mod ops;

use ranvier::{Client, Cx, Failure, Flow, Flows, MemoryStore, Runner, Schedule, Workflow};
use ranvier_http::Server;
use ranvier_inspector::{Asked, Auditor, Credentials, Inspector, Look, Proof, Written};
use serde_json::{Value, json};
use std::error::Error;
use std::future::pending;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) const KIM: &str = "the-token-of-kim-which-is-long-enough";
pub(crate) const LEE: &str = "the-token-of-lee-which-is-long-enough";
pub(crate) const RED: &str = "the-token-of-red-which-is-long-enough";
pub(crate) const BOT: &str = "the-token-of-bot-which-is-long-enough";
pub(crate) const EYE: &str = "the-token-of-eye-which-is-long-enough";

/// What a run of the program has said.
#[derive(Debug)]
pub(crate) struct Ran {
    pub(crate) code: i32,
    pub(crate) out: String,
    pub(crate) err: String,
}

impl Ran {
    pub(crate) fn json(&self) -> Value {
        assert_eq!(self.code, 0, "{self:?}");
        serde_json::from_str(&self.out).unwrap()
    }
}

/// The program, with nothing of the environment that is about it.
pub(crate) fn program() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ranvier"));
    for name in ["RANVIER_INSPECTOR_URL", "RANVIER_INSPECTOR_TOKEN"] {
        command.env_remove(name);
    }
    // It must not matter that there is one.
    command.env("HTTP_PROXY", "http://127.0.0.1:9");
    command
}

pub(crate) fn run(mut command: Command) -> Ran {
    let output = command.stdin(Stdio::null()).output().unwrap();
    Ran {
        code: output.status.code().unwrap(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

/// A command line, with everything after a space another argument.
pub(crate) fn ranvier(arguments: &str) -> Ran {
    let mut command = program();
    command.args(arguments.split_whitespace());
    run(command)
}

async fn book(_: Cx<()>, amount: u32) -> Result<u32, Failure> {
    Ok(amount)
}

async fn unbook(_: Cx<()>, _: u32, _: u32) -> Result<(), Failure> {
    Ok(())
}

/// A reason that would clear the screen.
async fn pay(_: Cx<()>, _: u32) -> Result<String, Failure> {
    Err(Failure::unknown("no answer\u{1b}[2J from the bank"))
}

pub(crate) fn refund() -> Workflow<(), u32, String> {
    let flow = Flow::new("refund").step("book", book).undo(unbook);
    flow.step("pay", pay).build()
}

/// It says of every entry what was looked for.
struct Book;

impl Auditor for Book {
    async fn record(&self, _: &Asked) -> Result<(), Box<dyn Error + Send + Sync>> {
        Ok(())
    }

    async fn find(
        &self,
        look: &Look,
    ) -> Result<Option<Vec<Written>>, Box<dyn Error + Send + Sync>> {
        let mut written = Written::default();
        written.id = 7;
        written.subject = "kim".to_owned();
        written.what = "inspector.cancel".to_owned();
        written.target.clone_from(&look.target);
        written.outcome = Some("done".to_owned());
        Ok(Some(vec![written]))
    }

    async fn check(&self) -> Result<Option<Proof>, Box<dyn Error + Send + Sync>> {
        let mut proof = Proof::default();
        proof.entries = 3;
        proof.broken = vec!["seal 1".to_owned()];
        Ok(Some(proof))
    }
}

/// A service with executions that wait for a person.
pub(crate) struct Service {
    pub(crate) url: String,
    pub(crate) client: Client<MemoryStore>,
}

impl Service {
    pub(crate) async fn new(ids: &[&str]) -> Self {
        let client = Client::new(MemoryStore::new());
        for id in ids {
            client.start(&refund(), id, &30).await.unwrap();
        }
        let nightly = Schedule::cron("nightly", "0 3 * * *", "UTC");
        let flows = Flows::new().with(refund());
        let flows = flows.schedule(nightly, &refund(), |_| 1);
        let runner = Runner::new(&client, (), flows);
        let operators = json!([
            {"token": KIM, "subject": "kim", "all_tenants": true, "roles": ["operator"]},
            {"token": LEE, "subject": "lee", "all_tenants": true, "roles": ["operator"]},
            {"token": RED, "subject": "red", "tenant": "red"},
            {"token": BOT, "subject": "bot", "all_tenants": true, "roles": ["operator"], "agent": true},
            {"token": EYE, "subject": "eye", "all_tenants": true, "agent": true},
        ]);
        let operators = Credentials::read(&operators.to_string()).unwrap();
        let inspector = Inspector::new(&client, operators).runner(runner.handle());
        let server = Server::bind(([127, 0, 0, 1], 0), inspector.audited(Book)).unwrap();
        let url = format!("http://{}", server.address());
        tokio::spawn(runner.run(pending()));
        tokio::spawn(server.run(pending()));
        for id in ids {
            client.wait(&refund(), id).await.unwrap();
        }
        while client.schedules().await.unwrap().is_empty()
            || client.runners().await.unwrap().is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Self { url, client }
    }

    /// The program for whoever has this token.
    pub(crate) fn program(&self, token: &str) -> Command {
        let mut command = program();
        command.env("RANVIER_INSPECTOR_URL", &self.url);
        command.env("RANVIER_INSPECTOR_TOKEN", token);
        command.arg("ops");
        command
    }

    /// As [`ranvier`], after `ranvier ops`.
    pub(crate) fn ops(&self, token: &str, arguments: &str) -> Ran {
        let mut command = self.program(token);
        command.args(arguments.split_whitespace());
        run(command)
    }

    pub(crate) async fn revision(&self, id: &str) -> u64 {
        self.client.explain(id).await.unwrap().summary.revision
    }
}

/// Something else on the other side: it gives these answers, one after another, and at the
/// end what it was asked.
pub(crate) fn other(answers: &[&str]) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answers: Vec<_> = answers.iter().map(|it| (*it).to_owned()).collect();
    let asked = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for answer in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut all = Vec::new();
            while !all.ends_with(b"\r\n\r\n") {
                let mut one = [0];
                stream.read_exact(&mut one).unwrap();
                all.push(one[0]);
            }
            asked.push(String::from_utf8(all).unwrap());
            stream.write_all(answer.as_bytes()).unwrap();
        }
        asked
    });
    (url, asked)
}

pub(crate) fn answer(status: &str, body: &str) -> String {
    let length = body.len();
    format!("HTTP/1.1 {status}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}")
}
