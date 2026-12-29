use super::*;
use ranvier::End;

struct Office {
    client: Client<MemoryStore>,
    shop: Shop,
}

impl Office {
    /// With the order `o-1`.
    async fn orders(items: &[&str]) -> Self {
        let client = Client::new(MemoryStore::new());
        let shop = Shop::default();
        tokio::spawn(runner(&client, shop.clone()).run(std::future::pending()));
        let order = order(items.iter().map(ToString::to_string).collect());
        client.start(&fulfilment(), "o-1", &order).await.unwrap();
        Self { client, shop }
    }

    async fn answers(&self, role: &str, yes: bool) -> Result<(), SignalError> {
        let mut kim = Caller::new("kim");
        kim.roles = vec![role.into()];
        answer(&self.client, kim, "o-1", yes).await
    }

    /// How it ends, and what was done.
    async fn ends(self) -> (Result<String, String>, Vec<String>) {
        let end = match self.client.wait(&fulfilment(), "o-1").await.unwrap() {
            Outcome::Ended(End::Completed(parcels)) => Ok(parcels),
            Outcome::Ended(End::Failed { reason, .. }) => Err(reason),
            other => panic!("{other:?}"),
        };
        let done = self.shop.done.lock().unwrap().clone();
        (end, done)
    }
}

#[tokio::test(start_paused = true)]
async fn a_small_order_asks_nobody() {
    let office = Office::orders(&["chair", "lamp"]).await;
    let (end, done) = office.ends().await;
    assert_eq!(end.unwrap(), "2 parcels are on the way");
    assert_eq!(done.len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_large_order_waits_for_a_manager() {
    let office = Office::orders(&["chair", "lamp", "desk"]).await;
    let forbidden = office.answers("guest", true).await;
    assert_eq!(forbidden, Err(SignalError::Forbidden));
    tokio::time::sleep(DAY / 2).await;
    assert!(office.shop.done.lock().unwrap().is_empty());
    office.answers("manager", true).await.unwrap();
    // The first answer counts.
    let other = office.answers("manager", false).await;
    assert_eq!(other, Err(SignalError::AlreadyAnswered));
    assert_eq!(office.ends().await.0.unwrap(), "3 parcels are on the way");
}

#[tokio::test(start_paused = true)]
async fn without_a_yes_nothing_is_packed() {
    let office = Office::orders(&["desk", "desk"]).await;
    office.answers("manager", false).await.unwrap();
    let ends = office.ends().await;
    assert_eq!(ends, (Err("kim does not want it".into()), vec![]));

    let office = Office::orders(&["desk", "desk"]).await;
    let ends = office.ends().await;
    assert_eq!(ends, (Err("nobody answered within a day".into()), vec![]));
}

/// Each of the two undoes what it did itself.
#[tokio::test(start_paused = true)]
async fn what_nobody_carries_is_unpacked() {
    let office = Office::orders(&["chair", "piano"]).await;
    office.answers("manager", true).await.unwrap();
    let (end, mut done) = office.ends().await;
    assert_eq!(end.unwrap_err(), "hand-over: no carrier takes a piano");
    // Lanes have no order among each other.
    done[..2].sort();
    done[4..].sort();
    let expected = [
        "pack the chair",
        "pack the piano",
        "book a carrier",
        "call the carrier off",
        "unpack the chair",
        "unpack the piano",
    ];
    assert_eq!(done, expected);
}
