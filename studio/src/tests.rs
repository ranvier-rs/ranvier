use super::*;
use crate::login::{Tried, network};
use ranvier::{Caller, Client, Cx, Failure, Flow, Flows, MemoryStore, Runner, Workflow};
use ranvier_http::http::header::RETRY_AFTER;
use ranvier_http::http::{HeaderMap, Method, Uri};
use ranvier_inspector::{Credentials, Inspector};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::pending;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::OnceLock;
use tokio::time::Instant;
use tower_sessions::cookie::time::OffsetDateTime;
use tower_sessions::session::{Id, Record};
use tower_sessions::{Session, SessionStore};

const TOKEN: &str = "the-token-of-studio-which-is-long-enough";
const PASSWORD: &str = "correct horse battery staple";
const HERE: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 0);

async fn pay(_: Cx<()>, _: u32) -> Result<String, Failure> {
    Err(Failure::unknown("the bank did not answer"))
}

fn refund() -> Workflow<(), u32, String> {
    Flow::new("refund").step("pay", pay).build()
}

/// Serves it at a port of its own until the test is over.
fn serve(endpoint: impl Into<Endpoint>) -> SocketAddr {
    let server = Server::bind(HERE, endpoint).unwrap();
    let address = server.address();
    tokio::spawn(server.run(pending()));
    address
}

/// `r-1` of the tenant `red` waits for a person.
async fn service(may_approve: bool) -> (Client<MemoryStore>, SocketAddr) {
    let client = Client::new(MemoryStore::new()).across_tenants();
    let mut shop = Caller::new("shop");
    shop.tenant = Some("red".to_owned());
    let shop = client.by(shop);
    shop.start(&refund(), "r-1", &30).await.unwrap();
    let runner = Runner::new(&client, (), Flows::new().with(refund()));
    let credentials = json!([{
        "token": TOKEN, "subject": "studio", "all_tenants": true,
        "acts_for": {"all_tenants": true, "roles": ["operator"], "approvals": may_approve}
    }]);
    let credentials = Credentials::read(&credentials.to_string()).unwrap();
    let inspector = Inspector::new(&client, credentials);
    tokio::spawn(runner.run(pending()));
    client.wait(&refund(), "r-1").await.unwrap();
    (client, serve(inspector))
}

fn hashed() -> &'static str {
    static HASHED: OnceLock<String> = OnceLock::new();
    HASHED.get_or_init(|| login::hash(PASSWORD).unwrap())
}

fn operators() -> Value {
    json!([
        {"name": "김, kim", "password": hashed(), "roles": ["operator", "boss"], "all_tenants": true},
        {"name": "lee", "password": hashed(), "roles": ["operator"], "tenant": "red"},
        {"name": "ann", "password": hashed(), "tenant": "blue"},
    ])
}

/// A folder with the files that Studio reads.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let name = format!("ranvier-studio-{}", Id::default());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("token"), format!("{TOKEN}\n")).unwrap();
        std::fs::write(folder.join("index.html"), "the page").unwrap();
        Self(folder)
    }

    fn read(&self, settings: &Value) -> Result<Settings, String> {
        let file = self.0.join("studio.json");
        std::fs::write(&file, settings.to_string()).unwrap();
        Settings::read(&file)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A browser that somebody uses Studio with.
struct Browser {
    http: reqwest::Client,
    studio: SocketAddr,
    cookie: Option<String>,
    _folder: Arc<Folder>,
}

struct Said {
    status: u16,
    headers: HashMap<String, String>,
    text: String,
}

impl Said {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap()
    }
}

impl Browser {
    /// Studio for these services, by their names.
    fn new(services: &[(&str, SocketAddr)]) -> Self {
        let folder = Folder::new();
        let services = services.iter().map(|(name, address)| {
            json!({"name": name, "url": format!("http://{address}"), "token_file": "token"})
        });
        let services: Vec<_> = services.collect();
        let settings = json!({"services": services, "operators": operators()});
        Self::with(folder, &settings)
    }

    fn with(folder: Folder, settings: &Value) -> Self {
        let mut settings = folder.read(settings).unwrap();
        let studio = Arc::new(Studio::new(&mut settings).unwrap());
        Self {
            http: reqwest::Client::new(),
            studio: serve(routes(studio, &folder.0, true)),
            cookie: None,
            _folder: Arc::new(folder),
        }
    }

    async fn of(services: &[(&str, SocketAddr)], name: &str) -> Self {
        let mut browser = Self::new(services);
        assert_eq!(browser.log_in(name, PASSWORD).await.status, 200);
        browser
    }

    async fn send(&self, method: Method, path: &str, more: &[(&str, &str)], body: &Value) -> Said {
        let url = format!("http://{}{path}", self.studio);
        let mut request = self.http.request(method, url);
        for (name, value) in more {
            request = request.header(*name, *value);
        }
        if let Some(cookie) = &self.cookie {
            request = request.header("cookie", cookie);
        }
        if !body.is_null() {
            request = request.json(body);
        }
        let answer = request.send().await.unwrap();
        let mut headers = HashMap::<String, String>::new();
        for (name, value) in answer.headers() {
            // One that is there twice has a line for each.
            let all = headers.entry(name.to_string()).or_default();
            *all += value.to_str().unwrap();
            all.push('\n');
        }
        for all in headers.values_mut() {
            all.pop();
        }
        Said {
            status: answer.status().as_u16(),
            headers,
            text: answer.text().await.unwrap(),
        }
    }

    async fn get(&self, path: &str) -> Said {
        self.send(Method::GET, path, &[], &Value::Null).await
    }

    async fn post(&self, path: &str, body: Value) -> Said {
        self.send(Method::POST, path, &[], &body).await
    }

    async fn log_in(&mut self, name: &str, password: &str) -> Said {
        let body = json!({"name": name, "password": password});
        let said = self.post("/api/session", body).await;
        if let Some(cookie) = said.headers.get("set-cookie") {
            self.cookie = cookie.split(';').next().map(ToOwned::to_owned);
        }
        said
    }
}

#[path = "../examples/service/provider.rs"]
mod provider;

const STUDIO: &str = "https://studio.example.com/";

/// Studio with a provider that knows Sam, and an application that Sam may look after.
struct Elsewhere {
    browser: Browser,
    provider: Arc<provider::Provider>,
    settings: Value,
}

impl Elsewhere {
    async fn new() -> Self {
        let sam =
            json!({"email": "sam@example.com", "email_verified": true, "groups": ["all", "shop"]});
        let provider = provider::Provider::new(STUDIO, &[("sam", sam)]).unwrap();
        let address = serve(provider::routes(provider.clone()));
        let issuer = format!("http://{address}/");
        provider.issuer.set(issuer.clone()).unwrap();
        let shop = format!("http://{}", service(false).await.1);
        let settings = json!({
            "services": [{"name": "shop", "url": shop, "token_file": "token"}],
            "provider": {
                "title": "Example Corp", "issuer": issuer, "studio_url": STUDIO,
                "client_id": provider::CLIENT, "client_secret_file": "secret",
                "scopes": ["groups"], "name_claim": "email",
                "people": [
                    {"claim": "groups", "value": "boss", "all_tenants": true},
                    {"claim": "groups", "value": "shop", "roles": ["operator"], "tenant": "red"},
                    {"claim": "sub", "value": "sam", "all_tenants": true},
                ],
            },
        });
        Self::of(provider, settings)
    }

    fn of(provider: Arc<provider::Provider>, settings: Value) -> Self {
        let folder = Folder::new();
        std::fs::write(folder.0.join("secret"), provider::SECRET).unwrap();
        *provider.twist.lock().unwrap() = Value::Null;
        Self {
            browser: Browser::with(folder, &settings),
            provider,
            settings,
        }
    }

    /// Another Studio with the same provider.
    fn again(&self, settings: &Value) -> Self {
        Self::of(self.provider.clone(), settings.clone())
    }

    /// The question for the provider, and the cookie for coming back.
    async fn begin(&self) -> (HashMap<String, String>, String) {
        let said = self.browser.post("/api/logins", Value::Null).await;
        assert_eq!(said.status, 200, "{}", said.text);
        let url: reqwest::Url = said.json()["url"].as_str().unwrap().parse().unwrap();
        assert_eq!(url.path(), "/authorize");
        let cookie = &said.headers["set-cookie"];
        for part in [
            "HttpOnly",
            "SameSite=Strict",
            "Secure",
            "Path=/",
            "Max-Age=600",
        ] {
            assert!(cookie.contains(part), "{part}: {cookie}");
        }
        assert!(
            cookie.starts_with("__Host-ranvier-studio-login="),
            "{cookie}"
        );
        let cookie = cookie.split(';').next().unwrap().to_owned();
        (url.query_pairs().into_owned().collect(), cookie)
    }

    /// Sam says at the provider who they are: the code and the state.
    fn admit(&self, asked: HashMap<String, String>) -> Value {
        let back: reqwest::Url = self.provider.admit(asked, "sam").parse().unwrap();
        assert!(back.as_str().starts_with(STUDIO), "{back}");
        let back: HashMap<_, _> = back.query_pairs().into_owned().collect();
        json!(back)
    }

    async fn finish(&self, cookie: &str, back: &Value) -> Said {
        let cookie = [("cookie", cookie)];
        let path = "/api/logins/answer";
        self.browser.send(Method::POST, path, &cookie, back).await
    }

    /// All of it, while the provider says this other than it should.
    async fn log_in(&self, twist: Value) -> Said {
        let (asked, cookie) = self.begin().await;
        let back = self.admit(asked);
        *self.provider.twist.lock().unwrap() = twist;
        self.finish(&cookie, &back).await
    }
}

#[tokio::test]
async fn stu_011_with_the_provider() {
    let mut there = Elsewhere::new().await;
    let ways = there.browser.get("/api/logins").await.json();
    let provider = json!({"title": "Example Corp", "studio_url": STUDIO});
    assert_eq!(ways, json!({"passwords": false, "provider": provider}));

    let (asked, cookie) = there.begin().await;
    for (name, value) in [
        ("response_type", "code"),
        ("client_id", "studio"),
        ("redirect_uri", STUDIO),
        ("scope", "openid profile email groups"),
        ("code_challenge_method", "S256"),
    ] {
        assert_eq!(asked[name], value);
    }
    // Whoever sees the address of the provider's page cannot finish it.
    let secret = cookie.split('=').nth(1).unwrap();
    assert!(secret.len() >= 43 && !asked.values().any(|it| it.contains(secret)));
    assert_ne!(asked["state"], asked["nonce"]);
    assert_eq!(there.browser.get("/api/session").await.status, 401);

    let back = there.admit(asked);
    let said = there.finish(&cookie, &back).await;
    let sam = json!({"name": "sam@example.com", "roles": ["operator"], "tenant": "red"});
    assert_eq!((said.status, said.json()), (200, sam.clone()));
    let mut cookies = said.headers["set-cookie"].lines();
    let gone = cookies.next().unwrap();
    assert!(
        gone.contains("-login=;") && gone.contains("Max-Age=0"),
        "{gone}"
    );
    let session = cookies.next().unwrap();
    assert!(session.starts_with("__Host-ranvier-studio="), "{session}");
    there.browser.cookie = session.split(';').next().map(ToOwned::to_owned);
    assert_eq!(there.browser.get("/api/session").await.json(), sam);
    let services = there.browser.get("/api/services").await.json();
    let you = &services["items"][0]["you"];
    assert_eq!(
        (&you["subject"], &you["tenant"]),
        (&sam["name"], &sam["tenant"])
    );

    // Nobody gets in with the same code again.
    assert_eq!(there.finish(&cookie, &back).await.status, 502);
    let settings = there.browser.log_in("sam@example.com", PASSWORD).await;
    assert_eq!(settings.status, 401);

    // One that wants the secret in the form.
    let there = Elsewhere::new().await;
    let post = json!({"token_endpoint_auth_methods_supported": ["client_secret_post"]});
    *there.provider.twist.lock().unwrap() = json!({"about": post});
    let said = there.log_in(json!({"about": post})).await;
    assert_eq!(said.status, 200, "{}", said.text);
}

/// The cookie and the state of a login that was begun then.
fn login_begun(at: i64) -> (String, String) {
    let way = crate::provider::Way::begun(at);
    (
        format!("__Host-ranvier-studio-login={}", way.0),
        way.state(),
    )
}

#[tokio::test]
async fn stu_012_only_what_this_browser_has_begun() {
    let there = Elsewhere::new().await;
    let (asked, cookie) = there.begin().await;
    // It is not asked each time where its pages are.
    *there.provider.twist.lock().unwrap() = json!({"about": {"issuer": "http://other"}});
    let (next, other) = there.begin().await;
    for name in ["state", "nonce", "code_challenge"] {
        assert_ne!(asked[name], next[name], "{name}");
    }
    let back = there.admit(asked);
    // Somebody else's code, which a link has brought here.
    for cookie in ["", "__Host-ranvier-studio-login=", &other] {
        let said = there.finish(cookie, &back).await;
        assert_eq!(said.status, 400, "{cookie}: {}", said.text);
        assert!(!said.headers.contains_key("set-cookie"));
    }
    // Somebody has kept the cookie for longer than a browser does.
    for (ago, expected) in [(601, 400), (590, 502)] {
        let way = login_begun(now() - ago);
        let old = json!({"code": back["code"], "state": way.1});
        assert_eq!(there.finish(&way.0, &old).await.status, expected);
    }
    let mut wrong = back.clone();
    wrong["state"] = json!("x");
    assert_eq!(there.finish(&cookie, &wrong).await.status, 400);
    // Whoever has only the code of somebody else, with a login of their own.
    let (asked, mine) = there.begin().await;
    let mixed = json!({"code": back["code"], "state": asked["state"]});
    assert_eq!(there.finish(&mine, &mixed).await.status, 502);

    let password = Browser::new(&[("shop", service(false).await.1)]);
    let ways = password.get("/api/logins").await.json();
    assert_eq!(ways, json!({"passwords": true, "provider": null}));
    assert_eq!(password.post("/api/logins", Value::Null).await.status, 404);
    assert_eq!(password.post("/api/logins/answer", back).await.status, 404);
    let cross = [("sec-fetch-site", "cross-site")];
    let said = there
        .browser
        .send(Method::POST, "/api/logins", &cross, &Value::Null);
    assert_eq!(said.await.status, 403);
    for _ in 0..100 {
        if there.browser.post("/api/logins", Value::Null).await.status == 429 {
            return;
        }
    }
    panic!("somebody can ask the provider as often as they like");
}

#[tokio::test]
async fn stu_013_whom_the_provider_and_the_file_let_in() {
    let there = Elsewhere::new().await;
    for (claims, expected) in [
        (json!({}), 200),
        (json!({"groups": "shop"}), 200),
        (json!({"azp": "studio", "aud": ["studio", "other"]}), 200),
        (json!({"email_verified": "true"}), 200),
        // Sam is somebody else's, or nobody's.
        (json!({"nonce": "x"}), 502),
        (json!({"nonce": null}), 502),
        (json!({"azp": "other", "aud": ["studio", "other"]}), 502),
        (json!({"aud": "other"}), 502),
        (json!({"iss": "http://other"}), 502),
        (json!({"exp": 1}), 502),
        (json!({"email": null}), 403),
        (json!({"email": ""}), 403),
        (json!({"email": "x".repeat(257)}), 403),
        (json!({"email": "ranvier:runner"}), 403),
        (json!({"email_verified": false}), 403),
        (json!({"email_verified": "false"}), 403),
        // It has not said it.
        (json!({"email_verified": null}), 403),
        (json!({"groups": ["all"], "sub": "pat"}), 403),
        (json!({"groups": null, "sub": "pat"}), 403),
    ] {
        let said = there.log_in(json!({"claims": claims})).await;
        assert_eq!(said.status, expected, "{claims}: {}", said.text);
        assert_eq!(expected == 200, said.headers.contains_key("set-cookie"));
        assert!(
            !said.text.contains("example.com") || expected == 200,
            "{}",
            said.text
        );
    }
    // The first that fits counts.
    let said = there
        .log_in(json!({"claims": {"groups": ["shop", "boss"]}}))
        .await;
    assert_eq!(said.json()["tenant"], Value::Null);
    assert_eq!(said.json()["roles"], json!([]));

    // The file knows better, but not than what the provider says.
    let first = there.settings.clone();
    let mut settings = first.clone();
    settings["provider"]["trust_email"] = json!(true);
    let there = there.again(&settings);
    for (said, expected) in [(json!({"email_verified": false}), 403), (json!({}), 200)] {
        let mut twist = json!({"claims": said});
        twist["without"] = json!("email_verified");
        assert_eq!(there.log_in(twist).await.status, expected);
    }

    // Also if only what somebody may do depends on the address.
    settings["provider"]["trust_email"] = json!(false);
    settings["provider"]["name_claim"] = json!("sub");
    let there = there.again(&settings);
    let doubtful = json!({"claims": {"email_verified": false}});
    assert_eq!(there.log_in(doubtful.clone()).await.status, 200);
    settings["provider"]["people"][0]["claim"] = json!("email");
    let there = there.again(&settings);
    assert_eq!(there.log_in(doubtful).await.status, 403);

    // Without HTTPS, which the file has to say.
    settings["provider"]["unencrypted"] = json!(true);
    settings["provider"]["studio_url"] = json!("http://localhost");
    settings["without_https"] = json!(true);
    let there = there.again(&settings);
    let far = json!({"authorization_endpoint": "http://id.example.com/authorize"});
    *there.provider.twist.lock().unwrap() = json!({"about": far});
    let said = there.browser.post("/api/logins", Value::Null).await;
    assert_eq!(said.status, 200, "{}", said.text);
    let cookie = &said.headers["set-cookie"];
    assert!(cookie.starts_with("ranvier-studio-login=") && !cookie.contains("Secure"));
    settings = first;

    // Somebody with a password has the name already.
    settings["operators"] = json!([
        {"name": "sam@example.com", "password": hashed(), "all_tenants": true}
    ]);
    let there = there.again(&settings);
    assert_eq!(there.log_in(json!({})).await.status, 403);

    for about in [
        json!({"issuer": "http://other"}),
        json!({"authorization_endpoint": "http://id.example.com/authorize"}),
        json!({"authorization_endpoint": "javascript:alert(1)"}),
        json!({"jwks_uri": null}),
    ] {
        let there = there.again(&settings);
        *there.provider.twist.lock().unwrap() = json!({"about": about});
        let said = there.browser.post("/api/logins", Value::Null).await;
        assert_eq!(said.status, 502, "{about}");
        assert!(!said.text.contains("id.example.com"), "{}", said.text);
    }
}

#[tokio::test]
async fn stu_001_nothing_without_a_session() {
    let mut browser = Browser::new(&[("shop", service(false).await.1)]);
    for path in [
        "/api/session",
        "/api/services",
        "/api/services/shop/v1/executions",
    ] {
        assert_eq!(browser.get(path).await.status, 401, "{path}");
    }
    let act = "/api/services/shop/v1/executions/r-1/cancel";
    assert_eq!(browser.post(act, Value::Null).await.status, 401);
    assert_eq!(browser.get("/").await.text, "the page");
    assert_eq!(browser.get("/healthz").await.status, 204);

    let said = browser.log_in("lee", PASSWORD).await;
    assert_eq!(
        said.json(),
        json!({"name": "lee", "roles": ["operator"], "tenant": "red"})
    );
    let cookie = &said.headers["set-cookie"];
    for part in [
        "__Host-ranvier-studio=",
        "HttpOnly",
        "SameSite=Strict",
        "Secure",
        "Path=/",
    ] {
        assert!(cookie.contains(part), "{part}: {cookie}");
    }
    assert!(!cookie.contains("Domain"), "{cookie}");
    assert_eq!(browser.get("/api/session").await.json()["name"], "lee");
    let said = browser.get("/api/services").await;
    assert_eq!(said.status, 200);
    assert_eq!(said.headers["cache-control"], "no-store");

    // One that somebody has put into the browser before does not become a session.
    let known = browser.cookie.clone();
    browser.log_in("lee", PASSWORD).await;
    assert_ne!(browser.cookie, known);
    let new = std::mem::replace(&mut browser.cookie, known);
    assert_eq!(browser.get("/api/session").await.status, 401);
    browser.cookie = new;
    assert_eq!(browser.get("/api/session").await.status, 200);
}

#[tokio::test]
async fn stu_002_wrong_passwords() {
    let mut browser = Browser::new(&[("shop", serve(Routes::new().with_state(Arc::new(()))))]);
    let one = browser.log_in("lee", "wrong").await;
    let other = browser.log_in("nobody", PASSWORD).await;
    assert_eq!((one.status, &one.text), (401, &other.text));
    assert_eq!(other.status, 401);
    let long = "x".repeat(2000);
    assert_eq!(browser.log_in("lee", &long).await.status, 401);
    // Whoever knows it is not counted.
    for _ in 0..10 {
        assert_eq!(browser.log_in("lee", PASSWORD).await.status, 200);
    }
    for _ in 0..8 {
        assert_eq!(browser.log_in("lee", "wrong").await.status, 401);
    }
    let said = browser.log_in("ann", PASSWORD).await;
    assert_eq!(said.status, 429);
    let wait: u64 = said.headers["retry-after"].parse().unwrap();
    assert!((500..=600).contains(&wait), "{wait}");
}

#[test]
fn stu_002_wrong_passwords_from_everywhere() {
    let login = Login::new(Vec::new());
    let (now, name) = (Instant::now(), "lee");
    let from = |after: u64, number: u8, name: &str| {
        let address = Ipv4Addr::new(10, 0, 0, number).into();
        let tried = [Tried::From(address), Tried::For(name.to_owned())];
        login.count(now + Duration::from_secs(after), &tried)
    };
    // Ten from each of twenty addresses for the same name.
    for tried in 0..200 {
        from(0, tried / 10, name).unwrap();
    }
    from(0, 20, name).unwrap_err();
    from(0, 20, "ann").unwrap();
    from(0, 0, "ann").unwrap_err();
    let left = from(599, 0, name).unwrap_err();
    assert_eq!(left, Duration::from_secs(1));
    from(600, 0, name).unwrap();

    // The addresses of one household are one.
    for (ip, one) in [
        ("2001:db8:1:2:3:4:5:6", "2001:db8:1:2::"),
        ("::ffff:10.0.0.7", "10.0.0.7"),
    ] {
        assert_eq!(network(ip.parse().unwrap()).to_string(), one);
    }
}

#[test]
fn stu_002_a_hash() {
    assert!(hashed().starts_with("$argon2id$"));
    assert!(login::hash("too short").is_err());
    assert!(login::hash(&"x".repeat(12)).is_ok() && login::hash(&"x".repeat(1024)).is_ok());
    assert!(login::hash(&"x".repeat(2000)).is_err());
    assert_ne!(login::hash(PASSWORD).unwrap(), hashed());
}

fn record(ends_in: i64) -> Record {
    let expiry_date = OffsetDateTime::from_unix_timestamp(now() + ends_in).unwrap();
    Record {
        id: Id::default(),
        data: HashMap::new(),
        expiry_date,
    }
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

#[tokio::test]
async fn stu_003_a_session_ends() {
    let mut browser = Browser::of(&[("shop", service(false).await.1)], "lee").await;
    let said = browser
        .send(Method::DELETE, "/api/session", &[], &Value::Null)
        .await;
    assert_eq!(said.status, 204);
    assert!(
        said.headers["set-cookie"].contains("Max-Age=0"),
        "{:?}",
        said.headers
    );
    assert_eq!(browser.get("/api/session").await.status, 401);
    browser.cookie = None;
    let said = browser
        .send(Method::DELETE, "/api/session", &[], &Value::Null)
        .await;
    assert_eq!(said.status, 204);

    let sessions = Sessions::default();
    let (mut old, mut new) = (record(-1), record(10));
    sessions.create(&mut old).await.unwrap();
    sessions.create(&mut new).await.unwrap();
    assert_eq!(sessions.load(&old.id).await.unwrap(), None);
    assert_eq!(sessions.load(&new.id).await.unwrap(), Some(new.clone()));
    let mut same = new.clone();
    sessions.create(&mut same).await.unwrap();
    assert_ne!(same.id, new.id);
    // A request that was under way when its owner has logged out.
    sessions.delete(&new.id).await.unwrap();
    sessions.save(&new).await.unwrap();
    assert_eq!(sessions.load(&new.id).await.unwrap(), None);
}

#[tokio::test]
async fn stu_003_only_who_works_goes_on() {
    let hour = 3600;
    let lee = json!({"name": "lee", "roles": [], "tenant": null});
    for (since, seen, by_itself, expected) in [
        (1, 1, false, Some(false)),
        (hour, 61, false, Some(true)),
        // The page has asked, and nobody.
        (hour, 61, true, Some(false)),
        (12 * hour - 10, 1, false, Some(false)),
        (12 * hour, 1, false, None),
    ] {
        let session = Session::new(None, Arc::new(Sessions::default()), None);
        session.insert("who", &lee).await.unwrap();
        session.insert("since", now() - since).await.unwrap();
        session.insert("seen", now() - seen).await.unwrap();
        session.save().await.unwrap();
        let session = Session::new(session.id(), sessions_of(&session).await, None);
        let found = login::person(&session, by_itself).await;
        let expected_here = found.is_ok().then(|| session.is_modified());
        assert_eq!(expected_here, expected, "{since} {seen}");
    }
}

/// A store with the same session, as the next request finds it.
async fn sessions_of(session: &Session) -> Arc<Sessions> {
    let sessions = Sessions::default();
    let mut record = record(10);
    record.id = session.id().unwrap();
    for key in ["who", "since", "seen"] {
        let value = session.get_value(key).await.unwrap().unwrap();
        record.data.insert(key.to_owned(), value);
    }
    sessions.create(&mut record).await.unwrap();
    Arc::new(sessions)
}

#[tokio::test]
async fn stu_004_what_somebody_does_has_their_name() {
    let (client, address) = service(true).await;
    let kim = Browser::of(&[("shop", address)], "김, kim").await;
    let path = "/api/services/shop/v1/executions/r-1";
    let seen = kim.get(path).await.json();
    let revision = &seen["execution"]["revision"];
    let body = json!({"revision": revision, "reason": "the bank has it",
        "action": {"kind": "happened", "step": "pay", "value": "p-7"}});
    // What a page adds itself does not get there.
    let more = [
        ("ranvier-for", "boss"),
        ("ranvier-for-tenant", "blue"),
        ("authorization", "Bearer x"),
    ];
    let acted = kim
        .send(Method::POST, &format!("{path}/actions"), &more, &body)
        .await;
    assert_eq!(acted.status, 200, "{}", acted.text);
    let history = client.history("r-1").await.unwrap();
    let by = history.last().unwrap().by.clone().unwrap();
    assert_eq!(
        (by.subject.as_str(), by.via.as_deref()),
        ("김, kim", Some("studio"))
    );

    // An answer stays as it is, also if it is a no.
    let stale = kim.post(&format!("{path}/actions"), body).await;
    assert_eq!(stale.status, 409);
    assert_eq!(stale.headers["content-type"], "application/problem+json");
    assert!(stale.json()["revision"].is_u64(), "{}", stale.text);

    let ann = Browser::of(&[("shop", address)], "ann").await;
    assert_eq!(ann.get(path).await.status, 404);
    let page = ann
        .get("/api/services/shop/v1/executions?limit=1")
        .await
        .json();
    assert_eq!(page["items"], json!([]));
    let lee = Browser::of(&[("shop", address)], "lee").await;
    let page = lee
        .get("/api/services/shop/v1/executions?limit=1")
        .await
        .json();
    assert_eq!(page["items"][0]["id"], "r-1");
}

#[tokio::test]
async fn stu_005_only_the_operations_of_a_service() {
    let elsewhere = Routes::new()
        .get("/v1/moved", async || {
            ranvier_http::Redirect::temporary("http://localhost/")
        })
        .get("/v1/stranger", async || {
            ranvier_http::Problem::new(401, "who are you?")
        })
        .get("/v1/a%2Fb", async || "whole")
        .get("/v1/asked", async |uri: Uri| {
            let headers = HeaderMap::from_iter([(RETRY_AFTER, 7.into())]);
            (headers, uri.query().unwrap_or_default().to_owned())
        })
        .get("/metrics", async || "secret");
    let elsewhere = serve(elsewhere.with_state(Arc::new(())));
    let kim = Browser::of(&[("shop", elsewhere)], "lee").await;
    let of = async |path: &str| {
        // A client that does not tidy up the path as browsers do.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut to = tokio::net::TcpStream::connect(kim.studio).await.unwrap();
        let cookie = kim.cookie.as_ref().unwrap();
        let head = format!(
            "GET {path} HTTP/1.1\r\nhost: studio\r\ncookie: {cookie}\r\nconnection: close\r\n\r\n"
        );
        to.write_all(head.as_bytes()).await.unwrap();
        let mut answer = String::new();
        to.read_to_string(&mut answer).await.unwrap();
        let status: u16 = answer[9..12].parse().unwrap();
        (status, answer)
    };
    for (path, expected) in [
        ("v1/../metrics", 404),
        ("v1/%2e%2e/metrics", 404),
        ("v1/x/.%2E/../metrics", 404),
        ("metrics", 404),
        ("v1/moved", 502),
        ("v1/stranger", 502),
        ("v1/a%2Fb", 200),
    ] {
        let (status, answer) = of(&format!("/api/services/shop/{path}")).await;
        assert_eq!(status, expected, "{path}: {answer}");
        assert!(!answer.contains("secret"), "{path}: {answer}");
    }
    assert_eq!(of("/api/services/other/v1/executions").await.0, 404);
    let (_, answer) = of("/api/services/shop/v1/asked?state=held&after=a%26b").await;
    assert!(answer.ends_with("state=held&after=a%26b"), "{answer}");
    assert!(answer.contains("retry-after: 7"), "{answer}");
}

#[tokio::test]
async fn stu_006_what_there_is_to_look_after() {
    let of = |name: &'static str, apis: Value| {
        let about = json!({"name": name, "version": "9.9", "apis": apis,
            "you": {"subject": "", "roles": [], "may_approve": false}});
        let about = about.to_string();
        serve(
            Routes::new()
                .get("/", move || std::future::ready(about.clone()))
                .with_state(Arc::new(())),
        )
    };
    let stranger = async || ranvier_http::Problem::new(401, "who are you?");
    let stranger = Routes::new().get("/", stranger).with_state(Arc::new(()));
    let endless = Routes::new().get("/", async || " ".repeat(70 << 10) + "{}");
    let endless = endless.with_state(Arc::new(()));
    let gone = Server::bind(HERE, Routes::new().with_state(Arc::new(()))).unwrap();
    let services = [
        ("may", service(true).await.1),
        ("may-not", service(false).await.1),
        ("later", of("ranvier-inspector", json!(["v2", "v3"]))),
        ("other", of("something", json!(["v1"]))),
        ("endless", serve(endless)),
        ("stranger", serve(stranger)),
        ("gone", gone.address()),
    ];
    drop(gone);
    let kim = Browser::of(&services, "김, kim").await;
    let page = kim.get("/api/services").await.json();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 7);
    for (item, (name, address)) in items.iter().zip(services) {
        assert_eq!(item["name"], name);
        assert_eq!(item["url"], format!("http://{address}/"));
        assert_eq!(item["you"].is_null(), item["trouble"].is_string(), "{item}");
    }
    let you = json!({"subject": "김, kim", "via": "studio", "tenant": null,
        "roles": ["operator"], "may_approve": true});
    assert_eq!(items[0]["you"], you);
    assert_eq!(items[1]["you"]["may_approve"], false);
    for (item, why) in
        items[2..]
            .iter()
            .zip(["v2, v3", "something else", "too long", "token", "reached"])
    {
        assert!(item["trouble"].as_str().unwrap().contains(why), "{item}");
    }
    let said = kim.get("/api/services/gone/v1/executions").await;
    assert_eq!(said.status, 502);
    let said = kim
        .post("/api/services/gone/v1/executions/x/cancel", Value::Null)
        .await;
    assert!(said.text.contains("It may have been done"), "{}", said.text);
}

#[tokio::test]
async fn stu_007_not_from_the_page_of_another_site() {
    let kim = Browser::of(&[("shop", service(false).await.1)], "김, kim").await;
    let path = "/api/services/shop/v1/executions/r-1/pause";
    let from = |site: &'static str| [("sec-fetch-site", site)];
    for (site, expected) in [
        ("cross-site", 403),
        ("same-site", 403),
        ("same-origin", 204),
    ] {
        let said = kim
            .send(Method::POST, path, &from(site), &Value::Null)
            .await;
        assert_eq!(said.status, expected, "{site}");
    }
    let page = kim.get("/").await;
    let policy = &page.headers["content-security-policy"];
    assert!(policy.contains("default-src 'self'"), "{policy}");
    assert!(!policy.contains("unsafe"), "{policy}");
    assert_eq!(page.headers["x-frame-options"], "DENY");
    assert_eq!(page.headers["cache-control"], "no-cache");
}

#[test]
fn stu_008_what_is_wrong_with_the_file() {
    let folder = Folder::new();
    let good = json!({
        "listen": "0.0.0.0:80", "trust_proxies": ["10.0.0.0/8"],
        "services": [{"name": "shop", "url": "https://shop.example.com/ops", "token_file": "token"}],
        "operators": operators(),
    });
    let read = folder.read(&good).unwrap();
    assert_eq!(read.services[0].token_file, folder.0.join("token"));
    assert!(Services::new(read.services).is_ok());
    let least = json!({"services": good["services"], "operators": good["operators"]});
    let least = folder.read(&least).unwrap();
    assert!(least.listen.ip().is_loopback() && !least.without_https);

    let with = |at: &str, value: Value| {
        let mut other = good.clone();
        *other.pointer_mut(at).unwrap() = value;
        other
    };
    let service = |url: &str| json!([{"name": "shop", "url": url, "token_file": "token"}]);
    let operator = |more: Value| {
        let mut one = json!({"name": "kim", "password": hashed()});
        one.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!([one])
    };
    let twice = |of: &str| json!([good[of][0], good[of][0]]);
    let weak = hashed().replace("argon2id", "argon2i");
    for (settings, why) in [
        (with("/services", json!([])), "needs a service"),
        (with("/operators", json!([])), "needs a service"),
        (with("/services", twice("services")), "twice"),
        (with("/operators", twice("operators")), "twice"),
        (with("/services/0/name", json!("a/b")), "letters"),
        (with("/services/0/name", json!("..")), "letters"),
        (with("/services/0/name", json!("")), "letters"),
        (
            with("/services", service("http://shop.example.com")),
            "unencrypted",
        ),
        (with("/services", service("ftp://localhost")), "https"),
        (
            with("/services", service("https://kim:secret@shop")),
            "without a password",
        ),
        (
            with("/services", service("https://shop?secret")),
            "without a password",
        ),
        (with("/services", service("secret")), "no URL"),
        (with("/operators", operator(json!({}))), "tenant"),
        (
            with(
                "/operators",
                operator(json!({"tenant": "red", "all_tenants": true})),
            ),
            "tenant",
        ),
        (
            with(
                "/operators",
                operator(json!({"tenant": "red", "roles": ["a,b"]})),
            ),
            "comma",
        ),
        (with("/operators/0/name", json!("")), "no name"),
        (
            with("/operators/0/name", json!("ranvier:runner")),
            "belongs",
        ),
        (with("/operators/0/password", json!("a secret")), "hash"),
        (with("/operators/0/password", json!(weak)), "hash"),
        (
            with(
                "/operators/0/password",
                json!("$argon2id$v=19$m=19456,t=2,p=1"),
            ),
            "hash",
        ),
        (
            with("/operators/0/roles", json!({"secret": 1})),
            "invalid type",
        ),
        (
            json!({"services": good["services"], "operators": good["operators"], "x": 1}),
            "unknown field",
        ),
        (
            json!({"services": good["services"], "operators": good["operators"], "without_https": true,
            "tls": {"certificate": "c", "key": "k"}}),
            "without HTTPS",
        ),
    ] {
        let error = folder.read(&settings).map(|_| ()).unwrap_err();
        assert!(error.contains(why), "{why}: {error}");
        assert!(
            !error.contains("secret") && !error.contains("argon2id"),
            "{error}"
        );
    }
    let provider = |name: &str, value: Value| {
        let mut provider = json!({
            "title": "Example Corp", "issuer": "https://id.example.com/realms/all",
            "client_id": "studio", "studio_url": "https://studio.example.com",
            "name_claim": "email",
            "people": [{"claim": "groups", "value": "shop", "all_tenants": true}],
        });
        provider[name] = value;
        json!({"services": good["services"], "provider": provider})
    };
    folder.read(&provider("scopes", json!(["groups"]))).unwrap();
    for (name, value, why) in [
        ("title", json!(""), "empty"),
        ("client_id", json!(""), "empty"),
        ("name_claim", json!(""), "empty"),
        ("scopes", json!([""]), "empty"),
        ("issuer", json!("secret"), "`issuer` is"),
        ("issuer", json!("https://id?secret"), "`issuer` is"),
        ("issuer", json!("http://id.example.com"), "unencrypted"),
        (
            "studio_url",
            json!("https://studio/secret"),
            "without a path",
        ),
        ("studio_url", json!("ftp://studio"), "without a path"),
        ("studio_url", json!("http://studio"), "without_https"),
        ("people", json!([]), "nobody gets in"),
        ("people", json!([{"claim": "a", "value": "b"}]), "tenant"),
        (
            "people",
            json!([{"claim": "a", "value": "b", "tenant": "c", "roles": ["d,e"]}]),
            "comma",
        ),
        ("secret", json!("x"), "unknown field"),
    ] {
        let error = folder.read(&provider(name, value)).map(|_| ()).unwrap_err();
        assert!(error.contains(why), "{why}: {error}");
        assert!(name == "secret" || !error.contains("secret"), "{error}");
    }
    let mut far = provider("issuer", json!("http://id.example.com"));
    far["provider"]["unencrypted"] = json!(true);
    far["provider"]["client_secret_file"] = json!("gone");
    let mut far = folder.read(&far).unwrap();
    assert!(Studio::new(&mut far).err().unwrap().contains("gone"));
    let mut near = provider("studio_url", json!("http://localhost:8080"));
    near["without_https"] = json!(true);
    folder.read(&near).unwrap();

    let near = folder
        .read(&with("/services", service("http://127.0.0.1:9090")))
        .unwrap();
    std::fs::write(folder.0.join("token"), " \n").unwrap();
    let error = Services::new(near.services).err().unwrap();
    assert!(error.contains("nothing in it"), "{error}");
    let gone = folder
        .read(&with("/services/0/token_file", json!("gone")))
        .unwrap();
    assert!(Services::new(gone.services).err().unwrap().contains("gone"));
}

/// `UPDATE_OPENAPI=1 cargo test -p ranvier-studio` writes it. The types of the pages are
/// made of it.
#[test]
fn stu_009_the_document_is_current() {
    let api = ranvier_openapi::OpenApi::new("Ranvier Studio", "1");
    let document = api.document(&api_of_studio().contracts()).unwrap();
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/web/studio.json");
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document.write_file(file).unwrap();
    }
    document.check_file(file).unwrap();
}

fn api_of_studio() -> Routes<Studio> {
    api()
}
