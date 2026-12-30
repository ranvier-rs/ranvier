---
title: Changing the same thing
description: Nobody loses what they wrote because somebody else was faster, and nobody gets twice what they have already
---

Ann and Bob open the same page. Ann changes a line and saves. Then Bob saves too, and what Ann wrote is gone, although nobody has
done anything wrong. HTTP has headers against that: an answer says which state it shows, and a change says which one it has seen.

```sh
cargo run -p example-wiki
curl -i localhost:3000/pages -H 'content-type: application/json' -d '{"text": "Tea"}'
curl -i -X PUT localhost:3000/pages/1 -H 'if-match: "1"' -H 'content-type: application/json' -d '{"text": "Tea and milk"}'
```

If the second one comes again, it is a 412: there is no version 1 any more.

## Which state it is

```rust title="examples/wiki/src/main.rs" items="show"
async fn show(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
) -> Result<(ETag, Json<Page>), Problem> {
    let pages = wiki.pages();
    let (version, page) = pages.get(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    Ok((ETag::of(version), Json(page.clone())))
}
```

An `ETag` before the reply says which state it is. Take a version that every change raises, such as a column of the table. The time
of the last change is one too, if there cannot be two at the same. For something that has neither, `ETag::of_value(&value)` makes a hash of
it. The value must not have a `HashSet` in it: its order is another one each time.

It has to be another one whenever the answer is. If a page also shows the name of its owner, a new name has to raise it, or go into it:
`ETag::of(format!("{}-{}", page.version, owner.version))`.

## What the client has already

A client that asks again says in `if-none-match` what it has. If that is still so, the answer is a 304 without a body. You do nothing for
it, and browsers do it by themselves, also with `fetch`: the script gets the answer it had.

The handler runs all the same, so this saves the line and not your database.

A 304 needs somebody who has kept the answer. Unless you say something else in `cache-control`, only whoever has asked may keep it, and
has to ask each time.

## What the client has seen

```rust title="examples/wiki/src/main.rs" items="change"
async fn change(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
    seen: IfMatch,
    Json(new): Json<Page>,
) -> Result<(ETag, NoContent), Problem> {
    // Nobody else can change it between the look and the change.
    let mut pages = wiki.pages();
    let (version, page) = pages.get_mut(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    seen.is(&ETag::of(*version))?;
    *version += 1;
    *page = new;
    Ok((ETag::of(*version), NoContent))
}
```

A handler that takes an `IfMatch` is called only if the client says what it has seen: without that the answer is a 428. `is` compares it
with what there is now, and is a 412 if somebody else was faster.

**Compare and change in one step.** The example holds its lock for both. In a database, the version is a condition of the change:

```sql
UPDATE pages SET text = $1, version = version + 1 WHERE id = $2 AND version = $3
```

`seen.version::<i32>()?` is the `$3`. If no row was changed, answer with `IfMatch::changed()`, or with a 404 if there is no such page at all.
To look first and to change after that is not enough: between them there is room for somebody else.

## What to do with a 412

The client asks for the page again and shows both to the person, or puts them together itself if it can. It must not just try again with
the new tag. That is what the header is against.

A client whose line breaks while it saves does not know whether that was done. If it asks again, its own change can be what makes it a 412. With an
[`Idempotency`](/guides/twice/) around the route it gets the first answer instead.

## Not for a workflow

An execution has its own order, and nobody changes it behind its back. Take this for what your application keeps itself.
