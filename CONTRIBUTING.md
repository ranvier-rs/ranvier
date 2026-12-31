# Contributing

Issues are welcome. Please open one before you write a pull request: one person maintains Ranvier, and only
changes that were agreed on in an issue are merged.

## Checking a change

You need [rustup](https://rustup.rs) (it installs the toolchain in `rust-toolchain.toml`) and, for the gate,
the oldest supported toolchain (`rust-version` in `Cargo.toml`), `cargo install cargo-deny@0.22.3 cargo-semver-checks@0.52.0 --locked`,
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
| `cargo xtask release-check` | Both of these, and what only a release needs: the Korean pages, packing every crate, the speed, and the state machine changed in one place after another, to see whether a test notices. That needs `cargo install cargo-mutants@27.1.0 cargo-nextest@0.9.154 --locked` and an hour and a half with `TMPDIR` in memory | Linux |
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

To work on the pages of Studio, start its [example](studio/examples/service/main.rs) and Studio itself as it says there, and
then `npm run dev` in `studio/web`.

A Korean page (`ko/`) names in its head the Git hash of the English text it was made from. `cargo xtask docs`
says which ones are out of date. That stops a release, not a commit.

## A release

All crates have the same version. One commit sets it (in `Cargo.toml`, `cargo xtask templates --write` does the rest),
gives the changes under `[Unreleased]` their number and date, keeps what this version writes, and passes
`cargo xtask release-check`. Commit it first: the rehearsal of the publication refuses what is not in a commit.

What is kept is a journal and the document of the operations API. Every later version is tested with them, so they are
written once, by the code that is released:

```sh
RANVIER_WRITE_FORMAT=0.62.0 cargo test -p ranvier --lib of_versions_before
cp crates/ranvier-inspector/openapi/v1.json crates/ranvier-inspector/openapi/before/0.62.0.json
```

The first commit after a release gives `BEFORE` in `xtask/src/steps.rs` its tag: the gate compares the public API with it.

Then `main` moves to that commit, and the workflow [Crates](.github/workflows/crates.yml) publishes it:

```sh
gh workflow run crates.yml --ref main
```

It waits until an owner has agreed to it on GitHub, in the environment `release`. crates.io trusts this workflow, so nobody
needs a token. It uploads one crate after the other, those that others need first. If it stops in the middle, what is there
stays there: start it again, and it goes on with the rest. A crate with a new name has to be published by hand once, before
crates.io can be told to trust the workflow with it.

The tag comes last, when all of them are there: `v` and the version. It makes the image of Studio.
