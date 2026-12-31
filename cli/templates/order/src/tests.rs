use super::shop::Shop;
use super::*;
use ranvier::{Acted, Action, Caller, Decision, ServiceError};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

struct Open {
    shop: Shop,
    client: Client<MemoryStore>,
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    served: JoinHandle<Result<(), ServiceError>>,
}

fn open() -> Open {
    let shop = Shop::open();
    let client = Client::new(MemoryStore::new());
    let anywhere = ([127, 0, 0, 1], 0).into();
    let (service, address) = service(&client, shop.clone(), anywhere).unwrap();
    let (stop, stopped) = oneshot::channel();
    let served = tokio::spawn(service.run(async { _ = stopped.await }));
    Open {
        shop,
        client,
        address,
        stop,
        served,
    }
}

impl Open {
    /// Orders it, and gives the status and the body of the answer.
    async fn order(&self, id: &str, item: &str, card: &str, email: &str) -> (u16, String) {
        let order =
            format!(r#"{{"id": "{id}", "item": "{item}", "card": "{card}", "email": "{email}"}}"#);
        let request = format!(
            "POST /orders HTTP/1.1\r\nhost: shop\r\ncontent-type: application/json\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n{order}",
            order.len()
        );
        let mut stream = TcpStream::connect(self.address).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        (head[9..12].parse().unwrap(), body.to_owned())
    }

    /// How much is in stock, paid, sent and mailed.
    fn books(&self) -> [usize; 4] {
        let books = self.shop.books();
        [&books.stock, &books.payments, &books.parcels, &books.mails].map(Vec::len)
    }

    async fn close(self) {
        self.stop.send(()).unwrap();
        self.served.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn an_order_is_sent_once() {
    let shop = open();
    for _ in 0..2 {
        let (status, body) = shop.order("o-1", "book", "1234", "kim@example.com").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body, r#"{"parcel":"parcel with a book","mailed":true}"#);
        assert_eq!(shop.books(), [2, 1, 1, 1]);
    }
    let (status, _) = shop.order("o-1", "pen", "1234", "kim@example.com").await;
    assert_eq!(status, 409);
    let (status, _) = shop.order("o 2", "pen", "1234", "kim@example.com").await;
    assert_eq!(status, 422);
    assert_eq!(shop.books(), [2, 1, 1, 1]);
    shop.close().await;
}

#[tokio::test]
async fn what_was_done_before_a_refusal_is_undone() {
    let shop = open();
    for (id, item, card, why) in [
        ("o-1", "violin", "1234", "there is no violin"),
        ("o-2", "book", "declined", "the card was declined"),
        ("o-3", "piano", "1234", "no carrier takes it"),
    ] {
        // Nothing can take back the thanks for the piano.
        let (status, body) = shop.order(id, item, card, "nobody").await;
        assert_eq!(status, 422);
        assert!(body.contains(why), "{body}");
        assert_eq!(shop.books(), [3, 0, 0, 0]);
    }
    shop.close().await;
}

#[tokio::test]
async fn an_order_does_without_a_mail_and_waits_for_a_busy_bank() {
    let shop = open();
    let (status, body) = shop.order("o-1", "book", "busy", "nobody").await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains(r#""mailed":false"#), "{body}");
    assert_eq!(shop.books(), [2, 1, 1, 0]);
    assert_eq!(shop.shop.books().asked, 2);
    shop.close().await;
}

#[tokio::test]
async fn two_people_decide_when_the_bank_does_not_answer() {
    let shop = open();
    let (status, _) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 503);
    assert_eq!(shop.books(), [2, 1, 0, 0]);

    // Kim asks the bank about the idempotency key of the payment. The bank has the
    // money, and Lee approves.
    let kim = shop.client.by(Caller::new("kim"));
    let explained = kim.explain("o-1").await.unwrap();
    assert_eq!(explained.summary.step.as_deref(), Some("charge"));
    let payment = explained.offers[0].idempotency_key.clone().unwrap();
    assert!(shop.shop.books().payments.contains(&payment));
    let paid = serde_json::json!({
        "order": {"item": "book", "card": "silent", "email": "kim@example.com"},
        "payment": payment,
    });
    let action = Action::Settle {
        step: "charge".into(),
        decision: Decision::Happened(paid),
    };
    let revision = explained.summary.revision;
    let acted = kim.act("o-1", revision, action, "the bank has it").await;
    let Ok(Acted::Proposed { revision, .. }) = acted else {
        panic!("{acted:?}");
    };
    let lee = shop.client.by(Caller::new("lee"));
    let acted = lee.act("o-1", revision, Action::Approve, "").await;
    assert!(matches!(acted, Ok(Acted::Applied { .. })), "{acted:?}");

    // A client that sends the request again gets the result.
    let (status, body) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(shop.books(), [2, 1, 1, 1]);
    shop.close().await;
}
