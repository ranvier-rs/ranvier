---
title: Forms and file uploads
description: Read a form with files into a struct, stream large files as they arrive, and handle untrusted files safely
---

A browser sends a form with files as `multipart/form-data`. There are two ways to read one: all at once into a struct,
as with JSON, or part by part as it arrives, for files too large to keep in memory.

The example is a photo and video album.

```sh
cargo run -p example-uploads
curl localhost:3000/photos -F title=Sea -F tags=blue -F tags=2027 -F file=@sea.png
curl localhost:3000/videos -F file=@waves.mp4
```

## Reading into a struct

```rust title="examples/uploads/src/main.rs" items="Photo add_photo"
#[derive(Deserialize, JsonSchema)]
struct Photo {
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    /// A PNG or a JPEG.
    file: File,
}

async fn add_photo(
    State(album): State<Album>,
    Multipart(photo): Multipart<Photo>,
) -> Result<Created<Added>, Problem> {
    // Do not trust what the client says about a file.
    let ending = match &*photo.file.content {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, 0xff, ..] => "jpg",
        _ => return Err(Problem::new(422, "it is neither a PNG nor a JPEG")),
    };
    let id = album.new_id();
    let path = album.directory.join(format!("{id}.{ending}"));
    fs::write(path, &photo.file.content).await.map_err(broken)?;
    Ok(Created::new(Added {
        id,
        title: photo.title,
        tags: photo.tags,
        bytes: photo.file.content.len() as u64,
    }))
}
```

| In the form | In the struct |
|---|---|
| A file | `File`, with its content and what the client claims about it, such as its name and type. `Option<File>` if the file is optional. |
| A text field | Anything a [`Query`](/guides/http/#handlers-are-functions) accepts: a string, a number, a boolean, an enum variant. |
| A name that appears several times | A `Vec`. With `#[serde(default)]` it can be missing. |
| A JSON object | A nested struct. Clients generated from an OpenAPI document send objects this way. |

A part that does not fit the struct gets a 400 that names the part. You can wrap `Multipart` in `Valid`, as you can
`Json`.

The whole form is kept in memory, up to 2 MiB in total. A `BodyLimit` policy on a group sets a different limit. If you
raise it, consider how many such requests can arrive at the same time.

## Streaming large files

```rust title="examples/uploads/src/main.rs" items="Video add_video Half"
/// The fields of the form with a video. The handler reads the parts itself.
#[derive(JsonSchema)]
#[expect(dead_code, reason = "it is only for the contract")]
struct Video {
    file: File,
}

async fn add_video(
    State(album): State<Album>,
    mut form: Parts<Video>,
) -> Result<Created<Added>, Problem> {
    while let Some(mut part) = form.next().await? {
        if part.name() != "file" {
            continue;
        }
        let title = part.file_name().unwrap_or("a video").to_owned();
        let id = album.new_id();
        let half = Half(album.directory.join(format!("{id}.half")));
        let mut file = fs::File::create_new(&half.0).await.map_err(broken)?;
        let mut bytes = 0;
        // The client sends the next chunk only when there is room for it.
        while let Some(chunk) = part.chunk().await? {
            file.write_all(&chunk).await.map_err(broken)?;
            bytes += chunk.len() as u64;
        }
        file.sync_all().await.map_err(broken)?;
        let whole = album.directory.join(format!("{id}.video"));
        fs::rename(&half.0, whole).await.map_err(broken)?;
        let tags = Vec::new();
        return Ok(Created::new(Added {
            id,
            title,
            tags,
            bytes,
        }));
    }
    Err(Problem::new(400, "there is no video in the form"))
}

/// A file that is still incomplete. It is deleted no matter what ends the upload: an error,
/// a limit, or a client that disconnects, in which case the handler is dropped.
struct Half(PathBuf);
```

`next` returns the parts in the order the client sends them, and `chunk` returns the next piece of the current part
that has arrived. The client sends more only when there is room for it again (backpressure), so a slow disk slows the
upload down instead of filling memory. Whatever you do not read of a part is skipped.

The type parameter of `Parts<Video>` is used only for the contract. Parts arrive in the order the client chose: if you
need a field before the file, state in your documentation that it must come first, and reject the form if it does not.

A client can disconnect at any moment. The handler is then dropped at the `.await` where it is waiting, and none of the
code after it runs. Put cleanup in a `Drop` implementation, as `Half` does here.

## Limits

```rust title="examples/uploads/src/main.rs" items="routes"
fn routes() -> Routes<Album> {
    let photo = Route::new("/photos").refuses(422, "it is no picture");
    let photos = Routes::new()
        .post(photo, add_photo)
        .policy(BodyLimit(20 << 20))
        .recommended();
    // A gigabyte takes longer than the 30 seconds that `recommended` allows.
    let videos = Routes::new()
        .post("/videos", add_video)
        .policy(SafeHeaders::new())
        .policy(OwnSite::only())
        .policy(BodyLimit(1 << 30));
    Routes::new().nest("/", photos).nest("/", videos)
}
```

`recommended()` has a 30-second timeout for every request, and a large file takes longer. Give such a route its own
group without a `TimeLimit`. A client still cannot hold the connection open by staying silent: a client that sends
nothing for 30 seconds is disconnected.

A page on another site can make a browser send a form to your server, together with your site's cookies (cross-site
request forgery, CSRF). Unlike a JSON request, a form is sent without a CORS preflight request first. If you identify
users by cookies, the route must have an `OwnSite` policy. `recommended()` includes one.

## Untrusted file names and types

The name and the type of a file are only what the client claims. So:

- Never build a file path from the name. Give the file a name of your own, and store the client's name only as a string.
- If the format matters, check the content, as `add_photo` does. A crafted image can still attack the library that
  decodes it, so keep that library up to date.
- When you serve the file again, set your own `content-type`, and send `content-disposition: attachment` for everything
  that you do not display in a page. Otherwise an uploaded HTML page runs its scripts as if it were part of your site.
  Serving other people's files from a separate host is even safer.

## Processing the file in a workflow

If more work follows, such as a virus scan or resized copies of a picture, start a [workflow](/start/) once the file is
complete, with its storage location as the input. Do not put files in the journal: by default, a journal value can be
at most 1 MiB.
