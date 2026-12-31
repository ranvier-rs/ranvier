---
title: Encrypting journal data
description: Encrypt the values in the journal, rotate keys, and delete data by deleting its key
---

The journal stores the input of every execution and the result of every step, so that another process can continue
the execution. If these values contain personal or financial data, encrypt them. The database and its backups then
hold nothing that can be read without the key, and the key exists only in your processes.

Give the store a `Keyring`, as the [payroll example](/guides/people/) does. This needs the `encrypt` feature of the
`ranvier` crate.

```rust title="examples/payroll/src/main.rs" items="store"
/// Only a process with the key can read an amount. A caller that forgets to name
/// the company gets an error, not the data of all companies.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}
```

A key is 32 random bytes. Keep it with your other secrets, and keep a backup copy somewhere else: without the key, the
values are lost. Every process that uses the store needs the key.

## What is encrypted

| Encrypted | Stored in plain text |
|---|---|
| Execution inputs and step results | Execution IDs, workflow names and step names |
| Signal answers | States, timestamps and reasons |
| Stream positions saved with `mark` | Who did something, with their tenant, roles and claims |
| Results that an operator enters for a step | Key names |

So do not put a secret in an execution ID or in a failure reason. Ranvier encrypts only its own journal. Anything a step
writes elsewhere, even to another table in the same database, is up to that step to protect.

An encrypted value can be decrypted only in the place where it was written. Someone who can write to the database
still cannot give one execution the result of another.

## Rotating keys

An execution keeps its key until it ends. A new key is used only for new executions, so keep the old key as well:

```rust title="examples/payroll/src/tests.rs" items="a_new_key_and_one_that_is_forgotten"
/// A new key every year, and no key that is older than the data that is kept.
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

1. Add the new key to every process with `.with(…)`. New executions still use the old key.
2. Then swap the two keys in every process: the new one goes to `Keyring::new(…)`, the old one to `.with(…)`.
3. Remove the old key once no execution that you still need to read was started with it.

Turning on encryption for the first time works the same way: executions started without a key continue as they are
and stay readable.

## Deleting a key

Without its key, nobody can read a value any more, not even in a backup. If each customer has their own key, deleting
that key deletes the customer's data everywhere. `chosen_by` decides which key a new execution gets. The journal still
shows what was done and when.

An execution that has not ended by then waits for an operator. The only thing left is to close it with the approval of
a second person (`Action::Close`). Canceling it does nothing while the key is gone, because undoing a step needs the
values.

## Requiring encryption

A misconfigured process could start executions that anyone can read. Once every process has the key, rule that out:

```rust title="examples/payroll/src/tests.rs" items="nobody_starts_without_a_key_any_more"
/// Run this once, when every process has the keys.
#[tokio::test]
async fn nobody_starts_without_a_key_any_more() {
    let kept = MemoryStore::new();
    let operator = Client::new(kept.clone().codec(old())).by(Caller::new("lee"));
    operator.require_encryption().await.unwrap();
    let forgot = Client::new(kept).by(hr("kim", "red"));
    let started = forgot.start(&change_salary(), "lee-1", &raise()).await;
    assert_eq!(started, Err(StartError::CodecRequired));
    // This cannot be undone.
    assert_eq!(
        operator.set_mode(Mode::Open, "why").await,
        Ok::<(), ActError>(())
    );
    assert!(operator.mode().await.unwrap().requires_encryption);
}
```

The database keeps this setting permanently.

## Keys from a key service

`Keyring` keeps its keys in the process. If your keys are in a key management service (KMS), implement `Codec`:
`choose` returns the key name for a new execution, and `load` returns the key for a name. The name is stored in the
journal, so it can be a data key in the encrypted form that the service gives out.

If the service does not respond, no operator needs to decide anything: the execution is tried again after five
seconds. It waits for an operator only if `load` returns `KeyError::Erased`.
