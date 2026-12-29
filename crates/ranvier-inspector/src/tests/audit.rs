//! What is written down of what people do, and the metrics.

use super::*;
use std::error::Error;
use std::sync::Mutex;

/// Writes so many entries, and then none.
struct Book {
    entries: Mutex<Vec<Asked>>,
    room: Mutex<u32>,
}

struct To(Arc<Book>);

impl Auditor for To {
    async fn record(&self, asked: &Asked) -> Result<(), Box<dyn Error + Send + Sync>> {
        let mut room = self.0.room.lock().unwrap();
        *room = room.checked_sub(1).ok_or("the book is full")?;
        drop(room);
        self.0.entries.lock().unwrap().push(asked.clone());
        Ok(())
    }

    async fn find(
        &self,
        look: &Look,
    ) -> Result<Option<Vec<Written>>, Box<dyn Error + Send + Sync>> {
        if look.what.as_deref() == Some("fail") {
            return Err("the secret of the database".into());
        }
        let before = look.before.unwrap_or(4);
        let all = (1..before).rev().take(look.limit as usize);
        let written = |id| Written {
            id,
            at: 1_000_000 * id,
            what: format!("{:?}", look.target),
            subject: "kim".to_owned(),
            tenant: look.tenant.clone(),
            detail: json!({"n": id}),
            ..Written::default()
        };
        Ok(Some(all.map(written).collect()))
    }

    async fn check(&self) -> Result<Option<Proof>, Box<dyn Error + Send + Sync>> {
        Ok(Some(Proof {
            entries: 3,
            broken: vec!["seal 1".to_owned()],
            open_since: Some(1_000_000),
            ..Proof::default()
        }))
    }
}

async fn desk(room: u32) -> (Desk, Arc<Book>) {
    let book = Arc::new(Book {
        entries: Mutex::default(),
        room: room.into(),
    });
    let to = To(book.clone());
    (Desk::with(|inspector| inspector.audited(to)).await, book)
}

impl Book {
    fn taken(&self) -> Vec<Asked> {
        std::mem::take(&mut self.entries.lock().unwrap())
    }
}

#[tokio::test(start_paused = true)]
async fn ins_017_who_wanted_what_and_what_came_of_it() {
    let (desk, book) = desk(100).await;
    desk.get(KIM, "/v1/executions/r-1").await;
    assert!(book.taken().is_empty(), "it changes nothing");

    let happened = json!({"kind": "happened", "step": "pay", "value": "p-7"});
    assert_eq!(desk.act(KIM, "r-1", happened).await.0, 200);
    let [before, after] = &book.taken()[..] else {
        panic!("there are two");
    };
    assert_eq!(before.request, after.request);
    assert_eq!((before.status, after.status), (None, Some(200)));
    // Another person has to approve it, and the entry is about something of `red`.
    assert_eq!((before.is_proposed, after.is_proposed), (false, true));
    assert_eq!(before.tenant.as_deref(), Some("red"));
    assert_eq!(before.by.subject, "kim");
    assert_eq!((&*before.what, &*before.target), ("act", "executions/r-1"));
    let action = json!({"kind": "happened", "step": "pay"});
    assert_eq!(before.detail["action"], action, "not the value");
    assert!(before.detail["revision"].is_u64());

    // Also of those who may not, and of what makes no sense.
    let mode = json!({"mode": "stopped", "reason": "the audit"});
    let path = "/v1/store/mode";
    assert_eq!(desk.ask(ANN, Method::PUT, path, mode).await.0, 403);
    assert_eq!(
        desk.ask(KIM, Method::PUT, path, json!({"modus": "s"}))
            .await
            .0,
        400
    );
    assert_eq!(
        desk.post(BOT, "/v1/executions/r-1/cancel", Value::Null)
            .await
            .0,
        403
    );
    let taken = book.taken();
    let said: Vec<_> = taken
        .iter()
        .map(|it| (&*it.by.subject, it.status))
        .collect();
    let expected = [
        ("ann", None),
        ("ann", Some(403)),
        ("kim", None),
        ("kim", Some(400)),
        ("bot", None),
        ("bot", Some(403)),
    ];
    assert_eq!(said, expected);
    assert_eq!(taken[0].reason.as_deref(), Some("the audit"));
    assert_eq!(taken[0].detail, json!({"mode": "stopped"}));
    assert_ne!(taken[0].request, taken[2].request);
    // Nobody is named who has not come with a credential.
    let nobody = "a-token-that-is-long-enough-but-nobody-has-it";
    assert_eq!(
        desk.post(nobody, "/v1/executions/r-1/cancel", Value::Null)
            .await
            .0,
        401
    );
    assert!(book.taken().is_empty());
}

/// What a credential may not do for others is worth to be known.
#[tokio::test(start_paused = true)]
async fn ins_017_who_may_not_act_for_somebody_is_named() {
    let (desk, book) = desk(100).await;
    let cancel = async |token: &str, tenant: &str| {
        let headers = [
            ("authorization", format!("Bearer {token}")),
            ("ranvier-for", "pat".to_owned()),
            ("ranvier-for-tenant", tenant.to_owned()),
            ("ranvier-for-roles", "operator".to_owned()),
        ];
        let path = "/v1/executions/r-2/cancel";
        let answer = ask(&desk.endpoint, Method::POST, path, &headers, Value::Null).await;
        let taken = book.taken();
        let said = taken.iter().map(|it| (it.by.subject.clone(), it.status));
        (answer.status().as_u16(), said.collect::<Vec<_>>())
    };
    let twice = |who: &str, status| vec![(who.to_owned(), None), (who.to_owned(), Some(status))];
    assert_eq!(cancel(WEB, "blue").await, (403, twice("web", 403)));
    assert_eq!(cancel(KIM, "blue").await, (403, twice("kim", 403)));
    assert_eq!(cancel(WEB, "%FF").await, (400, twice("web", 400)));
    // One of `red` finds nothing of `blue`.
    assert_eq!(cancel(WEB, "red").await, (404, twice("pat", 404)));
}

#[tokio::test(start_paused = true)]
async fn ins_017_what_cannot_be_written_down_is_not_done() {
    let (desk, _) = desk(0).await;
    let (status, _) = desk
        .post(KIM, "/v1/executions/r-1/cancel", Value::Null)
        .await;
    assert_eq!(status, 503);
    let history = desk.get(KIM, "/v1/executions/r-1/history").await;
    assert!(!history.to_string().contains("cancel"));
    // It is done already if only the end cannot be.
    let (desk, _) = self::desk(1).await;
    let (status, _) = desk
        .post(KIM, "/v1/executions/r-1/cancel", Value::Null)
        .await;
    assert_eq!(status, 204);
}

#[tokio::test(start_paused = true)]
async fn ins_018_the_metrics_are_for_who_sees_all() {
    let desk = Desk::with(|inspector| inspector.metrics(|| "held 2\n".to_owned())).await;
    let asks = async |headers: &[(&str, String)]| {
        ask(
            &desk.endpoint,
            Method::GET,
            "/metrics",
            headers,
            Value::Null,
        )
        .await
    };
    assert_eq!(asks(&[]).await.status(), 401);
    let red = [("authorization", format!("Bearer {RED}"))];
    assert_eq!(asks(&red).await.status(), 403);
    let ann = [("authorization", format!("Bearer {ANN}"))];
    let mut answer = asks(&ann).await;
    let kind = &answer.headers()["content-type"];
    assert_eq!(kind, "text/plain; version=0.0.4; charset=utf-8");
    let body = answer.body_mut().read(100).await.unwrap();
    assert_eq!(body, "held 2\n");
    let without = Desk::new().await;
    let (status, _) = without.ask(ANN, Method::GET, "/metrics", Value::Null).await;
    assert_eq!(status, 404);
}

#[tokio::test(start_paused = true)]
async fn ins_019_operators_look_at_the_log() {
    let (desk, _) = desk(0).await;
    let page = desk.get(KIM, "/v1/audit?target=store&limit=2").await;
    let first = &page["items"][0];
    assert_eq!((&first["id"], &page["next"]), (&json!(3), &json!("2")));
    assert_eq!(first["at"], "1970-01-01T00:00:03Z");
    assert_eq!(
        (&first["what"], &first["detail"]),
        (&json!("Some(\"store\")"), &json!({"n": 3}))
    );
    assert_eq!(first["by"]["subject"], "kim");
    let page = desk
        .get(KIM, "/v1/audit?target=store&limit=2&after=2")
        .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["next"], Value::Null);
    // Of a tenant only its own.
    let own = desk.get(RED, "/v1/audit").await;
    assert_eq!(own["items"][0]["tenant"], "red");
    let other = desk.get(RED, "/v1/audit?tenant=blue").await;
    assert_eq!(other["items"], json!([]));
    let blue = desk.get(KIM, "/v1/audit?tenant=blue").await;
    assert_eq!(blue["items"][0]["tenant"], "blue");

    let proof = desk.get(KIM, "/v1/audit/check").await;
    let expected = json!({"entries": 3, "archived_to": null, "open": 0, "open_since": "1970-01-01T00:00:01Z",
        "broken": ["seal 1"]});
    assert_eq!(proof, expected);
    let status = async |token: &str, path: &str| {
        let (status, body) = desk.ask(token, Method::GET, path, Value::Null).await;
        assert!(!body.to_string().contains("secret"));
        status
    };
    assert_eq!(status(ANN, "/v1/audit").await, 403);
    assert_eq!(status(ANN, "/v1/audit/check").await, 403);
    assert_eq!(status(RED, "/v1/audit/check").await, 403);
    assert_eq!(status(KIM, "/v1/audit?after=x").await, 400);
    assert_eq!(status(KIM, "/v1/audit?what=fail").await, 503);
    let desk = Desk::new().await;
    for path in ["/v1/audit", "/v1/audit/check"] {
        let (status, _) = desk.ask(KIM, Method::GET, path, Value::Null).await;
        assert_eq!(status, 404);
    }
}
