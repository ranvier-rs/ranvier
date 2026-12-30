//! Two services to look at with Studio, whose executions stand in several ways. Their journals
//! and audit logs are in memory: they are there to try out the pages, and for their test.
//!
//! ```text
//! cd studio/web && npm ci && npm run build && cd ../..
//! cargo run -p ranvier-studio --example service -- made
//! cargo run -p ranvier-studio -- --config made/studio.json
//! ```
//!
//! It writes the files of Studio into the folder `made`: open <http://127.0.0.1:8190> and log
//! in as `kim`, `lee` or `ann` with the password `look at the shop`. In `books` they approve in
//! Studio, and `shop` takes that only from people themselves. Or log in with "Example Corp",
//! which believes whoever comes.

mod provider;

use ranvier::{Caller, Client, Cx, Failure, Flow, Flows, MemoryStore, Runner, Schedule, Workflow};
use ranvier_http::{Server, terminated};
use ranvier_inspector::{Asked, Auditor, Credentials, Inspector, Look, Proof, Written};
use serde_json::json;
use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

type AnyError = Box<dyn Error + Send + Sync>;

const PASSWORD: &str = "look at the shop";

async fn reserve(_: Cx<()>, books: Vec<String>) -> Result<Vec<String>, Failure> {
    Ok(books)
}

async fn put_back(_: Cx<()>, _: Vec<String>, _: Vec<String>) -> Result<(), Failure> {
    Ok(())
}

/// The bank never says whether it has the money for a "map".
async fn charge(_: Cx<()>, books: Vec<String>) -> Result<Vec<String>, Failure> {
    match books.first().map(String::as_str) {
        Some("map") => Err(Failure::unknown("the bank did not answer")),
        Some("piano") => Err(Failure::refused("the card was declined")),
        _ => Ok(books),
    }
}

async fn pay_back(_: Cx<()>, _: Vec<String>, _: Vec<String>) -> Result<(), Failure> {
    Ok(())
}

async fn wrap(_: Cx<()>, book: String) -> Result<String, Failure> {
    match book.as_str() {
        "vase" => Err(Failure::unknown("the machine stopped in the middle")),
        _ => Ok(book),
    }
}

async fn thank(_: Cx<()>, _: Vec<String>) -> Result<(), Failure> {
    Ok(())
}

async fn count(_: Cx<()>, (): ()) -> Result<(), Failure> {
    Ok(())
}

fn order() -> Workflow<(), Vec<String>, ()> {
    let parcel = Flow::new("parcel").step("wrap", wrap).build();
    Flow::new("order")
        .version("3")
        .step("reserve", reserve)
        .undo(put_back)
        .step("charge", charge)
        .undo(pay_back)
        .each("pack", 2, parcel)
        .step("thank", thank)
        .build()
}

fn stocktaking() -> Workflow<(), (), ()> {
    Flow::new("stocktaking").step("count", count).build()
}

/// The entries in memory. That of `ranvier-audit` keeps them, and seals them.
#[derive(Default)]
struct Entries(Mutex<Vec<Written>>);

impl Auditor for Entries {
    async fn record(&self, asked: &Asked) -> Result<(), AnyError> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let mut entry = Written::default();
        entry.id = i64::try_from(all.len())? + 1;
        entry.at = i64::try_from(now.as_micros())?;
        entry.what.clone_from(&asked.what);
        entry.target = Some(asked.target.clone());
        entry.subject.clone_from(&asked.by.subject);
        entry.via = asked.by.via().map(ToOwned::to_owned);
        entry.tenant.clone_from(&asked.tenant);
        entry.request = Some(asked.request.clone());
        entry.outcome = asked.status.map(|status| status.to_string());
        entry.reason.clone_from(&asked.reason);
        all.push(entry);
        Ok(())
    }

    async fn find(&self, look: &Look) -> Result<Option<Vec<Written>>, AnyError> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let fits =
            |said: &Option<String>, it: Option<&String>| said.is_none() || said.as_ref() == it;
        let found = all.iter().rev().filter(|it| {
            fits(&look.target, it.target.as_ref())
                && fits(&look.subject, Some(&it.subject))
                && fits(&look.tenant, it.tenant.as_ref())
                && fits(&look.what, Some(&it.what))
                && fits(&look.request, it.request.as_ref())
                && look.before.is_none_or(|before| it.id < before)
        });
        Ok(Some(found.take(look.limit as usize).cloned().collect()))
    }

    async fn check(&self) -> Result<Option<Proof>, AnyError> {
        let mut proof = Proof::default();
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        proof.open = i64::try_from(all.len())?;
        proof.open_since = all.first().map(|it| it.at);
        Ok(Some(proof))
    }
}

const BOOKS: ([u8; 4], u16) = ([127, 0, 0, 1], 9190);
const SHOP: ([u8; 4], u16) = ([127, 0, 0, 1], 9191);
const PROVIDER: ([u8; 4], u16) = ([127, 0, 0, 1], 9192);

/// What Studio is started with, for these services.
fn write(folder: &Path, token: &str) -> Result<(), AnyError> {
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join("token"), token)?;
    std::fs::write(folder.join("secret"), provider::SECRET)?;
    // Studio makes the hash itself, as a person would let it.
    let mut hash = Command::new(env!("CARGO"));
    let hash = hash.args(["run", "--quiet", "-p", "ranvier-studio", "--", "hash"]);
    let mut hash = hash.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let mut input = hash.stdin.take().ok_or("no input")?;
    input.write_all(PASSWORD.as_bytes())?;
    drop(input);
    let hash = String::from_utf8(hash.wait_with_output()?.stdout)?;
    let hash = hash.trim();
    let service = |name, port| {
        let url = format!("http://127.0.0.1:{port}");
        json!({"name": name, "url": url, "token_file": "token"})
    };
    let settings = json!({
        "listen": "127.0.0.1:8190",
        "without_https": true,
        "services": [service("books", BOOKS.1), service("shop", SHOP.1), service("gone", 9199)],
        "operators": [
            {"name": "kim", "password": hash, "roles": ["operator"], "all_tenants": true},
            {"name": "lee", "password": hash, "roles": ["operator"], "all_tenants": true},
            {"name": "ann", "password": hash, "tenant": "red"},
        ],
        "provider": {
            "title": "Example Corp",
            "issuer": format!("http://127.0.0.1:{}", PROVIDER.1),
            "client_id": provider::CLIENT,
            "client_secret_file": "secret",
            "studio_url": "http://127.0.0.1:8190",
            "name_claim": "email",
            "people": [{"claim": "groups", "value": "shop", "roles": ["operator"], "tenant": "red"}],
        },
    });
    std::fs::write(folder.join("studio.json"), format!("{settings:#}"))?;
    Ok(())
}

async fn service(
    address: ([u8; 4], u16),
    token: &str,
    may_approve: bool,
) -> Result<Server, AnyError> {
    let credentials = json!([
        {"token": token, "subject": "studio", "all_tenants": true,
         "acts_for": {"all_tenants": true, "roles": ["operator"], "approvals": may_approve}},
        // Lee, with a credential of their own.
        {"token": token.replace("only", "lee-"), "subject": "lee", "all_tenants": true,
         "roles": ["operator"]},
    ]);
    let credentials = Credentials::read(&credentials.to_string())?;
    let client = Client::new(MemoryStore::new()).across_tenants();
    let nightly = Schedule::cron("nightly", "0 3 * * *", "Asia/Seoul");
    let flows = Flows::new().with(order()).with(stocktaking());
    let flows = flows.schedule(nightly, &stocktaking(), |_| ());
    let runner = Runner::new(&client, (), flows);
    let inspector = Inspector::new(&client, credentials)
        .runner(runner.handle())
        .audited(Entries::default());
    tokio::spawn(runner.run(terminated()));

    for (id, tenant, books) in [
        ("order-1", "red", &["map"][..]),
        ("order-2", "blue", &["atlas", "vase", "atlas"]),
        ("order-3", "red", &["piano"]),
        ("order-4", "red", &["atlas"]),
        ("order-5", "blue", &["map"]),
    ] {
        let mut shop = Caller::new("website");
        shop.tenant = Some(tenant.to_owned());
        let books = books.iter().map(ToString::to_string).collect();
        client.by(shop).start(&order(), id, &books).await?;
        client.wait(&order(), id).await?;
    }
    Ok(Server::bind(address, inspector)?)
}

#[tokio::main]
async fn main() -> Result<(), AnyError> {
    let folder = std::env::args().nth(1).unwrap_or("made".to_owned());
    let token = "only-for-trying-it-out-on-this-computer";
    write(Path::new(&folder), token)?;
    let books = service(BOOKS, token, true).await?;
    let shop = service(SHOP, token, false).await?;
    let people = [
        (
            "sam@example.com",
            json!({"email": "sam@example.com", "email_verified": true, "groups": ["all", "shop"]}),
        ),
        (
            "pat@example.com",
            json!({"email": "pat@example.com", "email_verified": true, "groups": ["all"]}),
        ),
    ];
    let provider = provider::Provider::new("http://127.0.0.1:8190/", &people)?;
    _ = provider
        .issuer
        .set(format!("http://127.0.0.1:{}", PROVIDER.1));
    let provider = Server::bind(PROVIDER, provider::routes(provider))?;
    #[expect(clippy::print_stdout, reason = "whoever has started it waits for this")]
    {
        println!("http://{} http://{}", books.address(), shop.address());
    }
    tokio::try_join!(
        books.run(terminated()),
        shop.run(terminated()),
        provider.run(terminated())
    )?;
    Ok(())
}
