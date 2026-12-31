use super::*;
use ranvier::{End, Mode, StartError};

async fn runs(client: &Client<MemoryStore>, office: &Office) -> Handle<MemoryStore, Office> {
    let runner = Runner::new(client, office.clone(), flows());
    let handle = runner.handle();
    tokio::spawn(runner.run(std::future::pending()));
    handle
}

fn done(office: &Office) -> Vec<String> {
    office.done.lock().unwrap().clone()
}

#[tokio::test(start_paused = true)]
async fn a_trip_of_yesterday_goes_on() {
    let (client, office) = (Client::new(MemoryStore::new()), Office::default());
    yesterday(&client, &office).await.unwrap();
    assert!(client.check(&flows()).await.unwrap().unfit.is_empty());
    runs(&client, &office).await;
    client.signal("t-1", &PAID, &120).await.unwrap();
    let ticket = "a ticket for the room 7 without insurance".to_owned();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(ticket)));
    assert_eq!(done(&office).len(), 2);
}

/// The undo of version 2 gets the booking of version 1.
#[tokio::test(start_paused = true)]
async fn a_trip_of_yesterday_that_nobody_pays() {
    let (client, office) = (Client::new(MemoryStore::new()), Office::default());
    yesterday(&client, &office).await.unwrap();
    runs(&client, &office).await;
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Failed { .. })));
    let expected = [
        "book a room in Lisbon",
        "send a fax about the room 7",
        "cancel the room 7",
    ];
    assert_eq!(done(&office), expected);
}

/// Without the upgrade it would wait for version 1.
#[tokio::test(start_paused = true)]
async fn a_check_finds_what_was_forgotten() {
    let client = Client::new(open().await.unwrap());
    let flow = Flow::<Office, String, _, _, _>::new("trip").version("2");
    let forgotten = Flows::new().with(flow.step("reserve", reserve).build());
    let misfits = client.check(&forgotten).await.unwrap();
    let why = "there is no upgrade from its version \"1\"";
    assert_eq!(misfits.unfit[0].to_string(), format!("trip t-1: {why}"));
}

#[tokio::test(start_paused = true)]
async fn while_it_runs() {
    let (client, office) = (Client::new(MemoryStore::new()), Office::default());
    let handle = runs(&client, &office).await;
    let rome = "Rome".to_owned();
    client.start(&trip(3), "t-1", &rome).await.unwrap();
    be_patient(&handle).await.unwrap();
    client.signal("t-1", &PAID, &120).await.unwrap();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Completed(_))));
}

#[tokio::test(start_paused = true)]
async fn a_store_that_takes_nothing_new() {
    let (client, office) = (Client::new(MemoryStore::new()), Office::default());
    runs(&client, &office).await;
    let rome = "Rome".to_owned();
    client.start(&trip(3), "t-1", &rome).await.unwrap();

    let why = "moving to another database";
    client.set_mode(Mode::Draining, why).await.unwrap();
    let refused = client.start(&trip(3), "t-2", &rome).await;
    assert_eq!(refused, Err(StartError::NotAccepting));

    // The trip that is already there runs to its end.
    client.signal("t-1", &PAID, &120).await.unwrap();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Completed(_))));
}
