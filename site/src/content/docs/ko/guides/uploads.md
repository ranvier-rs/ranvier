---
translates: c111c134fbefd4b3da1fab8869e97fc667de72d5
title: 폼과 파일
description: 파일이 있는 폼을 타입으로 읽기, 큰 파일을 도착하는 대로 받기, 그리고 믿지 말아야 할 것
---

브라우저는 파일이 있는 폼을 `multipart/form-data`로 보냅니다. 읽는 방법은 둘입니다. JSON처럼 타입으로 한 번에 읽거나,
메모리에 담기에 큰 파일이면 부분마다 나누어 읽습니다.

예제는 사진첩입니다.

```sh
cargo run -p example-uploads
curl localhost:3000/photos -F title=Sea -F tags=blue -F tags=2027 -F file=@sea.png
curl localhost:3000/videos -F file=@waves.mp4
```

## 타입으로 읽는다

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

| 폼에 있는 것 | 타입에서는 |
|---|---|
| 파일 | `File`. 내용과, 클라이언트가 그 파일에 대해 한 말이 있다. 고르지 않아도 되면 `Option<File>` |
| 글 | [`Query`](/ko/guides/http/#handler는-함수다)에 쓸 수 있는 것과 같다. 글, 숫자, `true`, enum의 낱말 |
| 여러 번 나오는 이름 | `Vec`. `#[serde(default)]`가 있으면 없어도 된다 |
| JSON 객체 | 다른 struct. OpenAPI 문서로 만든 클라이언트가 객체를 이렇게 보낸다 |

맞지 않으면 400이고, 어느 부분인지 말합니다. `Json`에서처럼 `Valid`로 감쌀 수 있습니다.

모두 메모리에 담기고, 합해서 2 MiB까지입니다. 한도를 바꾸려면 묶음에 `BodyLimit`를 두릅니다. 크게 잡을 때는 이런 요청이
한꺼번에 몇 개나 올 수 있는지 생각하세요.

## 도착하는 대로 받는다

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

`next`는 클라이언트가 보내는 차례대로 부분을 주고, `chunk`는 그 부분에서 지금까지 도착한 것을 줍니다. 자리가 다시 나야
클라이언트가 더 보내므로, 디스크가 느리면 메모리가 차는 것이 아니라 업로드가 느려집니다. 읽지 않은 부분은 건너뜁니다.

이 타입은 계약에만 쓰입니다. 부분은 클라이언트가 정한 차례로 옵니다. 파일보다 먼저 있어야 할 필드가 있으면 API 문서에 그렇게
적고, 그렇지 않은 폼은 거절하세요.

클라이언트는 언제든 사라질 수 있습니다. 그러면 handler는 기다리던 자리에서 버려지고, 그 뒤의 코드는 실행되지 않습니다. 치워야 할
것은 여기의 `Half`처럼 `Drop`에 두세요.

## 한도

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

`recommended()`는 30초가 지나면 무엇이든 끝내는데, 큰 파일은 더 오래 걸립니다. 그런 경로는 시간 제한이 없는 묶음에 따로
두세요. 아무것도 보내지 않으면서 연결을 붙들고 있을 수는 없습니다. 30초 동안 아무것도 보내지 않는 클라이언트는 끊깁니다.

다른 사이트의 화면이 브라우저를 시켜 이쪽으로 폼을 보낼 수 있고, 이때 이 사이트의 cookie도 함께 옵니다. JSON과 달리 브라우저가 먼저
물어보지 않습니다. 누가 요청했는지를 cookie로 안다면 그 경로에 반드시 `OwnSite`가 있어야 합니다. `recommended()`에는 들어
있습니다.

## 믿지 말아야 할 것

파일의 이름과 타입은 클라이언트가 한 말입니다. 그러므로:

- 그 이름으로 경로를 만들지 마세요. 파일에는 직접 정한 이름을 주고, 클라이언트가 준 이름은 글로만 간직하세요.
- 무엇인지가 중요하면 `add_photo`처럼 내용을 보세요. 그래도 이미지는 그것을 읽는 프로그램을 해치도록 만들어질 수 있으니, 그
  프로그램을 최신으로 유지하세요.
- 다시 내보낼 때는 `content-type`을 직접 정하고, 화면에 보여 주지 않는 것에는 모두 `content-disposition: attachment`를
  붙이세요. 그러지 않으면 올라온 HTML의 스크립트가 이 사이트의 것처럼 실행됩니다. 남이 올린 파일에 호스트를 따로 두면 더
  좋습니다.

## 파일 다음에 이어지는 일

바이러스 검사나 다른 크기의 사진 만들기처럼 할 일이 더 있으면, 파일이 다 온 뒤에 그 자리를 입력으로 [워크플로](/ko/start/)를
시작하세요. 저널은 파일을 두는 곳이 아닙니다. 값 하나는 1 MiB까지입니다.
