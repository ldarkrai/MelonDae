use std::{
    collections::HashSet, fs::File, io::Read, path::PathBuf, sync::atomic::Ordering, time::Duration,
};

use reqwest::{
    Method, StatusCode, Url,
    blocking::{Client, RequestBuilder, multipart::Form},
};
use serde_json::{Value, json};

use super::{
    API, Control, Error, Token, Visibility, asset_part, authorize, client, command_prefix,
    command_url, retry_after, safe_url, wait,
};

const PAGE_SIZE: u32 = 40;
const BATCH_SIZE: usize = 20;
const RESPONSE_LIMIT: u64 = 4 * 1024 * 1024;
pub const DISCORD_LIMIT: usize = 2000;
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct Cursor {
    account: String,
    page: u32,
}

pub struct Summary {
    pub id: String,
    pub title: String,
}

pub struct Page {
    pub posts: Vec<Summary>,
    pub next: Option<Cursor>,
    pub first: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub title: String,
    pub visibility: Visibility,
    pub nsfw: bool,
}

pub struct Picture {
    pub id: String,
    pub url: Option<String>,
    pub thumbnail: Option<String>,
    pub name: String,
    pub(crate) position: u64,
}

fn thumbnail_url(url: &str) -> Option<String> {
    let extension = url.rsplit_once('.')?.1;
    if !["jpg", "jpeg", "png", "gif", "webp"]
        .iter()
        .any(|format| extension.eq_ignore_ascii_case(format))
    {
        return None;
    }
    // Image Chest publishes the file name under /files/thumb/ for its CDN thumbnails.
    let filename = url.rsplit('/').next()?;
    let thumbnail = format!("https://cdn.imgchest.com/files/thumb/{filename}");
    safe_url(&thumbnail, "cdn.imgchest.com", "/files/thumb/")
}

pub struct Post {
    pub id: String,
    pub settings: Settings,
    pub pictures: Vec<Picture>,
}

pub enum Target {
    New(Settings),
    Existing(String),
}

pub enum Request {
    List(Option<Cursor>),
    Open(String),
    Pick(rfd::FileDialog),
    Preview { name: String, url: String },
    Update(String, Settings),
    Remove { post: String, file: String },
    Upload { target: Target, files: Vec<PathBuf> },
}

pub enum Outcome {
    Page(Page),
    Open(Post),
    Picked(Vec<PathBuf>),
    Preview {
        name: String,
        pixels: image::RgbaImage,
    },
    Changed {
        id: String,
        post: Option<Post>,
    },
    Batch(Batch),
}

pub struct Batch {
    pub id: Option<String>,
    pub confirmed: usize,
    pub total: usize,
    pub error: Option<Error>,
    pub post: Option<Post>,
}

fn endpoint(root: &Url, parts: &[&str]) -> Result<Url, Error> {
    if parts
        .iter()
        .any(|part| part.is_empty() || matches!(*part, "." | ".."))
    {
        return Err(Error::Response);
    }
    let mut url = root.clone();
    url.path_segments_mut()
        .map_err(|_| Error::Response)?
        .pop_if_empty()
        .extend(parts);
    Ok(url)
}

struct Session<'a> {
    client: Client,
    root: Url,
    token: &'a Token,
    control: &'a Control,
}

impl Session<'_> {
    fn exchange(
        &self,
        make: impl Fn() -> Result<RequestBuilder, Error>,
        write: bool,
    ) -> Result<Value, Error> {
        for attempt in 0..=1 {
            self.control.check()?;
            let request = authorize(make()?, self.token)?;
            self.control.check()?;
            let mut response = match request.send() {
                Ok(response) => response,
                Err(_) if write => return Err(Error::Uncertain),
                Err(_) => {
                    self.control.check()?;
                    return Err(Error::Network);
                }
            };
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                let delay = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(retry_after);
                if let Some(delay) =
                    delay.filter(|delay| attempt == 0 && *delay <= Duration::from_secs(5))
                {
                    wait(delay.max(Duration::from_millis(500)), self.control)?;
                    continue;
                }
                return Err(Error::RateLimited(delay));
            }
            match status {
                StatusCode::UNAUTHORIZED => return Err(Error::Unauthorized),
                StatusCode::FORBIDDEN
                    if response
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|value| value.to_str().ok())
                        .is_some_and(|mime| mime.starts_with("application/json")) =>
                {
                    return Err(Error::Unauthorized);
                }
                StatusCode::PAYLOAD_TOO_LARGE => return Err(Error::TooLarge),
                bad if write && bad.is_server_error() => return Err(Error::Uncertain),
                bad if !bad.is_success() => return Err(Error::Http(bad.as_u16())),
                _ => {}
            }
            let mut read = || -> Result<Value, Error> {
                if status == StatusCode::NO_CONTENT {
                    return Ok(Value::Null);
                }
                let mut bytes = Vec::new();
                (&mut response)
                    .take(RESPONSE_LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| Error::Network)?;
                if bytes.len() as u64 > RESPONSE_LIMIT {
                    return Err(Error::Response);
                }
                serde_json::from_slice(&bytes).map_err(|_| Error::Response)
            };
            return read().map_err(|error| if write { Error::Uncertain } else { error });
        }
        Err(Error::Network)
    }

    fn get(&self, url: Url) -> Result<Value, Error> {
        self.exchange(|| Ok(self.client.get(url.clone())), false)
    }

    fn account(&self) -> Result<String, Error> {
        let account = match self.get(endpoint(&self.root, &["user", "me"])?) {
            Err(Error::Http(404)) => self.get(endpoint(&self.root, &["users", "me"])?)?,
            other => other?,
        };
        let data = &account["data"];
        data.get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .or_else(|| data["username"].as_str())
            .filter(|name| {
                name.len() <= 160
                    && !name
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '/' | '\\'))
            })
            .map(str::to_owned)
            .ok_or(Error::Response)
    }

    fn list(&self, cursor: Option<Cursor>) -> Result<Page, Error> {
        let first = cursor.is_none();
        let cursor = match cursor {
            Some(cursor) => cursor,
            None => Cursor {
                account: self.account()?,
                page: 1,
            },
        };
        let mut url = endpoint(&self.root, &["user", &cursor.account, "posts"])?;
        url.query_pairs_mut()
            .append_pair("page", &cursor.page.to_string())
            .append_pair("per_page", &PAGE_SIZE.to_string());
        decode_page(&self.get(url)?, cursor, first)
    }

    fn post(&self, id: &str) -> Result<Post, Error> {
        decode_post(
            &self.get(endpoint(&self.root, &["post", valid_id(id)?])?)?["data"],
            id,
        )
    }

    fn update(&self, id: &str, settings: &Settings) -> Result<(), Error> {
        let url = endpoint(&self.root, &["post", valid_id(id)?])?;
        let body = json!({"title": settings.title.trim(), "privacy": settings.visibility.api(), "nsfw": settings.nsfw}).to_string();
        let reply = self.exchange(
            || {
                Ok(self
                    .client
                    .patch(url.clone())
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body.clone()))
            },
            true,
        )?;
        if reply.is_null() || reply["data"]["id"].as_str() == Some(id) || succeeded(&reply) {
            Ok(())
        } else {
            Err(Error::Uncertain)
        }
    }

    fn remove(&self, file: &str) -> Result<(), Error> {
        let url = endpoint(&self.root, &["file", valid_id(file)?])?;
        let reply = self.exchange(|| Ok(self.client.delete(url.clone())), true)?;
        if reply.is_null() || succeeded(&reply) {
            Ok(())
        } else {
            Err(Error::Uncertain)
        }
    }

    fn send_batch(&self, files: &[Asset], target: BatchTarget<'_>) -> Result<String, Error> {
        let url = match target {
            BatchTarget::New(_) => endpoint(&self.root, &["post"])?,
            BatchTarget::Existing(id) => endpoint(&self.root, &["post", valid_id(id)?, "add"])?,
        };
        let sent = self.control.sent.load(Ordering::Relaxed);
        let reply = self.exchange(
            || {
                self.control.sent.store(sent, Ordering::Relaxed);
                let mut form = Form::new();
                if let BatchTarget::New(settings) = target {
                    form = form
                        .text("title", settings.title.trim().to_owned())
                        .text("privacy", settings.visibility.api())
                        .text("nsfw", settings.nsfw.to_string());
                }
                for file in files {
                    form = form.part(
                        "images[]",
                        asset_part(&file.path, file.bytes, self.control, Some(file.number))?,
                    );
                }
                Ok(self
                    .client
                    .request(Method::POST, url.clone())
                    .timeout(UPLOAD_TIMEOUT)
                    .multipart(form))
            },
            true,
        )?;
        let id = reply["data"]["id"]
            .as_str()
            .and_then(|id| valid_id(id).ok())
            .ok_or(Error::Uncertain)?;
        if let BatchTarget::Existing(expected) = target
            && id != expected
        {
            return Err(Error::Uncertain);
        }
        Ok(id.to_owned())
    }
}

fn succeeded(reply: &Value) -> bool {
    reply["success"].as_bool() == Some(true) || reply["success"].as_str() == Some("true")
}

fn valid_id(id: &str) -> Result<&str, Error> {
    ((1..=64).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .then_some(id)
        .ok_or(Error::Response)
}

fn decode_page(reply: &Value, cursor: Cursor, first: bool) -> Result<Page, Error> {
    let records = reply["data"].as_array().ok_or(Error::Response)?;
    let posts = records
        .iter()
        .map(|post| {
            let id = valid_id(post["id"].as_str().ok_or(Error::Response)?)?.to_owned();
            let title = post["title"]
                .as_str()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or(&id)
                .to_owned();
            Ok(Summary { id, title })
        })
        .collect::<Result<_, Error>>()?;
    // The server's next URL can be stale. Only use it as a pagination flag.
    let more = reply["meta"]["last_page"].as_u64().map_or_else(
        || reply["links"]["next"].as_str().is_some(),
        |last| u64::from(cursor.page) < last,
    ) && !records.is_empty();
    let next = cursor
        .page
        .checked_add(1)
        .filter(|_| more)
        .map(|page| Cursor { page, ..cursor });
    Ok(Page { posts, next, first })
}

fn decode_post(data: &Value, expected: &str) -> Result<Post, Error> {
    if data["id"].as_str() != Some(expected) {
        return Err(Error::Response);
    }
    let visibility = match data["privacy"].as_str() {
        Some("public") => Visibility::Public,
        Some("hidden") => Visibility::Hidden,
        Some("secret") => Visibility::Secret,
        _ => return Err(Error::Response),
    };
    let nsfw = match (&data["nsfw"], data["nsfw"].as_u64()) {
        (Value::Bool(value), _) => *value,
        (_, Some(0)) => false,
        (_, Some(1)) => true,
        (Value::String(value), _) if value == "0" || value == "1" => value == "1",
        _ => return Err(Error::Response),
    };
    let mut pictures = data["images"]
        .as_array()
        .ok_or(Error::Response)?
        .iter()
        .map(|file| {
            let id = valid_id(file["id"].as_str().ok_or(Error::Response)?)?.to_owned();
            let url = file["link"]
                .as_str()
                .and_then(|link| safe_url(link, "cdn.imgchest.com", "/files/"));
            let name = file["original_name"]
                .as_str()
                .filter(|name| !name.is_empty())
                .or_else(|| url.as_deref().and_then(|url| url.rsplit('/').next()))
                .unwrap_or(&id)
                .to_owned();
            let thumbnail = file["thumbnail"]["link"]
                .as_str()
                .and_then(|link| safe_url(link, "cdn.imgchest.com", "/files/thumb/"))
                .or_else(|| url.as_deref().and_then(thumbnail_url));
            Ok(Picture {
                id,
                name,
                url,
                thumbnail,
                position: file["position"].as_u64().unwrap_or(u64::MAX),
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    pictures.sort_by_key(|file| file.position);
    Ok(Post {
        id: expected.to_owned(),
        settings: Settings {
            visibility,
            nsfw,
            title: data["title"].as_str().unwrap_or_default().to_owned(),
        },
        pictures,
    })
}

struct Asset {
    path: PathBuf,
    bytes: u64,
    number: usize,
}

#[derive(Clone, Copy)]
enum BatchTarget<'a> {
    New(&'a Settings),
    Existing(&'a str),
}

fn upload_batches(
    assets: &[Asset],
    target: &Target,
    mut send: impl FnMut(&[Asset], BatchTarget<'_>) -> Result<String, Error>,
) -> Batch {
    let mut batch = Batch {
        id: None,
        confirmed: 0,
        total: assets.len(),
        error: None,
        post: None,
    };
    for group in assets.chunks(BATCH_SIZE) {
        let destination = match (batch.id.as_deref(), target) {
            (Some(id), _) => BatchTarget::Existing(id),
            (None, Target::Existing(id)) => BatchTarget::Existing(id),
            (None, Target::New(settings)) => BatchTarget::New(settings),
        };
        match send(group, destination) {
            Ok(id) => {
                batch.id = Some(id);
                batch.confirmed += group.len();
            }
            Err(error) => {
                batch.error = Some(error);
                break;
            }
        }
    }
    batch
}

pub fn execute(token: &Token, request: Request, control: &Control) -> Result<Outcome, Error> {
    let request = match request {
        Request::Pick(dialog) => {
            return Ok(Outcome::Picked(dialog.pick_files().unwrap_or_default()));
        }
        Request::Preview { name, url } => return preview(name, &url, control),
        other => other,
    };
    let session = Session {
        client: client()?,
        root: Url::parse(API).map_err(|_| Error::Response)?,
        token,
        control,
    };
    Ok(match request {
        Request::List(cursor) => Outcome::Page(session.list(cursor)?),
        Request::Open(id) => Outcome::Open(session.post(&id)?),
        Request::Update(id, settings) => {
            session.update(&id, &settings)?;
            Outcome::Changed {
                post: session.post(&id).ok(),
                id,
            }
        }
        Request::Remove { post, file } => {
            let current = session.post(&post)?;
            if !current.pictures.iter().any(|picture| picture.id == file) {
                return Err(Error::Http(404));
            }
            session.remove(&file)?;
            Outcome::Changed {
                post: session.post(&post).ok(),
                id: post,
            }
        }
        Request::Upload { target, files } => {
            if files.is_empty() {
                return Err(Error::File);
            }
            let assets = files
                .into_iter()
                .enumerate()
                .map(|(i, path)| {
                    control.check()?;
                    let bytes = File::open(&path)
                        .and_then(|file| file.metadata())
                        .map_err(|_| Error::File)?
                        .len();
                    // Probe all files before the first write. Only one handle is held here.
                    drop(asset_part(&path, bytes, control, None)?);
                    Ok(Asset {
                        path,
                        bytes,
                        number: i + 1,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;
            control.sent.store(0, Ordering::Relaxed);
            control.total.store(
                assets.iter().map(|asset| asset.bytes).sum(),
                Ordering::Relaxed,
            );
            let mut batch = upload_batches(&assets, &target, |group, target| {
                session.send_batch(group, target)
            });
            batch.post = batch.id.as_deref().and_then(|id| session.post(id).ok());
            Outcome::Batch(batch)
        }
        Request::Pick(_) | Request::Preview { .. } => return Err(Error::Response),
    })
}

fn preview(name: String, url: &str, control: &Control) -> Result<Outcome, Error> {
    use crate::download::DownloadError;

    let url = safe_url(url, "cdn.imgchest.com", "/files/").ok_or(Error::Response)?;
    let directory = tempfile::tempdir().map_err(|_| Error::File)?;
    let file = crate::download::fetch(&url, directory.path(), &control.cancel).map_err(
        |error| match error {
            DownloadError::Cancelled => Error::Cancelled,
            DownloadError::Http(status) => Error::Http(status),
            DownloadError::Network => Error::Network,
            _ => Error::File,
        },
    )?;
    let pixels = crate::thumbnails::render(file.path(), 320).map_err(|_| Error::File)?;
    Ok(Outcome::Preview { name, pixels })
}

pub fn post_url(id: &str) -> String {
    format!("https://imgchest.com/p/{id}")
}

pub fn commands<'a>(
    character: &str,
    links: impl IntoIterator<Item = &'a str>,
    links_per_command: usize,
) -> Option<Vec<String>> {
    let prefix = command_prefix(character)?;
    let mut lines = Vec::new();
    let mut current = prefix.clone();
    let prefix_length = prefix.encode_utf16().count();
    let mut used = prefix_length;
    let mut n = 0;
    let mut seen = HashSet::new();
    for url in links.into_iter().filter_map(command_url) {
        let link = url.as_str();
        let cost = 3 + link.encode_utf16().count();
        if prefix_length + cost > DISCORD_LIMIT || !seen.insert(url.clone()) {
            continue;
        }
        if n == links_per_command.max(1) || used + cost > DISCORD_LIMIT {
            lines.push(std::mem::replace(&mut current, prefix.clone()));
            n = 0;
            used = prefix_length;
        }
        current.push_str(" $ ");
        current.push_str(link);
        used += cost;
        n += 1;
    }
    if n != 0 {
        lines.push(current);
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticated_gallery_operations_use_documented_routes_and_multipart_batches() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            thread,
        };

        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let root = Url::parse(&format!("http://{}/v1/", listener.local_addr().unwrap())).unwrap();
        let server = thread::spawn(move || {
            let cases = [
                ("GET /v1/user/me", r#"{"data":{"name":"owner"}}"#, 0),
                (
                    "GET /v1/user/owner/posts?page=1&per_page=40",
                    r#"{"data":[{"id":"album1","title":"Luna"}]}"#,
                    0,
                ),
                (
                    "GET /v1/post/album1",
                    r#"{"data":{"id":"album1","title":"Luna","privacy":"hidden","nsfw":0,"images":[{"id":"picA","link":"https://cdn.imgchest.com/files/picA.gif"}]}}"#,
                    0,
                ),
                ("PATCH /v1/post/album1", r#"{"data":{"id":"album1"}}"#, 0),
                ("DELETE /v1/file/picA", r#"{"success":"true"}"#, 0),
                ("POST /v1/post", r#"{"data":{"id":"new1"}}"#, 20),
                ("POST /v1/post/new1/add", r#"{"data":{"id":"new1"}}"#, 20),
            ];
            for (route, reply, parts) in cases {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), format!("{route} HTTP/1.1"));
                let mut bearer = false;
                let mut length = 0;
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    let header = line.trim_end().to_ascii_lowercase();
                    bearer |= header == "authorization: bearer fixture-token";
                    if let Some(bytes) = header.strip_prefix("content-length:") {
                        length = bytes.trim().parse().unwrap();
                    }
                }
                assert!(bearer);
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                if route.starts_with("PATCH") {
                    assert_eq!(
                        serde_json::from_slice::<Value>(&body).unwrap(),
                        json!({"title":"Luna","privacy":"secret","nsfw":true})
                    );
                }
                if parts > 0 {
                    let body = String::from_utf8_lossy(&body);
                    assert_eq!(body.matches("name=\"images[]\"").count(), parts);
                    assert_eq!(body.contains("name=\"title\""), route == "POST /v1/post");
                }
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", reply.len(), reply).unwrap();
            }
        });
        let token = Token::parse("fixture-token").unwrap();
        let control = Control::default();
        let session = Session {
            client: client().unwrap(),
            root,
            token: &token,
            control: &control,
        };
        assert_eq!(session.list(None).unwrap().posts[0].title, "Luna");
        assert_eq!(session.post("album1").unwrap().pictures[0].id, "picA");
        let settings = Settings {
            title: "Luna".into(),
            nsfw: true,
            visibility: Visibility::Secret,
        };
        session.update("album1", &settings).unwrap();
        session.remove("picA").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.png");
        let bytes = include_bytes!("../../../../assets/brand/melondae.png");
        std::fs::write(&path, bytes).unwrap();
        let assets = (1..=40)
            .map(|number| Asset {
                path: path.clone(),
                bytes: bytes.len() as u64,
                number,
            })
            .collect::<Vec<_>>();
        let batch = upload_batches(&assets, &Target::New(settings), |files, target| {
            session.send_batch(files, target)
        });
        assert_eq!(batch.confirmed, 40, "{:?}", batch.error);
        assert_eq!(batch.id.as_deref(), Some("new1"));
        server.join().unwrap();
    }

    #[test]
    fn batches_create_once_and_append_to_the_same_gallery() {
        let assets = (0..41)
            .map(|i| Asset {
                path: PathBuf::from(format!("{i}.png")),
                bytes: 1,
                number: i + 1,
            })
            .collect::<Vec<_>>();
        let mut requests = Vec::new();
        let batch = upload_batches(
            &assets,
            &Target::New(Settings::default()),
            |group, target| {
                requests.push((
                    group.len(),
                    match target {
                        BatchTarget::New(_) => None,
                        BatchTarget::Existing(id) => Some(id.to_owned()),
                    },
                ));
                Ok("album1".into())
            },
        );
        assert_eq!(
            requests,
            [
                (20, None),
                (20, Some("album1".into())),
                (1, Some("album1".into()))
            ]
        );
        assert_eq!(batch.confirmed, 41);
        let mut calls = 0;
        let batch = upload_batches(&assets, &Target::New(Settings::default()), |_, _| {
            calls += 1;
            if calls == 1 {
                Ok("album1".into())
            } else {
                Err(Error::Uncertain)
            }
        });
        assert_eq!(calls, 2);
        assert_eq!(batch.confirmed, 20);
        assert_eq!(batch.id.as_deref(), Some("album1"));
        assert!(matches!(batch.error, Some(Error::Uncertain)));
    }

    #[test]
    fn decodes_paged_galleries_and_sorts_and_validates_the_files() {
        let page = decode_page(&json!({"data":[{"id":"album1","title":"Luna"}],"links":{"next":"https://other.example/?page=99"}}), Cursor { account: "owner".into(), page: 2 }, false).unwrap();
        assert_eq!(page.posts[0].title, "Luna");
        let cursor = page.next.unwrap();
        assert_eq!((cursor.account.as_str(), cursor.page), ("owner", 3));
        let post = decode_post(&json!({"id":"album1","title":"Luna","privacy":"secret","nsfw":1,"images":[
            {"id":"picB","link":"https://other.example/wrong.png","position":2},
            {"id":"picA","link":"https://cdn.imgchest.com/files/picA.gif","original_name":"Luna.png","position":1}
        ]}), "album1").unwrap();
        assert_eq!(post.pictures[0].name, "Luna.png");
        assert!(post.pictures[0].url.is_some() && post.pictures[1].url.is_none());
        assert!(post.settings.visibility == Visibility::Secret && post.settings.nsfw);
    }

    #[test]
    fn discord_command_chunks_respect_both_limits_and_keep_all_eligible_links_in_order() {
        let urls = (0..40)
            .map(|i| format!("https://cdn.imgchest.com/files/{i}{}.gif", "x".repeat(200)))
            .collect::<Vec<_>>();
        let chunks = commands(
            "Luna 🐈",
            urls.iter()
                .map(String::as_str)
                .chain([urls[0].as_str(), "https://example.org/file.mp4"]),
            50,
        )
        .unwrap();
        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(chunk.starts_with("$ai Luna 🐈 $ "));
            assert!(chunk.encode_utf16().count() <= DISCORD_LIMIT);
        }
        let recovered = chunks
            .iter()
            .flat_map(|line| line.split(" $ ").skip(1))
            .collect::<Vec<_>>();
        assert_eq!(recovered, urls);
        let chunks = commands("Luna", urls.iter().take(3).map(String::as_str), 2).unwrap();
        assert_eq!(
            chunks
                .iter()
                .map(|raw| raw.matches(" $ ").count())
                .collect::<Vec<_>>(),
            [2, 1]
        );
    }
}
