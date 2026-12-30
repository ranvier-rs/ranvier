---
title: Forms and files
description: Reading a form with files into a type, taking large files while they arrive, and what not to believe
---

A browser sends a form with files as `multipart/form-data`. There are two ways to read one: into a type, as with JSON, or
part by part, for files that are too large for the memory.

The example is an album.

```sh
cargo run -p example-uploads
curl localhost:3000/photos -F title=Sea -F tags=blue -F tags=2027 -F file=@sea.png
curl localhost:3000/videos -F file=@waves.mp4
```

## Into a type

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
    // What the client says about a file is not always so.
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

| In the form | In the type |
|---|---|
| A file | `File`, with its content and what the client says about it. `Option<File>` if nobody has to choose one. |
| A text | What a [`Query`](/guides/http/#a-handler-is-a-function) can have too: a text, a number, `true`, a word of an enum. |
| A name that is there several times | A `Vec`. With `#[serde(default)]` it can be missing. |
| A JSON object | Another struct. This is how clients that are made of an OpenAPI document send one. |

What does not fit is a 400 that says which part. `Valid` can be around it, as around `Json`.

All of it is in memory, up to 2 MiB together. `BodyLimit` around a group sets another limit. If it is large, think of how
many of these can come at once.

## While it arrives

```rust title="examples/uploads/src/main.rs" items="Video add_video Half"
/// What is in the form with a video. The handler reads the parts itself.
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
        // The client sends the next chunk only when there is room for it again.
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

/// A file that is not whole yet. It is deleted whatever ends the upload: an error, a limit,
/// or a client that goes away, for whom the handler is dropped where it waits.
struct Half(PathBuf);
```

`next` gives the parts as the client sends them, and `chunk` what has arrived of one. The client sends more only when there is
room again, so that a slow disk slows it down and does not fill the memory. What you do not read of a part is skipped.

The type is for the contract only. The parts come in the order that the client chose: if you need a field before the file, say in
your documentation that it has to come first, and refuse the form if it does not.

A client may go away at any moment. Then the handler is dropped where it waits, and nothing after that is done. What has to
be tidied up belongs in a `Drop`, like `Half` here.

## Limits

```rust title="examples/uploads/src/main.rs" items="routes"
fn routes() -> Routes<Album> {
    let photo = Route::new("/photos").refuses(422, "it is no picture");
    let photos = Routes::new()
        .post(photo, add_photo)
        .policy(BodyLimit(20 << 20))
        .recommended();
    // A gigabyte takes longer than the 30 seconds that `recommended` gives.
    let videos = Routes::new()
        .post("/videos", add_video)
        .policy(SafeHeaders::new())
        .policy(OwnSite::only())
        .policy(BodyLimit(1 << 30));
    Routes::new().nest("/", photos).nest("/", videos)
}
```

`recommended()` ends everything after 30 seconds, and a large file takes longer. Give such a route its own group, without
a limit for the time. Nobody can keep it open by saying nothing: a client that sends nothing for 30 seconds is cut off.

A page of another site can make a browser send a form to you, together with the cookies of your site. Unlike with JSON, the browser
does not ask first. If cookies say who asks, there has to be an `OwnSite` around the route. `recommended()` has one.

## What not to believe

The name and the type of a file are what the client says. So:

- Never make a path of the name. Give the file a name of your own, and keep that of the client as a text.
- Look at the content if it matters what it is, as `add_photo` does. An image can still be made to harm the program that reads
  it: keep that one up to date.
- When you hand it out again, send your own `content-type`, and `content-disposition: attachment` for everything that you do
  not show in a page. Otherwise an uploaded page runs its scripts as if it were yours. A host of its own for the files of
  others is better still.

## A workflow for the file

If more follows, such as a check for viruses or other sizes of a picture, start a [workflow](/start/) once the file is whole,
with its place as the input. A journal is no place for files: a value has 1 MiB at most.
