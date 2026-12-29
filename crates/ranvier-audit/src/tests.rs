//! Most of these need a database: `RANVIER_TEST_PG=postgres://… cargo test -- --include-ignored`.

use super::*;
use ranvier::{Caller, Delegation};
use serde_json::json;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

/// Tables of its own for one test. They stay if the test fails.
struct Place {
    pool: PgPool,
    prefix: String,
    log: Log,
}

fn keys() -> Keys {
    Keys::new("2027", [7; 32])
}

fn entry(what: &str) -> Entry {
    Entry::new(&Caller::new("kim"), what)
}

impl Place {
    async fn new() -> Self {
        let url = std::env::var("RANVIER_TEST_PG").expect("RANVIER_TEST_PG names a database");
        let options: PgConnectOptions = url.parse().unwrap();
        let options = options.options([("synchronous_commit", "off")]);
        let pool = PgPoolOptions::new().max_connections(4);
        let pool = pool.connect_with(options).await.unwrap();
        let prefix = format!("a{}", Uuid::new_v4().simple());
        let log = Log::create(pool.clone(), &prefix, keys()).await.unwrap();
        Self { pool, prefix, log }
    }

    /// Two seals of three entries.
    async fn full() -> Self {
        let place = Self::new().await;
        for _ in 0..2 {
            for what in ["a", "b", "c"] {
                place.log.write(entry(what).on("x")).await.unwrap();
            }
            assert_eq!(place.log.seal_all().await.unwrap(), 1);
        }
        place
    }

    async fn sql(&self, sql: &str) {
        let sql = sql.replace("{t}", &format!("{}_audit", self.prefix));
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn broken(&self) -> Vec<String> {
        let checked = self.log.check(&[]).await.unwrap();
        checked.broken.iter().map(ToString::to_string).collect()
    }

    async fn done(self) {
        self.sql("DROP TABLE {t}, {t}_seal").await;
    }
}

#[test]
fn aud_001_only_plain_names_are_taken() {
    let sql = Log::schema_sql("ops.shop").unwrap();
    assert!(sql.contains(r#"EXISTS "ops"."shop_audit" ("#));
    assert!(sql.contains(r#"EXISTS "shop_audit_open" ON "ops"."shop_audit" ("#));
    assert!(!sql.contains('{'));
    let long = "a".repeat(50);
    for bad in [
        "", ".", "a.", ".a", "a.b.c", "A", "1a", "a b", "a\"", "a;b", "é", &long,
    ] {
        assert!(
            matches!(Log::schema_sql(bad), Err(AuditError::Prefix)),
            "{bad:?}"
        );
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_001_the_tables_have_to_be_there() {
    let place = Place::new().await;
    let again = Log::create(place.pool.clone(), &place.prefix, keys()).await;
    assert!(again.is_ok());
    let none = Log::open(place.pool.clone(), "nobody_has_this", keys()).await;
    assert!(matches!(none, Err(AuditError::NoTables)), "{none:?}");
    let none = Log::open(place.pool.clone(), "no_schema.a", keys()).await;
    assert!(matches!(none, Err(AuditError::NoTables)), "{none:?}");
    place.sql("ALTER TABLE {t} DROP COLUMN request").await;
    let old = Log::open(place.pool.clone(), &place.prefix, keys()).await;
    assert!(matches!(old, Err(AuditError::NoTables)), "{old:?}");
    place.done().await;
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_002_an_entry_is_there_if_its_transaction_is() {
    let place = Place::new().await;
    let mut tx = place.pool.begin().await.unwrap();
    place.log.record(&mut tx, entry("gone")).await.unwrap();
    tx.rollback().await.unwrap();

    let scope = Delegation::everywhere().roles(["operator"]);
    let mut web = Caller::new("web");
    web.agent = true;
    let ann = web.acting_for(&scope, "ann", Some("red"), &[]).unwrap();
    let mut tx = place.pool.begin().await.unwrap();
    let whole = Entry::new(&ann, "order.cancel")
        .on("order/7")
        .because("the customer asked")
        .outcome("done")
        .request("r-1")
        .detail(json!({"amount": 30}));
    place.log.record(&mut tx, whole).await.unwrap();
    // Another one does not wait for it, and is sealed before it.
    place
        .log
        .write(entry("login").tenant("blue"))
        .await
        .unwrap();
    assert_eq!(place.log.seal_all().await.unwrap(), 1);
    tx.commit().await.unwrap();
    assert_eq!(place.log.seal_all().await.unwrap(), 1);
    assert_eq!(place.log.seal_all().await.unwrap(), 0);
    assert_eq!(place.broken().await, [""; 0]);

    let all = place.log.search(&Search::default()).await.unwrap();
    let [login, order] = &all[..] else {
        panic!("{all:?}");
    };
    assert_eq!((login.what.as_str(), login.seal), ("login", Some(1)));
    assert_eq!(login.tenant.as_deref(), Some("blue"));
    assert_eq!(order.seal, Some(2));
    assert_eq!(order.subject, "ann");
    assert_eq!(order.via.as_deref(), Some("web"));
    assert!(order.agent);
    let texts = [&order.tenant, &order.target, &order.reason];
    let texts = texts.map(|text| text.as_deref().unwrap());
    assert_eq!(texts, ["red", "order/7", "the customer asked"]);
    assert_eq!(order.detail.as_deref(), Some(r#"{"amount":30}"#));
    place.done().await;
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_003_whatever_is_changed_is_found() {
    let one = |why: &str| vec![why.to_owned()];
    let count = "seal 1: there are not as many entries as it was made for";
    let changed = "seal 1: an entry was changed";
    let code = "seal 1: it was changed, or made with another key";
    for (sql, expected) in [
        ("DELETE FROM {t} WHERE id = 2", one(count)),
        (
            "UPDATE {t} SET seal = NULL, place = NULL WHERE id = 2",
            one(count),
        ),
        (
            "INSERT INTO {t} (what, subject, agent, seal, place) VALUES ('d', 'kim', false, 1, 9)",
            one(count),
        ),
        ("UPDATE {t} SET what = 'z' WHERE id = 2", one(changed)),
        (
            "UPDATE {t} SET at = at + interval '1 microsecond' WHERE id = 2",
            one(changed),
        ),
        ("UPDATE {t} SET target = NULL WHERE id = 2", one(changed)),
        ("UPDATE {t} SET subject = 'lee' WHERE id = 2", one(changed)),
        ("UPDATE {t} SET via = 'web' WHERE id = 2", one(changed)),
        ("UPDATE {t} SET agent = true WHERE id = 2", one(changed)),
        ("UPDATE {t} SET tenant = 'red' WHERE id = 2", one(changed)),
        ("UPDATE {t} SET reason = 'so' WHERE id = 2", one(changed)),
        ("UPDATE {t} SET outcome = 'so' WHERE id = 2", one(changed)),
        ("UPDATE {t} SET request = 'so' WHERE id = 2", one(changed)),
        ("UPDATE {t} SET detail = '1' WHERE id = 2", one(changed)),
        (
            "UPDATE {t} SET place = 4 - place + 10 WHERE seal = 1",
            one(changed),
        ),
        (
            "UPDATE {t}_seal SET at = at + 1 WHERE number = 1",
            one(code),
        ),
        (
            "UPDATE {t}_seal SET first_at = 0 WHERE number = 1",
            one(code),
        ),
        (
            "UPDATE {t}_seal SET last_at = 0 WHERE number = 1",
            one(code),
        ),
        (
            "UPDATE {t}_seal SET key = '2026' WHERE number = 1",
            one("seal 1: its key is not there"),
        ),
        (
            "UPDATE {t}_seal SET previous = 'aa' WHERE number = 2",
            vec![
                "seal 2: it does not follow the one before".to_owned(),
                "seal 2: it was changed, or made with another key".to_owned(),
            ],
        ),
        (
            "UPDATE {t}_seal SET mac = 'x' WHERE number = 1",
            vec![
                "seal 1: its code is not one".to_owned(),
                "seal 2: it does not follow the one before".to_owned(),
            ],
        ),
        (
            "DELETE FROM {t} WHERE seal = 1; DELETE FROM {t}_seal WHERE number = 1",
            one("seal 2: the one before is missing"),
        ),
        (
            "DELETE FROM {t}_seal WHERE number = 2",
            one("3 entries are under a seal that is not there"),
        ),
    ] {
        let place = Place::full().await;
        assert_eq!(place.broken().await, [""; 0]);
        place.sql(sql).await;
        assert_eq!(place.broken().await, expected, "{sql}");
        place.done().await;
    }
}

#[derive(Default)]
struct Shelf {
    seals: Mutex<Vec<Seal>>,
    is_closed: AtomicBool,
}

struct To(Arc<Shelf>);

impl Anchor for To {
    async fn keep(&self, seal: &Seal) -> Result<(), BoxError> {
        if self.0.is_closed.load(Ordering::Relaxed) {
            return Err("nobody opens".into());
        }
        self.0.seals.lock().unwrap().push(seal.clone());
        Ok(())
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_004_what_is_kept_elsewhere_cannot_be_deleted_here() {
    let mut place = Place::new().await;
    let shelf = Arc::new(Shelf::default());
    place.log = place.log.anchor(To(shelf.clone()));
    let kept = || shelf.seals.lock().unwrap().clone();
    place.log.write(entry("a")).await.unwrap();
    place.log.seal_all().await.unwrap();
    // It is asked again until it has it.
    shelf.is_closed.store(true, Ordering::Relaxed);
    place.log.write(entry("b")).await.unwrap();
    let error = place.log.seal_all().await.unwrap_err();
    assert_eq!(error.to_string(), "it could not be kept: nobody opens");
    assert_eq!(kept().len(), 1);
    shelf.is_closed.store(false, Ordering::Relaxed);
    assert_eq!(place.log.seal_all().await.unwrap(), 0);
    assert_eq!(
        kept().iter().map(|seal| seal.number).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(place.log.check(&kept()).await.unwrap().broken, []);

    // Whoever deletes the last ones leaves no trace but there.
    place
        .sql("DELETE FROM {t} WHERE seal = 2; DELETE FROM {t}_seal WHERE number = 2")
        .await;
    assert_eq!(place.broken().await, [""; 0]);
    let checked = place.log.check(&kept()).await.unwrap();
    let missing = "seal 2: it was kept elsewhere, and is missing here";
    assert_eq!(checked.broken.len(), 1);
    assert_eq!(checked.broken[0].to_string(), missing);
    // Neither does whoever has the key and makes another one.
    place.log.write(entry("c")).await.unwrap();
    let forger = Log::open(place.pool.clone(), &place.prefix, keys())
        .await
        .unwrap();
    forger.seal_all().await.unwrap();
    assert_eq!(place.broken().await, [""; 0]);
    let checked = place.log.check(&kept()).await.unwrap();
    let other = "seal 2: it is not the one that was kept elsewhere";
    assert_eq!(checked.broken[0].to_string(), other);
    place.done().await;
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_005_old_entries_go_into_files_that_can_be_checked() {
    let place = Place::full().await;
    let files = Mutex::new(Vec::new());
    let keep = async |file: File| {
        files.lock().unwrap().push(file);
        Ok(())
    };
    let hour = Duration::from_secs(3600);
    assert_eq!(place.log.archive(hour, &keep).await.unwrap(), 0);
    let error = place
        .log
        .archive(Duration::ZERO, async |_| Err("full".into()));
    assert!(matches!(error.await, Err(AuditError::Kept(_))));
    let before = place.log.check(&[]).await.unwrap();
    assert_eq!((before.entries, before.archived_to), (6, None));

    assert_eq!(place.log.archive(Duration::ZERO, &keep).await.unwrap(), 2);
    let files = files.into_inner().unwrap();
    assert_eq!(
        files[0].name,
        format!("{}-audit-000000000001.jsonl", place.prefix)
    );
    let after = place.log.check(&[]).await.unwrap();
    assert_eq!((after.seals, after.entries), (2, 0));
    assert_eq!((after.archived_to, &after.broken[..]), (Some(2), &[][..]));

    let first = keys().check_file(&files[0].content).unwrap();
    let second = keys().check_file(&files[1].content).unwrap();
    assert_eq!(second.previous, first.mac);
    let other = Keys::new("2028", [8; 32]).with("2027", [7; 32]);
    assert_eq!(other.check_file(&files[0].content), Ok(first));
    let text = String::from_utf8(files[0].content.clone()).unwrap();
    for (bad, why) in [
        (String::new(), "it does not begin with a seal"),
        (
            text.replacen("\"count\":3", "\"count\":2", 1),
            "seal 1: it was changed, or made with another key",
        ),
        (
            text.replacen("\"what\":\"b\"", "\"what\":\"z\"", 1),
            "seal 1: an entry was changed",
        ),
        (
            text.lines().take(3).collect::<Vec<_>>().join("\n"),
            "seal 1: there are not as many entries as it was made for",
        ),
        (format!("{text}so"), "seal 1: a line is no entry"),
    ] {
        let error = keys().check_file(bad.as_bytes()).unwrap_err();
        assert_eq!(error.to_string(), why);
    }
    assert!(
        Keys::new("2027", [8; 32])
            .check_file(text.as_bytes())
            .is_err()
    );

    // What comes after goes on where the files end.
    place.log.write(entry("d")).await.unwrap();
    place.log.seal_all().await.unwrap();
    assert_eq!(place.broken().await, [""; 0]);
    // What is not as it was is evidence, and stays.
    place.sql("UPDATE {t} SET what = 'z'").await;
    let error = place.log.archive(Duration::ZERO, keep_none).await;
    assert!(matches!(error, Err(AuditError::Broken(_))), "{error:?}");
    place.done().await;
}

async fn keep_none(_: File) -> Result<(), BoxError> {
    panic!("it is not given away");
}

/// Whoever may change the tables does not have the key.
#[tokio::test]
#[ignore = "needs a database"]
async fn aud_003_entries_that_are_only_said_to_be_in_a_file() {
    let place = Place::full().await;
    place
        .log
        .archive(Duration::ZERO, async |_| Ok(()))
        .await
        .unwrap();
    let code = "SELECT archived_mac FROM {t}_seal WHERE number = 1";
    let code = code.replace("{t}", &format!("{}_audit", place.prefix));
    let code: String = sqlx::query_scalar(AssertSqlSafe(code))
        .fetch_one(&place.pool)
        .await
        .unwrap();
    let back =
        "INSERT INTO {t} (what, subject, agent, seal, place) VALUES ('a', 'kim', false, 1, 1)";
    place.sql(back).await;
    let why = "seal 1: its entries are said to be in a file, and some are here";
    assert_eq!(place.broken().await, [why]);
    place.done().await;

    let place = Place::full().await;
    for said in ["", "00", &code] {
        let sql = format!(
            "UPDATE {{t}}_seal SET archived_at = now(), archived_mac = '{said}' WHERE number = 1;
             DELETE FROM {{t}} WHERE seal = 1"
        );
        place.sql(&sql).await;
        let why = "seal 1: somebody without the key says that its entries are in a file";
        assert_eq!(place.broken().await, [why]);
        let error = place.log.archive(Duration::ZERO, async |_| Ok(())).await;
        assert!(matches!(error, Err(AuditError::Broken(_))), "{error:?}");
    }
    place.done().await;
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_006_several_processes_seal_and_the_end_seals_what_is_left() {
    let place = Place::new().await;
    let (ends, is_over) = tokio::sync::watch::channel(false);
    let sealers: Vec<_> = (0..3)
        .map(|_| {
            let (log, mut is_over) = (place.log.clone(), is_over.clone());
            let log = log.every(Duration::from_millis(1));
            tokio::spawn(log.run(async move { _ = is_over.wait_for(|it| *it).await }))
        })
        .collect();
    for number in 0..60 {
        place.log.write(entry(&number.to_string())).await.unwrap();
    }
    place.log.write(entry("last")).await.unwrap();
    ends.send(true).unwrap();
    for sealer in sealers {
        sealer.await.unwrap();
    }
    let checked = place.log.check(&[]).await.unwrap();
    assert_eq!((checked.entries, checked.open), (61, 0));
    assert_eq!(checked.broken, []);
    assert!(checked.seals > 1);
    place.done().await;
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_006_many_entries_are_several_seals_at_once() {
    let place = Place::new().await;
    let many = "INSERT INTO {t} (what, subject, agent)
        SELECT number::text, 'kim', false FROM generate_series(1, 20001) AS number";
    place.sql(many).await;
    assert_eq!(place.log.seal_all().await.unwrap(), 3);
    let checked = place.log.check(&[]).await.unwrap();
    assert_eq!((checked.entries, checked.open), (20_001, 0));
    assert_eq!(checked.broken, []);
    let all = Search {
        limit: 501,
        ..Search::default()
    };
    assert_eq!(place.log.search(&all).await.unwrap().len(), 500);
    place.done().await;
}

#[tokio::test]
#[ignore = "needs a database"]
async fn aud_007_entries_are_found_and_what_is_not_sealed_is_said() {
    let place = Place::new().await;
    let kim = || Caller::new("kim");
    let mut red = Caller::new("lee");
    red.tenant = Some("red".to_owned());
    let all = [
        Entry::new(&kim(), "login"),
        Entry::new(&red, "login"),
        Entry::new(&kim(), "cancel").on("order/7").request("r-1"),
        Entry::new(&red, "cancel").on("order/8"),
    ];
    for entry in all {
        place.log.write(entry).await.unwrap();
    }
    let checked = place.log.check(&[]).await.unwrap();
    assert_eq!((checked.open, checked.seals), (4, 0));
    assert!(checked.open_since.is_some());
    let ids = async |search: Search| {
        let found = place.log.search(&search).await.unwrap();
        found.iter().map(|entry| entry.id).collect::<Vec<_>>()
    };
    let all = Search::default;
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(ids(all()).await, [4, 3, 2, 1]);
    assert_eq!(ids(Search { limit: 2, ..all() }).await, [4, 3]);
    assert_eq!(
        ids(Search {
            before: Some(3),
            ..all()
        })
        .await,
        [2, 1]
    );
    assert_eq!(
        ids(Search {
            target: some("order/7"),
            ..all()
        })
        .await,
        [3]
    );
    assert_eq!(
        ids(Search {
            subject: some("kim"),
            ..all()
        })
        .await,
        [3, 1]
    );
    assert_eq!(
        ids(Search {
            tenant: some("red"),
            ..all()
        })
        .await,
        [4, 2]
    );
    assert_eq!(
        ids(Search {
            what: some("login"),
            ..all()
        })
        .await,
        [2, 1]
    );
    assert_eq!(
        ids(Search {
            request: some("r-1"),
            ..all()
        })
        .await,
        [3]
    );
    place.done().await;
}

#[test]
fn aud_008_no_key_is_shown() {
    let keys = Keys::new("2027", [77; 32]).with("2026", [78; 32]);
    let text = format!("{keys:?}");
    assert!(text.contains("2026") && !text.contains("77") && !text.contains("78"));
    // The key of a name stays the one it had first.
    let same = Keys::new("2027", [77; 32]).with("2027", [1; 32]);
    let seal = keys.seal(None, 1, &[]);
    assert_eq!(same.check(&seal), Ok(()));
}

#[cfg(feature = "inspector")]
#[tokio::test]
#[ignore = "needs a database"]
async fn aud_009_what_operators_do_is_in_the_log() {
    use ranvier::{Client, MemoryStore};
    use ranvier_http::http::Request;
    use ranvier_http::{Body, Endpoint};
    use ranvier_inspector::{Credentials, Inspector};

    let place = Place::new().await;
    let token = "the-token-of-kim-which-is-long-enough";
    let kim =
        json!([{"token": token, "subject": "kim", "all_tenants": true, "roles": ["operator"]}]);
    let credentials = Credentials::read(&kim.to_string()).unwrap();
    let inspector = Inspector::new(&Client::new(MemoryStore::new()), credentials);
    let endpoint: Endpoint = inspector.audited(place.log.clone()).into();
    let ask = async |method: &str, path: &str, body: &str| {
        let request = Request::builder().method(method).uri(path);
        let request = request.header("authorization", format!("Bearer {token}"));
        let request = request.header("content-type", "application/json");
        let request = request.body(Body::from(body.to_owned())).unwrap();
        endpoint.ask(request).await.status().as_u16()
    };
    let stop = r#"{"mode": "draining", "reason": "the move"}"#;
    assert_eq!(ask("PUT", "/v1/store/mode", stop).await, 204);
    assert_eq!(ask("POST", "/v1/executions/no/cancel", "").await, 404);
    let all = place.log.search(&Search::default()).await.unwrap();
    let said = |it: &Recorded| {
        let target = it.target.clone().unwrap_or_default();
        format!(
            "{} {target} {:?} {:?} {:?}",
            it.what, it.reason, it.outcome, it.detail
        )
    };
    let said: Vec<_> = all.iter().rev().map(said).collect();
    let mode = r#"Some("{\"mode\":\"draining\"}")"#;
    assert_eq!(
        said,
        [
            format!(r#"inspector.setMode store Some("the move") None {mode}"#),
            format!(r#"inspector.setMode store Some("the move") Some("done") {mode}"#),
            "inspector.cancel executions/no None None None".to_owned(),
            r#"inspector.cancel executions/no None Some("refused") None"#.to_owned(),
        ]
    );
    assert_eq!(all[0].request, all[1].request);

    let read = async |path: &str| {
        let request = Request::builder().uri(path);
        let request = request.header("authorization", format!("Bearer {token}"));
        let mut answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
        let body = answer.body_mut().read(1 << 20).await.unwrap();
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()
    };
    place.log.seal_all().await.unwrap();
    let page = read("/v1/audit?target=store&limit=1").await;
    let entry = &page["items"][0];
    assert_eq!(
        (&entry["outcome"], &entry["is_sealed"]),
        (&json!("done"), &json!(true))
    );
    assert_eq!(entry["detail"], json!({"mode": "draining"}));
    let entry = &read("/v1/audit?target=store&after=2").await["items"][0];
    assert_eq!(entry["outcome"], json!(null));
    assert_eq!(read("/v1/audit/check").await["entries"], 4);
    place
        .sql("UPDATE {t} SET subject = 'lee' WHERE id = 1")
        .await;
    let broken = &read("/v1/audit/check").await["broken"];
    assert_eq!(broken, &json!(["seal 1: an entry was changed"]));
    place.done().await;
}
