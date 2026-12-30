//! How many requests somebody can make.

use super::*;
use std::net::IpAddr;
use tokio::time::advance;

const SECOND: Duration = Duration::from_secs(1);

async fn ask_as(endpoint: &Endpoint, path: &str, who: &str) -> (u16, Option<u64>) {
    let mut request = http::Request::get(path).header("x-user", who);
    if let Ok(address) = who.parse::<IpAddr>() {
        request = request.extension(ClientIp(address));
    }
    let answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
    let wait = answer.headers().get("retry-after");
    let wait = wait.map(|it| it.to_str().unwrap().parse().unwrap());
    (answer.status().as_u16(), wait)
}

fn by_name(count: u32, time: Duration) -> RateLimit<User> {
    RateLimit::by(|User(name): &User| name.clone(), count, time)
}

#[tokio::test(start_paused = true)]
async fn htt_045_so_many_and_no_more() {
    let inner = Routes::new()
        .get("/a", hello)
        .get("/b", hello)
        .policy(by_name(3, 6 * SECOND));
    let endpoint = inner.get("/free", hello).with_state(Arc::default());
    // Both routes count together, and each user alone.
    for path in ["/a", "/b", "/a"] {
        assert_eq!(ask_as(&endpoint, path, "ann").await, (200, None));
    }
    for _ in 0..5 {
        assert_eq!(ask_as(&endpoint, "/b", "ann").await, (429, Some(2)));
    }
    assert_eq!(ask_as(&endpoint, "/b", "bob").await, (200, None));
    // One comes back every two seconds, whatever was refused.
    advance(SECOND / 2).await;
    assert_eq!(ask_as(&endpoint, "/a", "ann").await, (429, Some(2)));
    advance(SECOND).await;
    assert_eq!(ask_as(&endpoint, "/a", "ann").await, (429, Some(1)));
    advance(SECOND / 2).await;
    assert_eq!(ask_as(&endpoint, "/a", "ann").await, (200, None));
    assert_eq!(ask_as(&endpoint, "/a", "ann").await, (429, Some(2)));
    // Never more than there were at first.
    advance(MINUTE).await;
    for expected in [200, 200, 200, 429] {
        assert_eq!(ask_as(&endpoint, "/a", "ann").await.0, expected);
    }
    // Whoever has asked has to be known first.
    let nobody = http::Request::get("/a").body(Body::empty()).unwrap();
    assert_eq!(endpoint.ask(nobody).await.status(), 401);
}

#[tokio::test(start_paused = true)]
async fn htt_045_an_address() {
    let routes = Routes::new().get("/", hello);
    let endpoint = Endpoint::from(routes.policy(RateLimit::by_address(1, MINUTE)));
    for (address, status) in [
        ("10.0.0.1", 200),
        ("10.0.0.1", 429),
        ("10.0.0.2", 200),
        ("2001:db8:1:2:3:4:5:6", 200),
        // They all belong to the same one.
        ("2001:db8:1:2:ffff::1", 429),
        ("2001:db8:1:3:3:4:5:6", 200),
    ] {
        assert_eq!(ask_as(&endpoint, "/", address).await.0, status, "{address}");
    }

    let routes = Routes::new().get("/", hello);
    let all = Endpoint::from(routes.policy(RateLimit::of_all(2, MINUTE)));
    for (address, status) in [("10.0.0.1", 200), ("10.0.0.2", 200), ("10.0.0.3", 429)] {
        assert_eq!(ask_as(&all, "/", address).await.0, status, "{address}");
    }
}

#[test]
fn htt_045_the_contract_says_it() {
    let routes = Routes::new().get("/", hello).policy(by_name(3, MINUTE));
    let contract = &routes.contracts()[0];
    let of = |status| {
        let status = http::StatusCode::from_u16(status).ok();
        contract.answers.iter().find(|it| it.status == status)
    };
    assert!(of(401).is_some());
    let refusal = of(429).unwrap();
    assert_eq!(refusal.contents[0].media_type, "application/problem+json");
    assert_eq!(refusal.headers[0].name, "retry-after");
    assert!(refusal.headers[0].required);
    for (count, time) in [
        (0, MINUTE),
        (1, Duration::ZERO),
        (3, Duration::from_nanos(2)),
    ] {
        let said = panics(|| by_name(count, time));
        assert_eq!(said, format!("{count} requests in {time:?} are no limit"));
    }
}

/// However many there are: those are forgotten first who have most of their requests again.
#[tokio::test(start_paused = true)]
async fn htt_045_not_everybody_is_remembered() {
    let limit = by_name(2, MINUTE);
    let begun = tokio::time::Instant::now();
    let most = 1 << 18;
    for who in 0..most {
        assert_eq!(limit.take(who, begun + Duration::from_micros(who)), None);
    }
    let now = begun + SECOND;
    assert_eq!(limit.take(most, now), None);
    let half = most as usize / 2;
    assert!((half..=half + 1).contains(&limit.known()));
    // The first one has two again, and the last one has one left.
    let left = |who| (0..3).filter(|_| limit.take(who, now).is_none()).count();
    assert_eq!((left(0), left(most - 1)), (2, 1));
    // Everybody has theirs again after a while, and nobody is kept for that.
    let limit = by_name(2, MINUTE);
    for who in 0..=most {
        let now = if who < most { begun } else { begun + MINUTE };
        assert_eq!(limit.take(who, now), None);
    }
    assert_eq!(limit.known(), 1);
    // If the others are only half as many, all of them stay.
    let half = most / 2;
    let limit = by_name(2, MINUTE);
    for who in 0..=most {
        let now = if who < half { begun } else { begun + MINUTE };
        assert_eq!(limit.take(who, now), None);
    }
    assert_eq!(limit.known() as u64, half + 1);
    // They have all come at once, and there is no half that is next.
    let limit = by_name(2, MINUTE);
    for who in 0..=most {
        assert_eq!(limit.take(who, begun), None);
    }
    assert_eq!(limit.known(), 1);
}
