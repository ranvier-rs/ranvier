//! Forms with files: `multipart/form-data`, RFC 7578.

use crate::body::{BodyError, NEXT_PART, Why};
use crate::contract::{Content, Contract, TypeSchema};
use crate::extract::{limit, refuse};
use crate::params::{Value, read_form};
use crate::{Body, FromRequest, Reply, Request, Response};
use bytes::{Buf, Bytes, BytesMut};
use http::header::CONTENT_TYPE;
use http_body_util::{BodyExt, Limited};
use memchr::memmem::find;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Deserialize, DeserializeOwned, Deserializer, Visitor};
use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

/// The most that may be before the content of a part.
const HEAD: usize = 16 << 10;
/// The most parts that are read into a value.
const MOST: usize = 1000;
/// The longest line between two parts, as the RFC has it.
const LONGEST: usize = 70;

/// A form with files, read into an object with its names.
///
/// A part with a file is a [`File`]. An object is read as JSON, a name that is there
/// several times fills a list, and everything else is read like a [`Query`](crate::Query).
/// A file that nobody has chosen is nothing for an `Option`. What does not fit is a 400.
///
/// All of it is in memory, up to 2 MiB or the [`BodyLimit`](crate::BodyLimit), and up to
/// 1000 parts. Take [`Parts`] for something larger.
///
/// Every page can make a browser send a form here, with the cookies of this site. If
/// cookies say who asks, put [`OwnSite`](crate::OwnSite) around the route.
///
/// ```
/// use ranvier_http::{File, Multipart, NoContent, Routes};
/// use schemars::JsonSchema;
/// use serde::Deserialize;
///
/// #[derive(Deserialize, JsonSchema)]
/// struct Photo {
///     title: String,
///     file: File,
/// }
///
/// async fn upload(Multipart(photo): Multipart<Photo>) -> NoContent {
///     println!("{}: {} bytes", photo.title, photo.file.content.len());
///     NoContent
/// }
///
/// let routes: Routes<()> = Routes::new().post("/photos", upload);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Multipart<T>(pub T);

impl<S: Send + Sync, T> FromRequest<S> for Multipart<T>
where
    T: DeserializeOwned + JsonSchema + Send + 'static,
{
    fn describe(contract: &mut Contract) {
        <Parts<T> as FromRequest<S>>::describe(contract);
    }

    async fn from_request(request: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        let mut parts = Parts::<T>::from_request(request, state).await?;
        let mut values = Vec::new();
        while let Some(mut part) = parts.next().await.map_err(Reply::into_response)? {
            let content = part.read(usize::MAX).await;
            let content = content.map_err(Reply::into_response)?;
            // What a browser sends for a file that was not chosen.
            if part.head.file_name.as_deref() == Some("") && content.is_empty() {
                continue;
            }
            if values.len() == MOST {
                return Err(BodyError(Why::TooLarge).into_response());
            }
            let Head {
                name,
                file_name,
                media_type,
            } = part.head;
            let text = std::str::from_utf8(&content).ok();
            let value = match text.filter(|_| file_name.is_none()) {
                Some(text) => Value::Field(text.to_owned()),
                None => Value::File(File {
                    name: file_name,
                    media_type,
                    content,
                }),
            };
            values.push((Cow::Owned(name), value));
        }
        let read = read_form(values).map(Self);
        read.map_err(|error| refuse(400, format!("the form is not what is expected: {error}")))
    }
}

/// A file in a [`Multipart`] form. In a contract it is bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct File {
    /// What the client calls it. Never use it as a path: it can be anything.
    pub name: Option<String>,
    /// What the client takes it for, such as `image/png`. It can be something else.
    pub media_type: Option<String>,
    /// What is in it.
    pub content: Bytes,
}

impl File {
    /// One with neither a name nor a type.
    pub fn new(content: impl Into<Bytes>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }

    /// What the deserializer of a form knows this type by.
    pub(crate) const TYPE: &str = "$ranvier::File";

    /// Leaves it for the visitor below: `serde` has no way to give away what is not a copy.
    pub(crate) fn give<'de, V: Visitor<'de>, E: de::Error>(self, to: V) -> Result<V::Value, E> {
        GIVEN.set(Some(self));
        to.visit_unit()
    }
}

thread_local!(static GIVEN: Cell<Option<File>> = const { Cell::new(None) });

impl<'de> Deserialize<'de> for File {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Given;
        impl Visitor<'_> for Given {
            type Value = File;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a file, which only a form can have")
            }

            fn visit_unit<E: de::Error>(self) -> Result<File, E> {
                let file = GIVEN.take();
                file.ok_or_else(|| E::invalid_type(de::Unexpected::Unit, &self))
            }
        }
        from.deserialize_newtype_struct(Self::TYPE, Given)
    }
}

impl JsonSchema for File {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "File".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "format": "binary",
            "contentMediaType": "application/octet-stream",
        })
    }
}

/// The parts of a form while they arrive, for files that are too large for the memory.
///
/// `T` says in the contract what is in the form. Nothing else is done with it: which parts
/// there are, and in which order, only the client knows.
///
/// The whole form has up to 2 MiB, or as much as the [`BodyLimit`](crate::BodyLimit)
/// allows.
///
/// ```
/// # use ranvier_http::{BodyError, File, NoContent, Parts};
/// # #[derive(schemars::JsonSchema)]
/// # struct Video { file: File }
/// async fn upload(mut form: Parts<Video>) -> Result<NoContent, BodyError> {
///     while let Some(mut part) = form.next().await? {
///         if part.name() == "file" {
///             while let Some(bytes) = part.chunk().await? {
///                 println!("{} more bytes", bytes.len());
///             }
///         }
///     }
///     Ok(NoContent)
/// }
/// ```
pub struct Parts<T> {
    form: Form,
    of: PhantomData<fn() -> T>,
}

impl<T> fmt::Debug for Parts<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Parts")
    }
}

impl<S: Send + Sync, T: JsonSchema + 'static> FromRequest<S> for Parts<T> {
    fn describe(contract: &mut Contract) {
        let form = Some(TypeSchema::read::<T>());
        contract.reads(Content::new("multipart/form-data", form));
        contract.refuses(400, "the form is not what is expected");
        BodyError::describe(contract);
        contract.refuses(415, "the body is not a form");
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let kind = request.headers().get(CONTENT_TYPE);
        let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        let (kind, params) = kind.split_once(';').unwrap_or((kind, ""));
        if !kind.trim().eq_ignore_ascii_case("multipart/form-data") {
            return Err(refuse(415, "the body has to be multipart/form-data"));
        }
        let between = param(params, "boundary").filter(|it| (1..=LONGEST).contains(&it.len()));
        let between = between.ok_or_else(|| refuse(400, "nobody has said what is between"))?;
        let limit = limit(request);
        let body = std::mem::take(request.body_mut());
        if http_body::Body::size_hint(&body).lower() > limit as u64 {
            return Err(BodyError(Why::TooLarge).into_response());
        }
        Ok(Self {
            form: Form {
                body: Body::new(Limited::new(body, limit)),
                // The first line has nothing before it. What is before that is a part that
                // nobody sees.
                held: BytesMut::from("\r\n"),
                between: format!("\r\n--{between}").into(),
                at: At::Part,
            },
            of: PhantomData,
        })
    }
}

impl<T> Parts<T> {
    /// The next part, and nothing after the last one. What was not read of the one before
    /// is skipped.
    ///
    /// # Errors
    ///
    /// If the form is too large, breaks off or is none, or nothing comes for 30 seconds.
    pub async fn next(&mut self) -> Result<Option<Part<'_>>, BodyError> {
        let head = self.form.next().await?;
        Ok(head.map(|head| Part {
            head,
            form: &mut self.form,
        }))
    }
}

/// A field or a file of [`Parts`].
pub struct Part<'a> {
    head: Head,
    form: &'a mut Form,
}

impl fmt::Debug for Part<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.head.fmt(f)
    }
}

impl Part<'_> {
    /// The name of the field.
    pub fn name(&self) -> &str {
        &self.head.name
    }

    /// What the client calls the file, if it is one. Never use it as a path: it can be
    /// anything.
    pub fn file_name(&self) -> Option<&str> {
        self.head.file_name.as_deref()
    }

    /// What the client takes it for, such as `image/png`. It can be something else.
    pub fn media_type(&self) -> Option<&str> {
        self.head.media_type.as_deref()
    }

    /// What has arrived of it, and nothing at its end.
    ///
    /// # Errors
    ///
    /// As [`Parts::next`].
    pub async fn chunk(&mut self) -> Result<Option<Bytes>, BodyError> {
        self.form.chunk().await
    }

    /// All of it that was not read before.
    ///
    /// # Errors
    ///
    /// If it has more bytes than `limit`, and as [`Parts::next`].
    pub async fn read(&mut self, limit: usize) -> Result<Bytes, BodyError> {
        let mut all = BytesMut::new();
        while let Some(chunk) = self.chunk().await? {
            if chunk.len() > limit - all.len() {
                return Err(BodyError(Why::TooLarge));
            }
            all.extend_from_slice(&chunk);
        }
        Ok(all.freeze())
    }
}

/// What is said about a part before it.
#[derive(Debug, PartialEq)]
struct Head {
    name: String,
    file_name: Option<String>,
    media_type: Option<String>,
}

enum At {
    /// In a part, or before the first line.
    Part,
    /// After a line between two parts.
    Line,
    End,
}

/// A form that is read bit by bit. It holds no more than what came last, and the head of a
/// part.
struct Form {
    body: Body,
    held: BytesMut,
    /// What ends a part.
    between: Vec<u8>,
    at: At,
}

impl Form {
    async fn more(&mut self) -> Result<(), BodyError> {
        let next = tokio::time::timeout(NEXT_PART, self.body.frame()).await;
        let frame = next.map_err(|_| BodyError(Why::Slow))?;
        let frame = frame.ok_or(BodyError(Why::NoForm("the form breaks off")))??;
        if let Ok(data) = frame.into_data() {
            self.held.extend_from_slice(&data);
        }
        Ok(())
    }

    async fn chunk(&mut self) -> Result<Option<Bytes>, BodyError> {
        while matches!(self.at, At::Part) {
            if let Some(end) = find(&self.held, &self.between) {
                let last = self.held.split_to(end).freeze();
                self.held.advance(self.between.len());
                self.at = At::Line;
                return Ok(Some(last).filter(|last| !last.is_empty()));
            }
            // The rest may be the beginning of the line.
            let sure = (self.held.len() + 1).saturating_sub(self.between.len());
            if sure > 0 {
                return Ok(Some(self.held.split_to(sure).freeze()));
            }
            self.more().await?;
        }
        Ok(None)
    }

    async fn next(&mut self) -> Result<Option<Head>, BodyError> {
        while self.chunk().await?.is_some() {}
        if matches!(self.at, At::End) {
            return Ok(None);
        }
        let end = loop {
            if self.held.starts_with(b"--") {
                self.at = At::End;
                return Ok(None);
            }
            let end = find(&self.held, b"\r\n\r\n");
            if end.unwrap_or(self.held.len()) > HEAD {
                return Err(BodyError(Why::TooLarge));
            }
            match end {
                Some(end) => break end + 4,
                None => self.more().await?,
            }
        };
        let head = read_head(&self.held.split_to(end));
        let head = head.ok_or(BodyError(Why::NoForm(
            "a part of the form does not say what it is",
        )))?;
        self.at = At::Part;
        Ok(Some(head))
    }
}

fn read_head(text: &[u8]) -> Option<Head> {
    // After the line there may be spaces.
    let line = find(text, b"\r\n")?;
    let (spaces, text) = text.split_at(line + 2);
    if !spaces.trim_ascii().is_empty() {
        return None;
    }
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let Ok(httparse::Status::Complete((_, headers))) = httparse::parse_headers(text, &mut headers)
    else {
        return None;
    };
    let header = |name: &str| {
        let mut headers = headers.iter();
        let header = headers.find(|header| header.name.eq_ignore_ascii_case(name))?;
        std::str::from_utf8(header.value).ok()
    };
    let (kind, params) = header("content-disposition")?.split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case("form-data") {
        return None;
    }
    Some(Head {
        name: param(params, "name")?,
        file_name: param(params, "filename"),
        media_type: header("content-type").map(str::to_owned),
    })
}

/// One of `name=value; other="another value"`.
fn param(mut text: &str, name: &str) -> Option<String> {
    loop {
        let (key, rest) = text.split_once('=')?;
        let rest = rest.trim_start();
        let (value, rest) = match rest.strip_prefix('"') {
            Some(quoted) => {
                let mut value = String::new();
                let mut letters = quoted.chars();
                loop {
                    match letters.next()? {
                        '"' => break,
                        // Only these two are written like this. Others are in the names that
                        // some clients take from Windows: `C:\file`.
                        '\\' if letters.as_str().starts_with(['"', '\\']) => {
                            value.extend(letters.next());
                        }
                        letter => value.push(letter),
                    }
                }
                (value, letters.as_str())
            }
            None => {
                let end = rest.find(';').unwrap_or(rest.len());
                (rest[..end].trim_end().to_owned(), &rest[end..])
            }
        };
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(value);
        }
        text = rest.trim_start().strip_prefix(';')?;
    }
}
