use super::*;
use ranvier_http::{Body, Response, http};

/// An album of its own, which goes with the test.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> (Self, Arc<Album>) {
        let directory = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let last = AtomicU32::new(0);
        let album = Album {
            directory: directory.clone(),
            last,
        };
        (Self(directory), Arc::new(album))
    }

    fn files(&self) -> Vec<String> {
        let files = std::fs::read_dir(&self.0).unwrap();
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names.collect()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Sends parts, each with what is in its head after the name.
async fn send(album: &Arc<Album>, path: &str, parts: &[(&str, &[u8])], end: &str) -> Response {
    let mut form = Vec::new();
    for (head, content) in parts {
        form.extend(b"--b\r\ncontent-disposition: form-data; name=");
        form.extend(head.bytes().chain(*b"\r\n\r\n"));
        form.extend([content, &b"\r\n"[..]].concat());
    }
    form.extend(end.bytes());
    let request = http::Request::post(path);
    let request = request.header("content-type", "multipart/form-data; boundary=b");
    let endpoint = routes().with_state(album.clone());
    endpoint.ask(request.body(Body::from(form)).unwrap()).await
}

#[tokio::test]
async fn a_photo_is_what_it_is() {
    let (place, album) = Place::new("photos");
    let png = b"\x89PNG and so on";
    let parts: [(&str, &[u8]); 4] = [
        ("title", b"Sea"),
        ("tags", b"blue"),
        ("tags", b"2027"),
        ("file; filename=\"../sea.gif\"", png),
    ];
    let mut answer = send(&album, "/photos", &parts, "--b--").await;
    assert_eq!(answer.status(), 201);
    let added = answer.body_mut().read(1000).await.unwrap();
    let added: Added = serde_json::from_slice(&added).unwrap();
    let expected = Added {
        id: 1,
        title: "Sea".into(),
        tags: vec!["blue".into(), "2027".into()],
        bytes: 14,
    };
    assert_eq!(added, expected);
    assert_eq!(place.files(), ["1.png"]);
    let parts: [(&str, &[u8]); 2] = [
        ("title", b"Sea"),
        (
            "file; filename=a.png\r\ncontent-type: image/png",
            b"<script>",
        ),
    ];
    let answer = send(&album, "/photos", &parts, "--b--").await;
    assert_eq!(answer.status(), 422);
}

#[test]
fn nothing_is_written_over_after_a_restart() {
    let (place, album) = Place::new("restart");
    assert_eq!(last_id(&album.directory).unwrap(), 0);
    for file in ["9.png", "10.video", "11.half", "readme.txt"] {
        std::fs::write(album.directory.join(file), "").unwrap();
    }
    assert_eq!(last_id(&album.directory).unwrap(), 11);
    drop(place);
}

#[tokio::test]
async fn half_a_video_is_not_kept() {
    let (place, album) = Place::new("videos");
    let video: [(&str, &[u8]); 1] = [("file; filename=waves.mp4", &[7; 100_000])];
    let answer = send(&album, "/videos", &video, "").await;
    assert_eq!(answer.status(), 400);
    assert!(place.files().is_empty());
    let answer = send(&album, "/videos", &video, "--b--").await;
    assert_eq!(answer.status(), 201);
    assert_eq!(place.files(), ["2.video"]);
    let answer = send(&album, "/videos", &[], "--b--").await;
    assert_eq!(answer.status(), 400);
}
