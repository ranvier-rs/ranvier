---
title: Preventing lost updates with ETags
description: Keep one user's save from silently overwriting another's, and avoid sending clients what they already have
---

Ann and Bob open the same page. Ann changes a line and saves. Then Bob saves too, and Ann's change is gone, although
nobody did anything wrong. This is called a lost update. HTTP has headers to prevent it: a response specifies which
version it shows (`etag`), and a change specifies which version it is based on (`if-match`).

```sh
cargo run -p example-wiki
curl -i localhost:3000/pages -H 'content-type: application/json' -d '{"text": "Tea"}'
curl -i -X PUT localhost:3000/pages/1 -H 'if-match: "1"' -H 'content-type: application/json' -d '{"text": "Tea and milk"}'
```

If you send the `PUT` again, the response is a 412: version 1 no longer exists.

## Returning the version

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

An `ETag` returned before the response body specifies which version the response shows. Use a version number that
every change increments, such as a column of the table. The time of the last change also works, if two changes can never
have the same time. For data that has neither, `ETag::of_value(&value)` makes a hash of the value. The value must not
contain a `HashSet`, because its order differs each time.

The tag must change whenever the response changes. If a page also shows its owner's name, changing the name must
increment the page's version, or the owner's version must be part of the tag:
`ETag::of(format!("{}-{}", page.version, owner.version))`.

## Not sending what the client already has

A client that requests the page again sends the tag it already has in `if-none-match`. If the tag is still current, the
response is a 304 without a body. You need no code for this, and browsers do it on their own, also with `fetch`: the
script receives the response it had before.

The handler still runs, so this saves network traffic, not database work.

A 304 is useful only if somebody has stored the response. Unless you set another `cache-control`, only the client that
made the request may store it, and it must check with the server each time it uses it.

## Rejecting changes based on an old version

```rust title="examples/wiki/src/main.rs" items="change"
async fn change(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
    seen: IfMatch,
    Json(new): Json<Page>,
) -> Result<(ETag, NoContent), Problem> {
    // Nobody else can change the page between the check and the update.
    let mut pages = wiki.pages();
    let (version, page) = pages.get_mut(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    seen.is(&ETag::of(*version))?;
    *version += 1;
    *page = new;
    Ok((ETag::of(*version), NoContent))
}
```

A handler that takes an `IfMatch` is called only if the client specifies the version it has seen; otherwise the
response is a 428. `is` compares that version with the current one, and returns a 412 if somebody else saved first.

**Compare and change in one step.** The example holds its lock for both. In a database, make the version a condition of
the update:

```sql
UPDATE pages SET text = $1, version = version + 1 WHERE id = $2 AND version = $3
```

`seen.version::<i32>()?` is the `$3`. If no row was updated, respond with `IfMatch::changed()`, or with a 404 if the
page does not exist at all. Reading first and updating afterwards is not enough: somebody else can save in between.

## Handling a 412

The client fetches the page again and shows both versions to the user, or merges them itself if it can. It must not
simply resend its change with the new tag: that is exactly the overwrite the header prevents.

A client whose connection drops while saving does not know whether the save succeeded. If it retries, its own earlier
change can cause the 412. With [`Idempotency`](/guides/twice/) on the route, it gets the first response instead.

## Workflows do not need this

The changes to an execution happen in a single order, and nothing changes it behind the workflow's back. Use ETags for
data that your application stores itself.
