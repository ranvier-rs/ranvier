# A small shop

One service as it could run for real, with everything around its workflow:

| | Where |
|---|---|
| The order: stock, bank, warehouse, and how it is undone | [`src/order.rs`](src/order.rs) |
| What the steps ask the bank, and what its answers mean | [`src/bank.rs`](src/bank.rs) |
| The API, and who may do what | [`src/api.rs`](src/api.rs), [`openapi.json`](openapi.json) |
| What runs, and how it ends: runner, two servers, health, audit log, traces | [`src/main.rs`](src/main.rs) |
| Variables and secrets | [`src/config.rs`](src/config.rs) |
| Two pages, with a client that is made of the document | [`web`](web) |
| Tests: from the API, and in a browser with Studio and a terminal | [`src/tests.rs`](src/tests.rs), [`web/tests`](web/tests) |

What to do when something goes wrong with it is in the
[runbook](https://ranvier.studio/guides/runbook/).

## Trying it out

With Docker, from the root of the repository:

```sh
docker compose -f examples/reference/compose.yaml up --build
```

- <http://localhost:3000> is the shop. The bank is a test: it declines the card `declined`, and takes the money of the
  card `silent` without ever saying so.
- <http://localhost:3000/#warehouse> is the warehouse. Its key is a secret:

  ```sh
  docker compose -f examples/reference/compose.yaml cp shop:/secrets ./secrets
  cat secrets/warehouse.token
  ```

- The bank says what it has booked, and for which key:

  ```sh
  curl localhost:3001/payments -H "authorization: Bearer $(cat secrets/bank.token)"
  ```

- <http://localhost:8080> is Studio. Log in as `kim` or `lee` with the password `look at the shop`. Approving is not
  possible there, so that nobody who gets into Studio can do both. Do it in a terminal:

  ```sh
  export RANVIER_INSPECTOR_URL=http://localhost:9090 RANVIER_INSPECTOR_TOKEN=$(cat secrets/lee.token)
  ranvier ops list --state held
  ```

Without Docker, with a PostgreSQL that is there:

```sh
(cd examples/reference/web && npm ci && npm run build)
export DATABASE_URL=postgres://user:password@localhost/database
cargo run -p example-reference -- secrets
LISTEN=127.0.0.1:3001 cargo run -p example-reference -- test-bank &
cargo run -p example-reference
```

## The commands

| | |
|---|---|
| `example-reference` | The shop |
| `… secrets` | Makes the keys and tokens in the folder `SECRETS`, if there are none |
| `… test-bank` | The bank |
| `… plans`, `check`, `prefer <workflow>` | [What a new version changes](https://ranvier.studio/guides/changing/), for a deployment |

| Variable | If it is not there | |
|---|---|---|
| `DATABASE_URL` | `postgres://localhost/shop` | |
| `DATABASE_SCHEMA` | `shop` | Everything of the shop is in it |
| `SECRETS` | `examples/reference/made` | A folder |
| `JOURNAL_KEYS`, `AUDIT_KEYS` | `1` | The names of the keys, such as `2,1`: the first is for what is new. `journal-2.key` is a file with 32 random bytes |
| `LISTEN` | `127.0.0.1:3000` | |
| `LISTEN_OPERATORS` | `127.0.0.1:9090` | Only for operators and Studio |
| `BANK_URL` | `http://127.0.0.1:3001` | |
| `BANK_ATTEMPTS` | `8` | How often the bank is asked, before a person has to look: for about two minutes |
| `PAGES` | `examples/reference/web/dist` | |
| `COLLECTOR` | nothing is sent | An OpenTelemetry collector, `http://localhost:4318` |
| `PROFILE` | `production` | `development` starts also with what is not for production |

## Before it is a shop of yours

Studio has two operators with a password that everybody can read here: make your own with `ranvier-studio hash`. Neither
Studio nor the shop has HTTPS: put them behind something that has it, or give them a certificate. Anybody can order
without an account, so something in front has to limit how often.
