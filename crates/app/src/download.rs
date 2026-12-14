use std::{
    io::{self, Read, Seek, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use melondae_media::ExportControl;
use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    header::{ACCEPT, LOCATION},
};

const MAX_DOWNLOAD: u64 = 100 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("use a direct HTTP or HTTPS URL without authentication")]
    Url,
    #[error("the destination is not a public address")]
    Local,
    #[error("redirect does not contain a permitted URL")]
    Redirect,
    #[error("the download exceeds the public file size limit")]
    TooLarge,
    #[error("download cancelled")]
    Cancelled,
    #[error("connection, certificate or DNS verification failed")]
    Network,
    #[error("HTTP error {0}")]
    Http(u16),
    #[error("the response contains an HTML page")]
    Page,
    #[error(transparent)]
    Media(#[from] melondae_media::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub fn fetch(
    text: &str,
    directory: &Path,
    control: &ExportControl,
) -> Result<tempfile::NamedTempFile, DownloadError> {
    fetch_with(text, directory, control, request)
}

pub fn thumbnail_bytes(url: &Url, control: &ExportControl) -> Result<Vec<u8>, DownloadError> {
    const LIMIT: u64 = 1024 * 1024;
    let deadline = Instant::now() + Duration::from_secs(6);
    let response = request(url, permitted_host(url)?, deadline, control)?;
    if !response.status.is_success() {
        return Err(DownloadError::Http(response.status.as_u16()));
    }
    if response.content_length.is_some_and(|bytes| bytes > LIMIT) {
        return Err(DownloadError::TooLarge);
    }
    let mut bytes = Vec::new();
    stream(
        response.body,
        &mut bytes,
        || check(control, deadline),
        LIMIT,
    )?;
    Ok(bytes)
}

struct Incoming<B> {
    status: StatusCode,
    location: Option<String>,
    content_length: Option<u64>,
    body: B,
}

fn fetch_with<B: Read>(
    text: &str,
    directory: &Path,
    control: &ExportControl,
    mut send: impl FnMut(
        &Url,
        Option<&str>,
        Instant,
        &ExportControl,
    ) -> Result<Incoming<B>, DownloadError>,
) -> Result<tempfile::NamedTempFile, DownloadError> {
    let mut url = parse(text)?;
    let deadline = Instant::now() + TIMEOUT;
    std::fs::create_dir_all(directory)?;
    for hop in 0..=5 {
        check(control, deadline)?;
        let host = permitted_host(&url)?;
        let reply = send(&url, host, deadline, control)?;
        check(control, deadline)?;
        if reply.status.is_redirection() {
            let location = reply.location.as_deref().ok_or(DownloadError::Redirect)?;
            if hop == 5 {
                return Err(DownloadError::Redirect);
            }
            let redirect = url.join(location).map_err(|_| DownloadError::Redirect)?;
            url = parse(redirect.as_str())?;
            continue;
        }
        if !reply.status.is_success() {
            return Err(DownloadError::Http(reply.status.as_u16()));
        }
        if reply
            .content_length
            .is_some_and(|length| length > MAX_DOWNLOAD)
        {
            return Err(DownloadError::TooLarge);
        }
        let mut file = tempfile::Builder::new()
            .prefix("url-")
            .suffix(".media")
            .tempfile_in(directory)?;
        stream(
            reply.body,
            file.as_file_mut(),
            || check(control, deadline),
            MAX_DOWNLOAD,
        )?;
        let disk = file.as_file_mut();
        disk.rewind()?;
        let mut prefix = [0; 512];
        let bytes = disk.read(&mut prefix)?;
        if is_html(&prefix[..bytes]) {
            return Err(DownloadError::Page);
        }
        check(control, deadline)?;
        file.as_file().sync_all()?;
        return Ok(file);
    }
    Err(DownloadError::Redirect)
}

fn permitted_host(url: &Url) -> Result<Option<&str>, DownloadError> {
    let host = url.host_str().ok_or(DownloadError::Url)?;
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return public(ip).then_some(None).ok_or(DownloadError::Local);
    }
    if !host.contains('.')
        || [".localhost", ".local", ".internal", ".lan", ".home"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
    {
        return Err(DownloadError::Local);
    }
    Ok(Some(host))
}

fn request(
    url: &Url,
    host: Option<&str>,
    deadline: Instant,
    control: &ExportControl,
) -> Result<Incoming<Response>, DownloadError> {
    let mut builder = Client::builder()
        .no_proxy()
        .user_agent(crate::USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5));
    if let Some(host) = host {
        let port = url.port_or_known_default().ok_or(DownloadError::Url)?;
        let addresses = resolve(host, port, deadline, control)?;
        builder = builder.resolve_to_addrs(host, &addresses);
    }
    check(control, deadline)?;
    let client = builder
        .timeout(deadline.saturating_duration_since(Instant::now()))
        .build()
        .map_err(|_| DownloadError::Network)?;
    let body = client
        .get(url.clone())
        .header(ACCEPT, "image/*, video/*, application/octet-stream")
        .send()
        .map_err(|_| {
            if control.is_cancelled() {
                DownloadError::Cancelled
            } else {
                DownloadError::Network
            }
        })?;
    Ok(Incoming {
        status: body.status(),
        location: body
            .headers()
            .get(LOCATION)
            .and_then(|header| header.to_str().ok())
            .map(str::to_owned),
        content_length: body.content_length(),
        body,
    })
}

fn parse(raw: &str) -> Result<Url, DownloadError> {
    if raw.len() > 4096 {
        return Err(DownloadError::Url);
    }
    let mut url = Url::parse(raw.trim()).map_err(|_| DownloadError::Url)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
    {
        return Err(DownloadError::Url);
    }
    // Remove the terminal DNS dot before applying the address pin to the request hostname.
    if let Some(host) = url.host_str().filter(|host| host.ends_with('.')) {
        let normalized = host.trim_end_matches('.').to_owned();
        url.set_host(Some(&normalized))
            .map_err(|_| DownloadError::Url)?;
    }
    url.set_fragment(None);
    Ok(url)
}

fn check(control: &ExportControl, deadline: Instant) -> Result<(), DownloadError> {
    if control.is_cancelled() {
        return Err(DownloadError::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(DownloadError::Network);
    }
    Ok(())
}

fn resolve(
    host: &str,
    port: u16,
    deadline: Instant,
    control: &ExportControl,
) -> Result<Vec<SocketAddr>, DownloadError> {
    let (tx, rx) = mpsc::sync_channel(1);
    let host = host.to_owned();
    thread::Builder::new()
        .name("melondae-dns".into())
        .spawn(move || {
            let result = (host.as_str(), port)
                .to_socket_addrs()
                .map(|items| items.take(64).collect::<Vec<_>>());
            let _ = tx.send(result);
        })?;
    loop {
        check(control, deadline)?;
        match rx.recv_timeout(Duration::from_millis(75)) {
            Ok(Ok(addresses)) if !addresses.is_empty() => {
                if addresses.iter().any(|address| !public(address.ip())) {
                    return Err(DownloadError::Local);
                }
                return Ok(addresses);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => return Err(DownloadError::Network),
        }
    }
}

fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, ..]
            | [192, 88, 99, ..]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, ..]
            | [203, 0, 113, ..]
    )
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return public_v4(mapped);
    }
    let [first, second, ..] = ip.segments();
    first & 0xe000 == 0x2000
        && !matches!(
            (first, second),
            (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0x0fff)
        )
}

fn stream(
    mut input: impl Read,
    mut output: impl Write,
    mut check: impl FnMut() -> Result<(), DownloadError>,
    maximum: u64,
) -> Result<(), DownloadError> {
    let mut buffer = [0; 64 * 1024];
    let mut total = 0;
    loop {
        check()?;
        let count = match input.read(&mut buffer) {
            Ok(count) => count,
            Err(_) => {
                check()?;
                return Err(DownloadError::Network);
            }
        };
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > maximum {
            return Err(DownloadError::TooLarge);
        }
        output.write_all(&buffer[..count])?;
    }
    Ok(())
}

fn is_html(prefix: &[u8]) -> bool {
    let prefix = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(prefix);
    let prefix = prefix.trim_ascii_start();
    [b"<!doctype html".as_slice(), b"<html", b"<head", b"<body"]
        .iter()
        .any(|tag| {
            prefix
                .get(..tag.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(tag))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_a_web_page_from_an_image_at_the_same_url() {
        let dir = tempfile::tempdir().unwrap();
        let control = ExportControl::default();
        let url = "https://example.org/download";
        let html = b"\xef\xbb\xbf \r\n<!DOCTYPE HTML><html><body>Sign in</body></html>";
        let result = fetch_with(url, dir.path(), &control, |_, _, _, _| {
            Ok(Incoming {
                status: StatusCode::OK,
                location: None,
                content_length: None,
                body: html.as_slice(),
            })
        });
        assert!(matches!(result, Err(DownloadError::Page)));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        let image = include_bytes!("../../../tests/fixtures/animation/grid.webp");
        let file = fetch_with(url, dir.path(), &control, |_, _, _, _| {
            Ok(Incoming {
                status: StatusCode::OK,
                location: None,
                content_length: None,
                body: image.as_slice(),
            })
        })
        .unwrap();
        assert_eq!(std::fs::read(file.path()).unwrap(), image);
        assert!(melondae_media::open_animation(file.path()).is_ok());
    }

    #[test]
    fn checks_redirect_destination_before_request_and_size_before_creating_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let request_url = "https://example.org/source.png";
        let control = ExportControl::default();
        let mut requests = 0;
        let redirected = fetch_with(request_url, dir.path(), &control, |url, _, _, _| {
            requests += 1;
            assert_eq!(url.as_str(), request_url);
            Ok(Incoming {
                status: StatusCode::FOUND,
                location: Some("http://127.0.0.1/asset.png".into()),
                content_length: None,
                body: io::empty(),
            })
        });
        assert!(matches!(redirected, Err(DownloadError::Local)));
        assert_eq!(requests, 1);
        let huge = fetch_with(request_url, dir.path(), &control, |_, _, _, _| {
            Ok(Incoming {
                status: StatusCode::OK,
                location: None,
                content_length: Some(MAX_DOWNLOAD + 1),
                body: io::empty(),
            })
        });
        assert!(matches!(huge, Err(DownloadError::TooLarge)));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn local_and_special_use_addresses_are_rejected_across_ip_families() {
        for address in [
            "127.1.2.3",
            "10.36.4.5",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "198.18.0.1",
            "203.0.113.7",
            "::1",
            "::ffff:127.0.0.1",
            "fe80::1",
            "fc00::4",
            "2001:db8::1",
            "2002:7f00:1::1",
            "3fff::5",
        ] {
            assert!(!public(address.parse().unwrap()), "{address}");
        }
        assert!(public("8.8.8.8".parse().unwrap()));
        assert!(public("2606:4700::1111".parse().unwrap()));
    }

    #[test]
    fn real_bytes_and_cancellation_guard_streaming_before_writing() {
        let mut output = Vec::new();
        assert!(matches!(
            stream(b"large".as_slice(), &mut output, || Ok(()), 4),
            Err(DownloadError::TooLarge)
        ));
        assert!(output.is_empty());
        assert!(matches!(
            stream(
                b"byte".as_slice(),
                &mut output,
                || Err(DownloadError::Cancelled),
                4
            ),
            Err(DownloadError::Cancelled)
        ));
        assert!(parse("file:///C:/data.png").is_err());
        assert!(parse("https://user:password@example.net/image.png").is_err());
    }
}
