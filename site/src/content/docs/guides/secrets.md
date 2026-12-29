---
title: Values that nobody may read
description: Encrypt the values in the journal, change the key and forget it
sidebar:
  order: 8
---

The journal has the input of every execution and the result of every step, because another process has to be able to
go on with them. If they are about people or money, encrypt them. The database and its backups then have nothing
that can be read without the key, which is only in your processes.

Give the store a `Keyring`, as the [payroll example](/guides/people/) does. It needs the feature `encrypt` of
`ranvier`.

```rust title="examples/payroll/src/main.rs" items="store"
/// Only what has the key can read an amount. And who forgets to say for which
/// company they ask gets an error, not all of them.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}
```

A key is 32 random bytes. Keep it where your other secrets are, and somewhere else as well: without it the values are
lost. Every process that uses the store needs it.

## What is encrypted

| Encrypted | Readable |
|---|---|
| The input and the results | The ids of executions, the names of workflows and steps |
| The answers of signals | The state, the times and the reasons |
| Positions and marks | Who did it, with their tenant, roles and claims |
| What a person says has happened | The name of the key |

So do not put a secret into an id or into the reason of a failure. What a step does elsewhere, also in the same
database, is its own business.

A value opens only in its own place. Somebody who can write to the database cannot give one execution the result of
another one.

## A new key

An execution keeps its key to the end. A new key is for new executions, so give the old one along:

```rust title="examples/payroll/src/tests.rs" items="a_new_key_and_one_that_is_forgotten"
/// A new key every year, and none that is older than what is kept.
#[tokio::test]
async fn a_new_key_and_one_that_is_forgotten() {
    let workflow = change_salary();
    let kept = MemoryStore::new();
    let kim = |keys: Keyring| {
        let store = kept.clone().codec(keys);
        Client::new(store).by(hr("kim", "red"))
    };
    let first = kim(old());
    first.start(&workflow, "lee-1", &raise()).await.unwrap();

    let new = || Keyring::new("2027", [2; 32]);
    let both = kim(new().with("2026", [1; 32]));
    both.start(&workflow, "lee-2", &raise()).await.unwrap();
    for id in ["lee-1", "lee-2"] {
        assert_eq!(both.explain(id).await.unwrap().unread, None);
    }

    let last = kim(new());
    let unread = last.explain("lee-1").await.unwrap().unread;
    assert_eq!(unread.unwrap(), r#"there is no key "2026" any more"#);
    assert_eq!(last.explain("lee-2").await.unwrap().unread, None);
}
```

1. Add the new key to every process with `.with(…)`, while the old one is still used for new executions.
2. Then change the order in every process.
3. Take the old one away once no execution that you still want to read was started with it.

To start with encryption is the same: what was started without a key goes on as it is, and stays readable.

## Forgetting one

Without its key nobody reads a value any more, not even in a backup. With a key for each customer, that deletes the
data of one of them everywhere: `chosen_by` says which key an execution gets. The journal still says what was done
and when.

An execution that has not ended by then waits for a person. All that is left is to close it, if two people agree
(`Action::Close`). To cancel it does nothing as long as the key is gone: to undo a step needs the values.

## Nothing without a key

A process that was set up wrongly would start executions that everybody can read. Once every process has the key,
rule that out:

```rust title="examples/payroll/src/tests.rs" items="nobody_starts_without_a_key_any_more"
/// Done once, when every process has the keys.
#[tokio::test]
async fn nobody_starts_without_a_key_any_more() {
    let kept = MemoryStore::new();
    let operator = Client::new(kept.clone().codec(old())).by(Caller::new("lee"));
    operator.require_encryption().await.unwrap();
    let forgot = Client::new(kept).by(hr("kim", "red"));
    let started = forgot.start(&change_salary(), "lee-1", &raise()).await;
    assert_eq!(started, Err(StartError::CodecRequired));
    // There is no way back.
    assert_eq!(
        operator.set_mode(Mode::Open, "why").await,
        Ok::<(), ActError>(())
    );
    assert!(operator.mode().await.unwrap().requires_encryption);
}
```

The database keeps that for good.

## Keys of a service

`Keyring` has its keys in the process. If yours are in a service that gives them out, implement `Codec`: `choose`
gives the name of the key for a new execution, and `load` the key with a name. The name is in the journal, so it can
be a data key in the form in which the service has encrypted it.

If the service does not answer, that is no reason to ask a person. Such an execution is tried again after five
seconds. It waits for one only if `load` says `KeyError::Erased`.
