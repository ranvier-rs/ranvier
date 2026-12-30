use super::*;
use bytes::Bytes;
use std::fmt::Write as _;
use std::sync::Mutex;

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
struct Size {
    width: u32,
    height: u32,
}

#[derive(Debug, Deserialize, JsonSchema, PartialEq)]
struct Photo {
    title: String,
    file: File,
    #[serde(default)]
    more: Vec<File>,
    cover: Option<File>,
    stars: Option<u8>,
    size: Option<Size>,
    #[serde(default)]
    sizes: Vec<Size>,
}

const KIND: &str = "multipart/form-data; boundary=b";

/// Parts: what is in their head, and their content.
fn form(parts: &[(&str, &str)]) -> String {
    let mut form = String::new();
    for (head, content) in parts {
        let begin = "--b\r\nContent-Disposition: form-data; ";
        write!(form, "{begin}{head}\r\n\r\n{content}\r\n").unwrap();
    }
    form + "--b--\r\n"
}

async fn send(routes: Routes<()>, kind: &str, body: impl Into<Body>) -> (u16, String) {
    let request = http::Request::post("/").header("content-type", kind);
    let endpoint = Endpoint::from(routes);
    let mut answer = endpoint.ask(request.body(body.into()).unwrap()).await;
    let said = answer.body_mut().read(1 << 20).await.unwrap();
    (
        answer.status().as_u16(),
        String::from_utf8(said.to_vec()).unwrap(),
    )
}

/// What the handler gets of a form, or the answer.
async fn read(kind: &str, body: impl Into<Body>) -> Result<Photo, (u16, String)> {
    let got = Arc::new(Mutex::new(None));
    let keep = got.clone();
    let routes = Routes::new().post("/", move |Multipart(photo): Multipart<Photo>| {
        let keep = keep.clone();
        async move {
            *keep.lock().unwrap() = Some(photo);
            NoContent
        }
    });
    let answer = send(routes, kind, body).await;
    got.lock().unwrap().take().ok_or(answer)
}

fn file(name: &str, media_type: Option<&str>, content: &'static str) -> File {
    File {
        name: Some(name.into()),
        media_type: media_type.map(Into::into),
        content: content.into(),
    }
}

#[tokio::test]
async fn htt_038_a_form_is_read_into_its_type() {
    let sent = form(&[
        ("name=title", "바다"),
        (
            "name=\"file\"; filename=\"a \\\"b\\\"; c.png\"\r\nContent-Type: image/png",
            "\r\n--\r\n--",
        ),
        ("name=more; filename=1", "one"),
        ("name=\"stars\"", "5"),
        ("name=\"more\"; filename=\"C:\\2\"", "two"),
        ("name=\"unknown\"", "?"),
        // A browser sends this if no file is chosen.
        (
            "name=\"cover\"; filename=\"\"\r\nContent-Type: application/octet-stream",
            "",
        ),
        (
            "name=\"size\"\r\ncontent-type: application/json",
            r#"{"width":2,"height":3}"#,
        ),
        ("name=\"sizes\"", r#"{"width":4,"height":5}"#),
        ("name=\"sizes\"", r#"{"width":6,"height":7}"#),
    ]);
    let size = |width, height| Size { width, height };
    let whole = Photo {
        title: "바다".into(),
        file: file("a \"b\"; c.png", Some("image/png"), "\r\n--\r\n--"),
        more: vec![file("1", None, "one"), file("C:\\2", None, "two")],
        cover: None,
        stars: Some(5),
        size: Some(size(2, 3)),
        sizes: vec![size(4, 5), size(6, 7)],
    };
    for kind in [
        KIND,
        "Multipart/Form-Data; charset=utf-8; boundary=\"b\"",
        "multipart/form-data;BOUNDARY=b ; x=y",
    ] {
        assert_eq!(
            read(kind, sent.clone()).await.as_ref(),
            Ok(&whole),
            "{kind}"
        );
    }
    // What is before the first line and after the last one is for nobody.
    let around = format!("hello\r\n{sent}goodbye");
    assert_eq!(read(KIND, around).await.unwrap(), whole);
    // Only a file without a name and without content is one that nobody has chosen.
    let sent = form(&[
        ("name=title", ""),
        ("name=file; filename=\"\"", "x"),
        ("name=cover; filename=a", ""),
    ]);
    let read_of = read(KIND, sent).await.unwrap();
    assert_eq!(read_of.title, "");
    assert_eq!(read_of.file, file("", None, "x"));
    assert_eq!(read_of.cover, Some(file("a", None, "")));
    // A field can be read as a file, and what is not a text only as one.
    let sent = form(&[("name=title", "t"), ("name=file", "text")]);
    assert_eq!(read(KIND, sent).await.unwrap().file, File::new("text"));
    let bytes = form(&[("name=title", "t"), ("name=file", "?")]).into_bytes();
    let bytes: Vec<u8> = bytes
        .iter()
        .map(|it| if *it == b'?' { 0xff } else { *it })
        .collect();
    assert_eq!(
        read(KIND, bytes).await.unwrap().file,
        File::new([0xff].to_vec())
    );
}

#[tokio::test]
async fn htt_038_what_does_not_fit_is_refused() {
    let good = ("name=file; filename=f", "x");
    let title = ("name=title", "t");
    for (parts, why) in [
        (vec![title], "missing field `file`"),
        (
            vec![good, title, title],
            "title: it is there more than once",
        ),
        (
            vec![good, ("name=title; filename=f", "t")],
            "title: it is a file, or not UTF-8",
        ),
        (
            vec![good, title, ("name=stars", "x")],
            "stars: it is not a whole number",
        ),
        (
            vec![good, title, ("name=size", "{}")],
            "size: missing field `width`",
        ),
        (vec![good, title, ("name=size", "2 x 3")], "size: "),
        (
            vec![good, title, ("name=size", r#"{"width":2,"height":3} 4"#)],
            "size: trailing characters",
        ),
    ] {
        let (status, said) = read(KIND, form(&parts)).await.unwrap_err();
        assert_eq!(status, 400, "{said}");
        assert!(
            said.contains(&format!("the form is not what is expected: {why}")),
            "{said}"
        );
    }
    let whole = form(&[good, title]);
    for (kind, body, status, why) in [
        (
            "text/plain; boundary=b",
            &*whole,
            415,
            "has to be multipart/form-data",
        ),
        (
            "multipart/mixed; boundary=b",
            &whole,
            415,
            "has to be multipart/form-data",
        ),
        (
            "multipart/form-data",
            &whole,
            400,
            "nobody has said what is between",
        ),
        (
            "multipart/form-data; boundary=",
            &whole,
            400,
            "nobody has said what is between",
        ),
        (
            "multipart/form-data; boundary=\"b",
            &whole,
            400,
            "nobody has said what is between",
        ),
        (KIND, &whole[..whole.len() - 4], 400, "the form breaks off"),
        (KIND, &whole[..20], 400, "the form breaks off"),
        (KIND, "", 400, "the form breaks off"),
        (
            KIND,
            "--b\r\n\r\nx\r\n--b--",
            400,
            "does not say what it is",
        ),
        (
            KIND,
            "--bc\r\nContent-Disposition: form-data; name=a\r\n\r\nx\r\n--b--",
            400,
            "does not",
        ),
        (
            KIND,
            "--b\r\nContent-Disposition: attachment; name=a\r\n\r\nx\r\n--b--",
            400,
            "does not",
        ),
        (
            KIND,
            "--b\r\nContent-Disposition: form-data; filename=a\r\n\r\nx\r\n--b--",
            400,
            "does not",
        ),
        (KIND, "--b\r\nno header\r\n\r\nx\r\n--b--", 400, "does not"),
    ] {
        let (said_status, said) = read(kind, body.to_owned()).await.unwrap_err();
        assert_eq!(said_status, status, "{kind} {body}: {said}");
        assert!(said.contains(why), "{said}");
    }
    // Another kind of body has no files.
    let file = serde_json::from_str::<File>("\"x\"")
        .unwrap_err()
        .to_string();
    assert!(
        file.contains("a file, which only a form can have"),
        "{file}"
    );
    assert!(serde_json::from_str::<File>("null").is_err());
}

#[tokio::test]
async fn htt_038_a_form_has_a_limit() {
    let parts = |count| vec![("name=more; filename=f", "x"); count];
    let whole = |mut parts: Vec<(&'static str, &'static str)>| {
        parts.extend([("name=title", "t"), ("name=file; filename=f", "x")]);
        form(&parts)
    };
    assert_eq!(read(KIND, whole(parts(998))).await.unwrap().more.len(), 998);
    let too_large = |answer: Result<Photo, (u16, String)>| {
        let (status, said) = answer.unwrap_err();
        assert_eq!(status, 413);
        assert!(said.contains("the body is too large"), "{said}");
    };
    too_large(read(KIND, whole(parts(999))).await);
    // The whole of it, also if nobody has said how much comes.
    let large = form(&[("name=title", &"x".repeat(2 << 20))]);
    too_large(read(KIND, large.clone()).await);
    let bytes = http_body_util::StreamBody::new(slices(large.into(), 50_000));
    too_large(read(KIND, Body::new(bytes)).await);
    // It may be as large as that.
    let sent = form(&[("name=title", "t"), ("name=file", "x")]);
    for (limit, status) in [(sent.len(), 204), (sent.len() - 1, 413)] {
        let routes = Routes::new().post("/", async |_: Multipart<Photo>| NoContent);
        let answer = send(routes.policy(BodyLimit(limit)), KIND, sent.clone()).await;
        assert_eq!(answer.0, status, "{limit}");
    }
    // What is said about a part, however much the application allows.
    let head = format!("name=title\r\nx: {}", "x".repeat(16 << 10));
    let routes = || {
        let routes = Routes::new().post("/", async |_: Multipart<Photo>| NoContent);
        routes.policy(BodyLimit(1 << 30))
    };
    let (status, _) = send(routes(), KIND, form(&[(&*head, "t")])).await;
    assert_eq!(status, 413);
    let never = Body::new(http_body_util::StreamBody::new(slices(
        "--b\r\nx".repeat(1 << 16).into(),
        9,
    )));
    let (status, _) = send(routes(), KIND, never).await;
    assert_eq!(status, 413);
}

/// The bytes in frames of this size.
fn slices(
    bytes: Bytes,
    size: usize,
) -> impl futures_util::Stream<Item = Result<http_body::Frame<Bytes>, BodyError>> {
    let starts = (0..bytes.len()).step_by(size);
    let slices = starts.map(move |at| bytes.slice(at..bytes.len().min(at + size)));
    futures_util::stream::iter(
        slices
            .map(|it| Ok(http_body::Frame::data(it)))
            .collect::<Vec<_>>(),
    )
}

/// Every part as it is, with the same answer wherever the network cuts the form, and the same
/// that `multer` gives.
#[tokio::test]
async fn htt_039_the_parts_are_the_same_however_they_arrive() {
    let odd = "\r\n--\r\n-\r\r\n\r\n--\r\n--c\r\n --b\r\n";
    let sent = form(&[
        ("name=a", ""),
        ("name=\"b c\"; filename=\"\"", odd),
        ("name=d; filename=é\r\nContent-Type: image/png", "x"),
        ("name=e", "\r\n"),
    ]);
    let mut borrowed = multer::Multipart::new(
        futures_util::stream::iter([Ok::<_, BodyError>(sent.clone())]),
        "b",
    );
    let mut expected = Vec::new();
    while let Some(field) = borrowed.next_field().await.unwrap() {
        let name = field.name().unwrap().to_owned();
        let file = field.file_name().map(str::to_owned);
        let kind = field.content_type().map(ToString::to_string);
        expected.push(format!(
            "{name:?} {file:?} {kind:?} {:?}",
            field.bytes().await.unwrap()
        ));
    }
    assert_eq!(expected.len(), 4);
    let sent = Bytes::from(sent);
    for size in 1..=sent.len() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let keep = got.clone();
        let routes = Routes::new().post("/", move |mut form: Parts<Photo>| {
            let keep = keep.clone();
            async move {
                while let Some(mut part) = form.next().await? {
                    let mut content = Vec::new();
                    while let Some(chunk) = part.chunk().await? {
                        assert!(!chunk.is_empty());
                        content.extend(chunk);
                    }
                    let content = Bytes::from(content);
                    let (name, file) = (part.name(), part.file_name());
                    let said = format!("{name:?} {file:?} {:?} {content:?}", part.media_type());
                    keep.lock().unwrap().push(said);
                }
                assert!(form.next().await?.is_none());
                Ok::<_, BodyError>(NoContent)
            }
        });
        let body = http_body_util::StreamBody::new(slices(sent.clone(), size));
        let (status, said) = send(routes, KIND, Body::new(body)).await;
        assert_eq!(status, 204, "{size}: {said}");
        assert_eq!(*got.lock().unwrap(), expected, "{size}");
    }
}

#[tokio::test(start_paused = true)]
async fn htt_039_parts_arrive_one_after_another() {
    let (to, mut from) = tokio::sync::mpsc::channel(1);
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let routes = Routes::new().post("/", move |mut form: Parts<Photo>| {
        let tell = tell.clone();
        async move {
            let mut part = form.next().await?.unwrap();
            tell.send(part.chunk().await?).unwrap();
            // The rest of the first one is skipped.
            let mut second = form.next().await?.unwrap();
            tell.send(Some(second.name().to_owned().into())).unwrap();
            let small = second.read(3).await;
            tell.send(Some(small.unwrap_err().to_string().into()))
                .unwrap();
            form.next().await?;
            Ok::<_, BodyError>(NoContent)
        }
    });
    let frames = futures_util::stream::poll_fn(move |cx| from.poll_recv(cx));
    let body = Body::new(http_body_util::StreamBody::new(frames));
    let asked = tokio::spawn(async move { send(routes, KIND, body).await });
    let send = async |text: &str| {
        let frame = http_body::Frame::data(Bytes::from(text.to_owned()));
        to.send(Ok::<_, BodyError>(frame)).await.unwrap();
    };
    send("--b\r\nContent-Disposition: form-data; name=a\r\n\r\nwhat comes ").await;
    // It is there before the part has ended.
    let first = told.recv().await.unwrap().unwrap();
    assert!(
        b"what comes ".starts_with(&first) && !first.is_empty(),
        "{first:?}"
    );
    send("later\r\n--b\r\nContent-Disposition: form-data; name=b\r\n\r\nlong").await;
    assert_eq!(told.recv().await.unwrap().unwrap(), "b");
    send("\r\n--b\r\n").await;
    assert_eq!(told.recv().await.unwrap().unwrap(), "the body is too large");
    // Then nothing comes for 30 seconds.
    let begun = tokio::time::Instant::now();
    let (status, said) = asked.await.unwrap();
    assert_eq!(status, 408, "{said}");
    assert_eq!(begun.elapsed(), Duration::from_secs(30));
}

#[tokio::test]
async fn htt_039_a_part_as_large_as_it_may_be() {
    let read = |limit| async move {
        let routes = Routes::new().post("/", move |mut form: Parts<Photo>| async move {
            let mut part = form.next().await?.unwrap();
            let text = part.read(limit).await?;
            Ok::<_, BodyError>(String::from_utf8(text.to_vec()).unwrap())
        });
        send(routes, KIND, form(&[("name=title", "long")])).await
    };
    assert_eq!(read(4).await, (200, "long".to_owned()));
    assert_eq!(read(3).await.0, 413);
}

/// However large a file is, there is never more of it in memory than what came last.
#[tokio::test]
async fn htt_039_a_large_file_is_not_kept() {
    let sent = form(&[("name=file; filename=f", &"x\r\n--".repeat(1 << 20))]);
    let length = sent.len();
    let routes = Routes::new().post("/", move |mut form: Parts<Photo>| async move {
        let (mut read, mut largest) = (0, 0);
        while let Some(mut part) = form.next().await? {
            while let Some(chunk) = part.chunk().await? {
                read += chunk.len();
                largest = largest.max(chunk.len());
            }
        }
        assert!(length - read < 100 && largest < 1100, "{read} {largest}");
        Ok::<_, BodyError>(NoContent)
    });
    let routes = routes.policy(BodyLimit(1 << 30));
    let body = http_body_util::StreamBody::new(slices(sent.into(), 1024));
    assert_eq!(send(routes, KIND, Body::new(body)).await.0, 204);
}

#[test]
fn htt_015_a_form_is_in_the_contract() {
    let routes: Routes<()> = Routes::new()
        .post("/a", async |_: Multipart<Photo>| NoContent)
        .post("/b", async |_: Parts<Photo>| NoContent);
    let contracts = routes.contracts();
    assert_eq!(contracts[0].body, contracts[1].body);
    let body = contracts[0].body.as_ref().unwrap();
    assert_eq!(body.media_type, "multipart/form-data");
    let schema = &body.schema.as_ref().unwrap().schema;
    assert_eq!(schema["properties"]["file"]["format"], "binary");
    assert_eq!(schema["required"], serde_json::json!(["title", "file"]));
    let statuses = contracts[0].answers.iter().filter_map(|it| it.status);
    let statuses: Vec<_> = statuses.map(|status| status.as_u16()).collect();
    assert_eq!(statuses, [400, 408, 413, 415, 204]);
}

#[test]
#[should_panic(expected = "POST /a reads a form without the names in it")]
fn htt_038_a_form_is_an_object() {
    let routes: Routes<()> = Routes::new().post("/a", async |_: Multipart<Vec<File>>| NoContent);
    routes.contracts();
}
