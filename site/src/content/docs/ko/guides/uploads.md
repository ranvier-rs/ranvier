---
translates: fe1c79201a3d61dbf868fca41230dfc6d8ab7c59
title: 폼과 파일 업로드
description: 파일이 있는 폼을 struct로 읽고, 큰 파일을 도착하는 대로 스트리밍하고, 믿을 수 없는 파일을 안전하게 다룹니다
---

브라우저는 파일이 있는 폼을 `multipart/form-data`로 보냅니다. 읽는 방법은 두 가지입니다. JSON처럼 struct로 한 번에 읽거나,
메모리에 담기에 너무 큰 파일이라면 도착하는 대로 파트(part)마다 읽습니다.

예제는 사진과 동영상을 올리는 앨범입니다.

```sh
cargo run -p example-uploads
curl localhost:3000/photos -F title=Sea -F tags=blue -F tags=2027 -F file=@sea.png
curl localhost:3000/videos -F file=@waves.mp4
```

## struct로 읽기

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

| 폼에 있는 것 | struct에서는 |
|---|---|
| 파일 | `File`. 내용과 함께, 이름과 형식처럼 클라이언트가 그 파일에 대해 주장하는 정보가 담깁니다. 파일이 선택 사항이면 `Option<File>` |
| 텍스트 필드 | [`Query`](/ko/guides/http/#핸들러는-함수입니다)가 받을 수 있는 것과 같습니다. 문자열, 숫자, 불리언, enum 배리언트 |
| 여러 번 나오는 이름 | `Vec`. `#[serde(default)]`가 있으면 없어도 됩니다 |
| JSON 객체 | 중첩된 struct. OpenAPI 문서로 생성한 클라이언트는 객체를 이렇게 보냅니다 |

struct에 맞지 않는 파트가 있으면 그 파트의 이름을 밝힌 400 응답이 반환됩니다. `Json`과 마찬가지로 `Multipart`도 `Valid`로
감쌀 수 있습니다.

폼 전체가 메모리에 담기고, 합해서 2 MiB까지입니다. 그룹에 `BodyLimit` 정책을 두면 한도를 바꿀 수 있습니다. 한도를 크게 잡을
때는 이런 요청이 동시에 몇 개나 들어올 수 있는지 생각하세요.

## 큰 파일 스트리밍하기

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

`next`는 클라이언트가 보내는 순서대로 파트를 반환하고, `chunk`는 현재 파트에서 새로 도착한 조각을 반환합니다. 받을 자리가
다시 생겨야 클라이언트가 더 보내므로(백프레셔), 디스크가 느리면 메모리가 차는 대신 업로드가 느려집니다. 파트에서 읽지 않은
부분은 건너뜁니다.

`Parts<Video>`의 타입 매개변수는 계약에만 쓰입니다. 파트는 클라이언트가 정한 순서로 도착합니다. 파일보다 먼저 받아야 할 필드가
있다면 API 문서에 그 필드가 먼저 와야 한다고 적고, 그렇지 않은 폼은 거부하세요.

클라이언트는 언제든 연결을 끊을 수 있습니다. 그러면 핸들러는 기다리던 `.await` 지점에서 drop되고, 그 뒤의 코드는 실행되지
않습니다. 정리 작업은 여기의 `Half`처럼 `Drop` 구현에 두세요.

## 한도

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

`recommended()`는 모든 요청에 30초의 타임아웃을 두는데, 큰 파일은 더 오래 걸립니다. 그런 라우트는 `TimeLimit`이 없는 별도의
그룹에 두세요. 그래도 아무것도 보내지 않으면서 연결을 붙잡아 둘 수는 없습니다. 30초 동안 아무것도 보내지 않는 클라이언트는
연결이 끊깁니다.

다른 사이트의 페이지가 브라우저를 시켜 여러분의 서버로 폼을 보낼 수 있고, 이때 여러분 사이트의 쿠키도 함께 전송됩니다(사이트 간
요청 위조, CSRF). JSON 요청과 달리 폼은 CORS 사전 요청(preflight) 없이 바로 전송됩니다. 쿠키로 사용자를 식별한다면 그 라우트에
반드시 `OwnSite` 정책이 있어야 합니다. `recommended()`에는 들어 있습니다.

## 믿을 수 없는 파일 이름과 형식

파일의 이름과 형식은 클라이언트가 주장하는 것일 뿐입니다. 그러므로 다음을 지키세요.

- 그 이름으로 파일 경로를 만들지 마세요. 파일에는 직접 정한 이름을 붙이고, 클라이언트가 보낸 이름은 문자열로만 저장하세요.
- 형식이 중요하다면 `add_photo`처럼 내용을 검사하세요. 그래도 조작된 이미지가 그것을 디코딩하는 라이브러리를 공격할 수
  있으니, 그 라이브러리를 최신으로 유지하세요.
- 파일을 다시 내보낼 때는 `content-type`을 직접 정하고, 페이지에 표시하지 않는 파일에는 모두 `content-disposition: attachment`를
  붙이세요. 그러지 않으면 업로드된 HTML 페이지의 스크립트가 여러분 사이트의 일부처럼 실행됩니다. 다른 사람이 올린 파일을 별도의
  호스트에서 제공하면 더 안전합니다.

## 워크플로로 파일 처리하기

바이러스 검사나 사진의 크기별 사본 만들기처럼 이어서 할 일이 있다면, 파일을 다 받은 뒤 그 저장 위치를 입력으로
[워크플로](/ko/start/)를 시작하세요. 파일을 저널에 넣지 마세요. 저널의 값 하나는 기본적으로 1 MiB까지입니다.
