use std::{
    fs::File,
    io::{self, Read},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use melondae_media::ExportControl;
use reqwest::{
    StatusCode, Url,
    blocking::{
        Client,
        multipart::{Form, Part},
    },
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, RETRY_AFTER},
};
use zeroize::Zeroizing;

use crate::credentials::Token;

pub mod gallery;

const API: &str = "https://api.imgchest.com/v1/";
pub const MAX_FILE_BYTES: u64 = 20_000_000;
const MAX_REPLY_BYTES: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Endpoint {
    Account,
    LegacyAccount,
    Post,
}

impl Endpoint {
    fn url(self) -> &'static str {
        match self {
            Self::Account => "https://api.imgchest.com/v1/user/me",
            Self::LegacyAccount => "https://api.imgchest.com/v1/users/me",
            Self::Post => "https://api.imgchest.com/v1/post",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Hidden,
    Public,
    Secret,
}

impl Visibility {
    pub fn key(self) -> &'static str {
        match self {
            Self::Hidden => "chest_hidden",
            Self::Public => "chest_public",
            Self::Secret => "chest_secret",
        }
    }

    fn api(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Public => "public",
            Self::Secret => "secret",
        }
    }
}

pub struct Upload {
    pub path: PathBuf,
    pub bytes: u64,
    pub visibility: Visibility,
    pub nsfw: bool,
}

pub enum Request {
    Verify,
    Upload(Upload),
    Gallery(gallery::Request),
}

pub enum Outcome {
    Verified,
    Gallery(gallery::Outcome),
    Uploaded {
        direct: Option<String>,
        post: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Image Chest rejected the token or access is forbidden")]
    Unauthorized,
    #[error("the file is larger than the upload limit")]
    TooLarge,
    #[error("the selected export is missing, changed or unsupported")]
    File,
    #[error("the request was rate limited")]
    RateLimited(Option<Duration>),
    #[error("Image Chest returned HTTP {0}")]
    Http(u16),
    #[error("the response was malformed")]
    Response,
    #[error("the connection to Image Chest failed")]
    Network,
    #[error("confirmation was lost; the post may already exist")]
    Uncertain,
    #[error("the operation was cancelled")]
    Cancelled,
}

impl Error {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Unauthorized => "chest_auth_error",
            Self::TooLarge => "chest_large",
            Self::File => "chest_file_error",
            Self::RateLimited(_) => "chest_rate_limit",
            Self::Http(_) => "chest_http_error",
            Self::Network => "chest_network_error",
            Self::Response => "chest_response_error",
            Self::Uncertain => "chest_uncertain",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Default)]
pub struct Control {
    pub cancel: ExportControl,
    sent: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
}

impl Control {
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    fn check(&self) -> Result<(), Error> {
        if self.cancel.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

struct Response {
    status: StatusCode,
    retry_after: Option<Duration>,
    body: Vec<u8>,
}

trait Transport {
    fn send(
        &self,
        endpoint: Endpoint,
        token: &Token,
        request: &Request,
        control: &Control,
    ) -> Result<Response, Error>;
}

pub fn execute(token: Token, request: Request, control: &Control) -> Result<Outcome, Error> {
    if let Request::Gallery(request) = request {
        return gallery::execute(&token, request, control).map(Outcome::Gallery);
    }
    perform(&client()?, &token, &request, control)
}

fn client() -> Result<Client, Error> {
    Client::builder()
        .no_proxy()
        .user_agent(crate::USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| Error::Network)
}

fn perform(
    transport: &impl Transport,
    token: &Token,
    request: &Request,
    control: &Control,
) -> Result<Outcome, Error> {
    let posting = matches!(request, Request::Upload(_));
    let mut endpoint = if posting {
        Endpoint::Post
    } else {
        Endpoint::Account
    };
    for attempt in 0..=1 {
        control.check()?;
        let mut response = transport.send(endpoint, token, request, control);
        if endpoint == Endpoint::Account
            && response
                .as_ref()
                .is_ok_and(|reply| reply.status == StatusCode::NOT_FOUND)
        {
            // Older API documentation used the plural route.
            control.check()?;
            endpoint = Endpoint::LegacyAccount;
            response = transport.send(endpoint, token, request, control);
        }
        let response = match response {
            Err(Error::Network | Error::Response) if posting => return Err(Error::Uncertain),
            Err(Error::Network) if attempt == 0 => {
                wait(Duration::from_millis(500), control)?;
                continue;
            }
            other => other?,
        };
        let status = response.status;
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry = response.retry_after;
            if attempt == 0
                && let Some(delay) = retry.filter(|delay| *delay <= Duration::from_secs(5))
            {
                wait(delay.max(Duration::from_millis(500)), control)?;
                continue;
            }
            return Err(Error::RateLimited(retry));
        }
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(Error::Unauthorized),
            StatusCode::PAYLOAD_TOO_LARGE => return Err(Error::TooLarge),
            bad if posting && bad.is_server_error() => return Err(Error::Uncertain),
            bad if bad.is_server_error() && attempt == 0 => {
                wait(Duration::from_millis(500), control)?;
            }
            good if good.is_success() => {
                let result = parse_reply(&response.body, posting);
                return if posting {
                    result.map_err(|_| Error::Uncertain)
                } else {
                    result
                };
            }
            bad => return Err(Error::Http(bad.as_u16())),
        }
    }
    Err(Error::Network)
}

impl Transport for Client {
    fn send(
        &self,
        endpoint: Endpoint,
        token: &Token,
        request: &Request,
        control: &Control,
    ) -> Result<Response, Error> {
        let request = match request {
            Request::Verify => self.get(endpoint.url()),
            Request::Upload(upload) => self.post(endpoint.url()).multipart(upload.form(control)?),
            Request::Gallery(_) => return Err(Error::Response),
        };
        control.check()?;
        let response = authorize(request, token)?.send().map_err(|_| {
            if control.cancel.is_cancelled() && control.sent() == 0 {
                Error::Cancelled
            } else {
                Error::Network
            }
        })?;
        let status = response.status();
        if status == StatusCode::FORBIDDEN
            && response
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| {
                    value
                        .split(';')
                        .next()
                        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
                })
        {
            return Err(Error::Http(status.as_u16()));
        }
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(retry_after);
        let mut body = Vec::new();
        if status.is_success() {
            response
                .take(MAX_REPLY_BYTES + 1)
                .read_to_end(&mut body)
                .map_err(|_| Error::Network)?;
            if body.len() as u64 > MAX_REPLY_BYTES {
                return Err(Error::Response);
            }
        }
        Ok(Response {
            status,
            retry_after,
            body,
        })
    }
}

fn authorize(
    request: reqwest::blocking::RequestBuilder,
    token: &Token,
) -> Result<reqwest::blocking::RequestBuilder, Error> {
    let authorization = Zeroizing::new(format!("Bearer {}", token.value()));
    let mut auth = HeaderValue::from_str(&authorization).map_err(|_| Error::Unauthorized)?;
    auth.set_sensitive(true);
    Ok(request
        .header(AUTHORIZATION, auth)
        .header(ACCEPT, "application/json"))
}

impl Upload {
    fn form(&self, control: &Control) -> Result<Form, Error> {
        control.sent.store(0, Ordering::Relaxed);
        Ok(Form::new()
            .text("privacy", self.visibility.api())
            .text("nsfw", if self.nsfw { "true" } else { "false" })
            .part(
                "images[]",
                asset_part(&self.path, self.bytes, control, None)?,
            ))
    }
}

fn asset_part(
    path: &std::path::Path,
    bytes: u64,
    control: &Control,
    number: Option<usize>,
) -> Result<Part, Error> {
    let file = File::open(path).map_err(|_| Error::File)?;
    let metadata = file.metadata().map_err(|_| Error::File)?;
    if metadata.len() > MAX_FILE_BYTES {
        return Err(Error::TooLarge);
    }
    if !metadata.is_file() || metadata.len() != bytes || bytes == 0 {
        return Err(Error::File);
    }
    let mut image = image::ImageReader::new(io::BufReader::new(file));
    image = image.with_guessed_format().map_err(|_| Error::File)?;
    let (ext, mime) = match image.format() {
        Some(image::ImageFormat::Gif) => ("gif", "image/gif"),
        Some(image::ImageFormat::Jpeg) => ("jpg", "image/jpeg"),
        Some(image::ImageFormat::Png) => ("png", "image/png"),
        Some(image::ImageFormat::WebP) => ("webp", "image/webp"),
        _ => return Err(Error::File),
    };
    let mut reader = image.into_inner();
    use std::io::Seek;
    reader.rewind().map_err(|_| Error::File)?;
    let body = CountedRead {
        reader: reader.take(bytes),
        control: control.clone(),
    };
    let name = number.map_or_else(|| format!("card.{ext}"), |i| format!("card-{i:03}.{ext}"));
    Part::reader_with_length(body, bytes)
        .file_name(name)
        .mime_str(mime)
        .map_err(|_| Error::File)
}

struct CountedRead<R> {
    reader: R,
    control: Control,
}

impl<R: Read> Read for CountedRead<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.control.cancel.is_cancelled() {
            return Err(io::Error::other("upload cancelled"));
        }
        let bytes = self.reader.read(buffer)?;
        self.control.sent.fetch_add(bytes as u64, Ordering::Relaxed);
        Ok(bytes)
    }
}

fn wait(duration: Duration, control: &Control) -> Result<(), Error> {
    let until = Instant::now() + duration;
    while Instant::now() < until {
        control.check()?;
        thread::sleep(
            until
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50)),
        );
    }
    control.check()
}

fn retry_after(value: &str) -> Option<Duration> {
    value.parse().ok().map(Duration::from_secs).or_else(|| {
        Some(
            httpdate::parse_http_date(value)
                .ok()?
                .duration_since(SystemTime::now())
                .unwrap_or_default(),
        )
    })
}

fn parse_reply(body: &[u8], posting: bool) -> Result<Outcome, Error> {
    let root: serde_json::Value = serde_json::from_slice(body).map_err(|_| Error::Response)?;
    let data = root["data"].as_object().ok_or(Error::Response)?;
    if !posting {
        let identifiable = data
            .get("id")
            .is_some_and(|id| id.is_number() || nonempty_text(id))
            || data.get("name").is_some_and(nonempty_text);
        return identifiable
            .then_some(Outcome::Verified)
            .ok_or(Error::Response);
    }
    let id = data
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .ok_or(Error::Response)?;
    let direct = data
        .get("images")
        .and_then(serde_json::Value::as_array)
        .and_then(|images| images.first())
        .and_then(|image| image.get("link"))
        .and_then(serde_json::Value::as_str)
        .and_then(|link| safe_url(link, "cdn.imgchest.com", "/files/"));
    let post = data
        .get("link")
        .and_then(serde_json::Value::as_str)
        .and_then(|link| safe_url(link, "imgchest.com", "/p/"))
        .unwrap_or_else(|| format!("https://imgchest.com/p/{id}"));
    Ok(Outcome::Uploaded { direct, post })
}

fn nonempty_text(value: &serde_json::Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn safe_url(raw: &str, host: &str, prefix: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url
            .path()
            .strip_prefix(prefix)
            .is_some_and(|file| !file.is_empty() && !file.contains('/')))
    .then(|| url.into())
}

pub fn command(character: &str, link: &str) -> Option<String> {
    let prefix = command_prefix(character)?;
    let url = command_url(link)?;
    let command = format!("{prefix} $ {url}");
    (command.encode_utf16().count() <= 2000).then_some(command)
}

fn command_prefix(character: &str) -> Option<String> {
    let name = character.trim();
    if name.is_empty()
        || name.chars().count() > 128
        || name.split_whitespace().next().is_some_and(|first| {
            ["remove", "removeall", "swap", "arrange"]
                .iter()
                .any(|command| first.eq_ignore_ascii_case(command))
        })
        || character
            .chars()
            .any(|c| c.is_control() || matches!(c, '$' | '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    Some(format!("$ai {name}"))
}

fn command_url(link: &str) -> Option<Url> {
    if link
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '$')
        || link.len() > 2048
    {
        return None;
    }
    let url = Url::parse(link).ok()?;
    let (_, ext) = url.path().rsplit_once('.')?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && ["png", "jpg", "jpeg", "gif", "webp"]
            .iter()
            .any(|format| ext.eq_ignore_ascii_case(format)))
    .then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};

    struct Mock {
        replies: RefCell<VecDeque<Result<Response, Error>>>,
        requested: RefCell<Vec<Endpoint>>,
    }

    impl Mock {
        fn new<const N: usize>(replies: [Result<Response, Error>; N]) -> Self {
            Self {
                replies: RefCell::new(VecDeque::from(replies)),
                requested: RefCell::default(),
            }
        }
    }

    impl Transport for Mock {
        fn send(
            &self,
            endpoint: Endpoint,
            _: &Token,
            _: &Request,
            _: &Control,
        ) -> Result<Response, Error> {
            self.requested.borrow_mut().push(endpoint);
            self.replies
                .borrow_mut()
                .pop_front()
                .expect("unexpected request")
        }
    }

    fn response(status: StatusCode, body: &[u8]) -> Result<Response, Error> {
        Ok(Response {
            status,
            retry_after: None,
            body: body.to_vec(),
        })
    }

    fn upload() -> Request {
        Request::Upload(Upload {
            path: PathBuf::from("fixture.gif"),
            bytes: 100,
            visibility: Visibility::Hidden,
            nsfw: false,
        })
    }

    #[test]
    fn mock_accepts_only_a_direct_service_link_and_never_returns_the_deletion_token() {
        let token = Token::parse("test-token-unique").unwrap();
        assert!(!format!("{token:?}").contains(token.value()));
        let mock = Mock::new([
            response(StatusCode::CREATED, br#"{"data":{"id":"newPost8","delete_url":"private-key","images":[{"link":"https://cdn.imgchest.com/files/image1.gif"}]}}"#),
            response(StatusCode::CREATED, br#"{"data":{"id":"newPost9","images":[{"link":"https://cdn.imgchest.com.evil.example/files/image1.gif"}]}}"#),
            response(StatusCode::OK, br#"{"data":{"id":7}}"#),
        ]);
        let control = Control::default();
        assert!(
            matches!(perform(&mock, &token, &upload(), &control), Ok(Outcome::Uploaded { direct: Some(link), post }) if link == "https://cdn.imgchest.com/files/image1.gif" && post == "https://imgchest.com/p/newPost8")
        );
        assert!(
            matches!(perform(&mock, &token, &upload(), &control), Ok(Outcome::Uploaded { direct: None, post }) if post == "https://imgchest.com/p/newPost9")
        );
        assert!(matches!(
            perform(&mock, &token, &Request::Verify, &control),
            Ok(Outcome::Verified)
        ));
    }

    #[test]
    fn account_verification_uses_observed_route_only_after_a_404() {
        let token = Token::parse("test-token").unwrap();
        let control = Control::default();
        let primary_missing = || response(StatusCode::NOT_FOUND, b"");
        for (reply, expected_auth_failure) in [
            (
                response(StatusCode::OK, br#"{"data":{"name":"example"}}"#),
                false,
            ),
            (response(StatusCode::UNAUTHORIZED, b""), true),
        ] {
            let mock = Mock::new([primary_missing(), reply]);
            let result = perform(&mock, &token, &Request::Verify, &control);
            if expected_auth_failure {
                assert!(matches!(result, Err(Error::Unauthorized)));
            } else {
                assert!(matches!(result, Ok(Outcome::Verified)));
            }
            assert_eq!(
                *mock.requested.borrow(),
                [Endpoint::Account, Endpoint::LegacyAccount]
            );
        }
        let mock = Mock::new([response(StatusCode::UNAUTHORIZED, b"")]);
        assert!(matches!(
            perform(&mock, &token, &Request::Verify, &control),
            Err(Error::Unauthorized)
        ));
        assert_eq!(*mock.requested.borrow(), [Endpoint::Account]);

        let mock = Mock::new([primary_missing()]);
        assert!(matches!(
            perform(&mock, &token, &upload(), &control),
            Err(Error::Http(404))
        ));
        assert_eq!(*mock.requested.borrow(), [Endpoint::Post]);
    }

    #[test]
    fn ambiguous_upload_failures_are_never_retried() {
        let token = Token::parse("test-token").unwrap();
        let control = Control::default();
        for reply in [
            response(StatusCode::INTERNAL_SERVER_ERROR, b""),
            response(StatusCode::OK, b"invalid JSON"),
            Err(Error::Network),
        ] {
            let mock = Mock::new([reply]);
            assert!(matches!(
                perform(&mock, &token, &upload(), &control),
                Err(Error::Uncertain)
            ));
        }
        for (status, key) in [
            (StatusCode::UNAUTHORIZED, "chest_auth_error"),
            (StatusCode::FORBIDDEN, "chest_auth_error"),
            (StatusCode::PAYLOAD_TOO_LARGE, "chest_large"),
            (StatusCode::TOO_MANY_REQUESTS, "chest_rate_limit"),
        ] {
            let mock = Mock::new([response(status, b"")]);
            assert!(
                matches!(perform(&mock, &token, &upload(), &control), Err(error) if error.key() == key)
            );
        }
        let mock = Mock::new([
            Ok(Response {
                status: StatusCode::TOO_MANY_REQUESTS,
                retry_after: Some(Duration::ZERO),
                body: Vec::new(),
            }),
            response(StatusCode::CREATED, br#"{"data":{"id":"newPost"}}"#),
        ]);
        assert!(matches!(
            perform(&mock, &token, &upload(), &control),
            Ok(Outcome::Uploaded { .. })
        ));
        assert!(mock.replies.borrow().is_empty());
    }

    #[test]
    fn command_rejects_separators_line_breaks_and_credentialed_links() {
        let link = "https://cdn.imgchest.com/files/image1.gif";
        assert_eq!(
            command("Luna Ñ", link).unwrap(),
            format!("$ai Luna Ñ $ {link}")
        );
        for name in [
            "",
            "Luna\n",
            "Luna $ Otra",
            "Luna\u{2028}Ext",
            "RemoveAll Luna",
        ] {
            assert!(command(name, link).is_none());
        }
        for url in [
            "http://cdn.imgchest.com/image.gif",
            "https://x:y@imgchest.com/image.png",
            "https://imgchest.com/p/example",
            "https://example.org/image.png?token=x",
            "https://example.org/a$.jpg",
        ] {
            assert!(command("Luna", url).is_none());
        }
    }

    #[test]
    fn counted_body_checks_cancellation_and_reports_sent_bytes() {
        let control = Control::default();
        let mut body = CountedRead {
            reader: b"abc".as_slice(),
            control: control.clone(),
        };
        let mut byte = [0; 1];
        body.read_exact(&mut byte).unwrap();
        assert_eq!(control.sent(), 1);
        control.cancel.cancel();
        assert!(body.read_exact(&mut byte).is_err());
        assert_eq!(control.sent(), 1);
    }
}
