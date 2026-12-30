//! An album with photos and videos, for forms with files.
//!
//! ```text
//! cargo run -p example-uploads
//! curl localhost:3000/photos -F title=Sea -F tags=blue -F tags=2027 -F file=@sea.png
//! curl localhost:3000/videos -F file=@waves.mp4
//! ```

#[cfg(test)]
mod tests;

use ranvier_http::{
    BodyLimit, Created, File, Multipart, OwnSite, Parts, Problem, Route, Routes, SafeHeaders,
    Server, State, terminated,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::fs;
use tokio::io::AsyncWriteExt;

/// Where the files are, and the number of the last one.
struct Album {
    directory: PathBuf,
    last: AtomicU32,
}

impl Album {
    fn new_id(&self) -> u32 {
        self.last.fetch_add(1, Ordering::Relaxed) + 1
    }
}

#[derive(Deserialize, JsonSchema)]
struct Photo {
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    /// A PNG or a JPEG.
    file: File,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
struct Added {
    id: u32,
    title: String,
    tags: Vec<String>,
    bytes: u64,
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

impl Drop for Half {
    fn drop(&mut self) {
        // Once it is whole, it has another name.
        _ = std::fs::remove_file(&self.0);
    }
}

fn broken(error: std::io::Error) -> Problem {
    eprintln!("the album cannot be written: {error}");
    Problem::new(500, "something went wrong")
}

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

/// The numbers go on after those that are there already.
fn last_id(directory: &Path) -> std::io::Result<u32> {
    let mut last = 0;
    for file in std::fs::read_dir(directory)? {
        let path = file?.path();
        let id = path.file_stem().and_then(|it| it.to_str()?.parse().ok());
        last = last.max(id.unwrap_or_default());
    }
    Ok(last)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = PathBuf::from("album");
    fs::create_dir_all(&directory).await?;
    let last = AtomicU32::new(last_id(&directory)?);
    let endpoint = routes().with_state(Arc::new(Album { directory, last }));
    let server = Server::bind(([127, 0, 0, 1], 3000), endpoint)?;
    Ok(server.run(terminated()).await?)
}
