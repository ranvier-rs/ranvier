//! What is different from one place to another: variables of the environment, and a folder
//! with the secrets.

use ranvier::startup::Profile;
use ranvier::{Keyring, PgStore};
use ranvier_audit::Keys;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use std::error::Error;
use std::fs;
use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;
use uuid::Uuid;

pub(crate) type Reason = Box<dyn Error + Send + Sync>;

pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) database: PgConnectOptions,
    /// Everything of the shop is in a schema of its own.
    pub(crate) schema: String,
    pub(crate) listen: SocketAddr,
    /// A port of its own, which only operators can reach.
    pub(crate) operators: SocketAddr,
    pub(crate) bank: String,
    /// How often the bank is asked, before a person has to look.
    pub(crate) bank_attempts: u32,
    pub(crate) pages: PathBuf,
    pub(crate) collector: Option<String>,
    pub(crate) secrets: Secrets,
    /// The names of the keys. The first is for what is new, and the others are for what is
    /// there already.
    pub(crate) journal_keys: String,
    pub(crate) audit_keys: String,
}

/// The value of a variable is not in the error: it can be a secret.
fn read<T: FromStr>(name: &str, otherwise: &str) -> Result<T, Reason> {
    let text = std::env::var(name).unwrap_or(otherwise.to_owned());
    text.parse()
        .map_err(|_| format!("{name} is not as it should be").into())
}

impl Config {
    pub(crate) fn read() -> Result<Self, Reason> {
        let profile: String = read("PROFILE", "production")?;
        Ok(Self {
            profile: match profile.as_str() {
                "production" => Profile::Production,
                "development" => Profile::Development,
                _ => return Err("PROFILE is production or development".into()),
            },
            database: read("DATABASE_URL", "postgres://localhost/shop")?,
            schema: read("DATABASE_SCHEMA", "shop")?,
            listen: read("LISTEN", "127.0.0.1:3000")?,
            operators: read("LISTEN_OPERATORS", "127.0.0.1:9090")?,
            bank: read("BANK_URL", "http://127.0.0.1:3001")?,
            // For about two minutes.
            bank_attempts: read("BANK_ATTEMPTS", "8")?,
            pages: read("PAGES", "examples/reference/web/dist")?,
            collector: std::env::var("COLLECTOR").ok(),
            secrets: Secrets(read("SECRETS", "examples/reference/made")?),
            journal_keys: read("JOURNAL_KEYS", "1")?,
            audit_keys: read("AUDIT_KEYS", "1")?,
        })
    }

    pub(crate) async fn pool(&self) -> sqlx::Result<PgPool> {
        let options = self.database.clone();
        PgPool::connect_with(options.options([("search_path", &self.schema)])).await
    }

    /// The journals have addresses in them.
    pub(crate) fn encrypt(&self, store: PgStore) -> Result<PgStore, Reason> {
        let (first, others) = self.secrets.keys("journal", &self.journal_keys)?;
        let keys = Keyring::new(first.0, first.1);
        Ok(store.codec(
            others
                .into_iter()
                .fold(keys, |all, (name, key)| all.with(name, key)),
        ))
    }

    pub(crate) fn seal(&self) -> Result<Keys, Reason> {
        let (first, others) = self.secrets.keys("audit", &self.audit_keys)?;
        let keys = Keys::new(first.0, first.1);
        Ok(others
            .into_iter()
            .fold(keys, |all, (name, key)| all.with(name, key)))
    }
}

type Key = (String, [u8; 32]);

/// A folder with a file for each. The database must not have them, nor its backups.
pub(crate) struct Secrets(pub(crate) PathBuf);

impl Secrets {
    fn of(&self, file: &str) -> Result<Vec<u8>, Reason> {
        let path = self.0.join(file);
        fs::read(&path).map_err(|error| format!("{}: {error}", path.display()).into())
    }

    fn keys(&self, kind: &str, names: &str) -> Result<(Key, Vec<Key>), Reason> {
        let key = |name: &str| {
            let file = format!("{kind}-{name}.key");
            let key = self.of(&file)?.try_into();
            Ok::<_, Reason>((
                name.to_owned(),
                key.map_err(|_| format!("{file} has not 32 bytes"))?,
            ))
        };
        let mut all = names.split(',').map(key).collect::<Result<Vec<_>, _>>()?;
        Ok((all.remove(0), all))
    }

    pub(crate) fn text(&self, file: &str) -> Result<String, Reason> {
        Ok(String::from_utf8(self.of(file)?)?.trim().to_owned())
    }

    /// Makes new ones, but none that is there already: without its key nobody reads a
    /// journal any more.
    pub(crate) fn write(&self) -> Result<(), Reason> {
        fs::create_dir_all(&self.0)?;
        let token = || format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let [studio, kim, lee] = [token(), token(), token()];
        let person = |name: &str, token: &str| json!({"token": token, "subject": name, "all_tenants": true, "roles": ["operator"]});
        // Studio does what its operators may do, but does not approve in their name.
        let operators = json!([
            {"token": studio, "subject": "studio", "all_tenants": true,
             "acts_for": {"all_tenants": true, "roles": ["operator"]}},
            person("kim", &kim),
            person("lee", &lee),
        ]);
        // These four are of use only together.
        if self.0.join("operators.json").exists() {
            return Ok(());
        }
        let key = || Sha256::digest(token()).to_vec();
        for (file, content) in [
            ("journal-1.key", key()),
            ("audit-1.key", key()),
            ("bank.token", token().into()),
            ("warehouse.token", token().into()),
            ("studio.token", studio.into()),
            ("kim.token", kim.into()),
            ("lee.token", lee.into()),
            ("operators.json", operators.to_string().into()),
        ] {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(self.0.join(file))?.write_all(&content)?;
        }
        Ok(())
    }
}
