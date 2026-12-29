use super::{Books, Trip, World, order, runner, trip};
use ranvier::testing::{Crashes, to_the_end};
use ranvier::{Client, Decision, End, MemoryStore, Offer};
use std::time::Duration;

const THREE_DAYS: Duration = Duration::from_secs(3 * 24 * 60 * 60);

/// What a person does who has to decide: they look for the key where the step
/// has left it, and say what is there.
fn look(books: &Books, card: &str, offer: &Offer) -> Decision {
    let key = offer.idempotency_key.clone().expect("the step has begun");
    let (has_happened, seat) = match offer.step.as_deref() {
        Some("reserve") => (books.seats.contains(&key), key),
        Some("remind") => (books.reminders.contains(&key), books.seats[0].clone()),
        other => panic!("nobody has to look at {other:?}"),
    };
    match has_happened {
        true => Decision::Happened(serde_json::json!({"card": card, "seat": seat})),
        false => Decision::RunAgain,
    }
}

#[tokio::test]
async fn a_trip_is_booked_once_wherever_the_process_dies() {
    for mut crash in Crashes::new() {
        let world = World::default();
        let client = Client::new(MemoryStore::new());
        let end = crash
            .run(
                &client,
                |client| runner(client, &world, THREE_DAYS),
                async {
                    let trip = trip(THREE_DAYS);
                    client.start(&trip, "t-1", &order("visa")).await.unwrap();
                    let look = |offer: &Offer| look(&world.books(), "visa", offer);
                    to_the_end(&client, &trip, "t-1", look).await.unwrap()
                },
            )
            .await;
        let books = world.books();
        let seat = books.seats.first().cloned();
        let card = "visa".to_owned();
        assert_eq!(end, End::Completed(Trip { card, seat }));
        let counts = [&books.seats, &books.payments, &books.reminders].map(Vec::len);
        assert_eq!(counts, [1, 1, 1]);
    }
}

#[tokio::test]
async fn a_stolen_card_costs_no_seat() {
    for mut crash in Crashes::new() {
        let world = World::default();
        let client = Client::new(MemoryStore::new());
        let runner = |client: &Client<_>| runner(client, &world, THREE_DAYS);
        let scenario = async {
            let trip = trip(THREE_DAYS);
            client.start(&trip, "t-1", &order("stolen")).await.unwrap();
            let look = |offer: &Offer| look(&world.books(), "stolen", offer);
            to_the_end(&client, &trip, "t-1", look).await.unwrap()
        };
        let end = crash.run(&client, runner, scenario).await;
        assert!(matches!(end, End::Failed { .. }), "{end:?}");
        assert!(world.books().seats.is_empty());
    }
}
