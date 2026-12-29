# Contributing

Issues are welcome. Please open one before you write a pull request: one person maintains Ranvier, and only
changes that were agreed on in an issue are merged.

## Checking a change

You need [rustup](https://rustup.rs) (it installs the toolchain in `rust-toolchain.toml`) and, for the gate,
the oldest supported toolchain (`rust-version` in `Cargo.toml`), `cargo install cargo-deny --version 0.22.3 --locked`
[Node](https://nodejs.org) (`site/.node-version`)
and a PostgreSQL that may be written to:

```sh
docker run -d -p 127.0.0.1:55432:5432 --tmpfs /var/lib/postgresql/data \
  -e POSTGRES_USER=ranvier -e POSTGRES_PASSWORD=ranvier postgres:15
export RANVIER_TEST_PG=postgres://ranvier:ranvier@127.0.0.1:55432/ranvier
```

A test that fails leaves its tables there.

The gate tests [Studio](studio) in a browser, which it downloads itself. What that one needs from a Linux that has no
desktop comes with `cd studio/web && npx playwright install-deps chromium-headless-shell`.

| Command | What it does | Where |
|---|---|---|
| `cargo xtask check` | Format, lints, tests, the rules between crates | Any system |
| `cargo xtask gate` | Everything a commit has to pass. The same commit gives the same answer on any day | Linux, or WSL in a clone below `$HOME` |
| `cargo xtask audit` | Known vulnerabilities of the dependencies. Runs every week and before a release | Any system |
| `cargo xtask docs --write` | Writes the code of the examples into the guides in `site/` | Any system |
| `cargo xtask templates --write` | Makes what `ranvier new` writes of the examples `order` and `hello` | Any system |
| `cargo xtask api --write` | Writes the public API to `api/`. The diff belongs to the commit | Any system |

## What a change consists of

A feature is done when there is a rule for it in [`docs/spec`](docs/spec/README.md), a test that carries the
number of the rule, an example that runs, and a guide in English.

The guides are in `site/src/content/docs`; `npm run dev` in `site/` shows them. Their Rust is that of the
examples: a block names a file and its items, and `cargo xtask docs --write` puts them there.

````text
```rust title="examples/order/src/main.rs" items="charge refund"
```
````

To work on the pages of Studio, start its [example](studio/examples/service.rs) and Studio itself as it says there, and
then `npm run dev` in `studio/web`.

A Korean page (`ko/`) names in its head the Git hash of the English text it was made from. `cargo xtask docs`
says which ones are out of date. That stops a release, not a commit.
