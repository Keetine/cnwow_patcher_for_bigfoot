//! One bounded loopback request per connection. No file, command or argument is accepted.
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpStream},
    time::{Duration, Instant},
};

const LIMIT: usize = 8192;
const TIMEOUT: Duration = Duration::from_millis(750);

struct Request<'a> {
    origin: &'static str,
    // An OPTIONS preflight never dispatches an action.
    action: Option<&'a str>,
}

// Ok(None) means that the request is incomplete. Reject ambiguous framing before reading a body.
fn parse<'a>(data: &'a [u8], host: &str, token: &str) -> Result<Option<Request<'a>>, ()> {
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut req = httparse::Request::new(&mut headers);
    let httparse::Status::Complete(offset) = req.parse(data).map_err(|_| ())? else {
        return Ok(None);
    };
    let single = |name: &str| {
        let mut matches = req
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        let value = matches.next().map(|h| h.value);
        if matches.next().is_some() {
            Err(())
        } else {
            Ok(value)
        }
    };
    if req.version != Some(1)
        || !matches!(req.path, Some("/status" | "/start" | "/stop"))
        || single("Host")? != Some(host.as_bytes())
        || single("Transfer-Encoding")?.is_some()
        || single("Content-Encoding")?.is_some()
    {
        return Err(());
    }
    let origin = match single("Origin")? {
        Some(b"http://bigfoot.test") => "http://bigfoot.test",
        Some(b"https://bigfoot.test") => "https://bigfoot.test",
        _ => return Err(()),
    };
    let body = &data[offset..];
    let len = single("Content-Length")?;
    if req.method == Some("OPTIONS") {
        if !body.is_empty()
            || !matches!(len, None | Some(b"0"))
            || single("Access-Control-Request-Method")? != Some(b"POST")
            || single("Access-Control-Request-Headers")?
                .is_some_and(|h| !h.eq_ignore_ascii_case(b"content-type"))
        {
            return Err(());
        }
        return Ok(Some(Request {
            origin,
            action: None,
        }));
    }
    if req.method != Some("POST")
        || len != Some(b"64")
        || !single("Content-Type")?
            .is_some_and(|v| v.eq_ignore_ascii_case(b"text/plain;charset=UTF-8"))
        || token.len() != 64
        || !token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(());
    }
    if body.len() < 64 {
        return Ok(None);
    }
    if body != token.as_bytes() {
        return Err(());
    }
    Ok(Some(Request {
        origin,
        action: req.path,
    }))
}

pub fn serve(
    mut stream: TcpStream,
    token: &str,
    mut action: impl FnMut(&str) -> Value,
) -> io::Result<()> {
    let local = stream.local_addr()?;
    if local.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) || !stream.peer_addr()?.ip().is_loopback() {
        return Ok(());
    }
    stream.set_nonblocking(false)?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let host = local.to_string();
    let deadline = Instant::now() + TIMEOUT;
    let mut buffer = [0u8; LIMIT];
    let mut used = 0;
    while used < LIMIT {
        // A slow sender cannot reset the entire budget by sending one more byte.
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        stream.set_read_timeout(Some(remaining))?;
        let n = stream.read(&mut buffer[used..])?;
        if n == 0 || Instant::now() > deadline {
            return Ok(());
        }
        used += n;
        let request = match parse(&buffer[..used], &host, token) {
            Ok(None) => continue,
            Err(()) => break,
            Ok(Some(request)) => request,
        };
        let cors = format!("Access-Control-Allow-Origin: {}\r\nVary: Origin\r\nConnection: close\r\nCache-Control: no-store\r\n", request.origin);
        let response = match request.action {
            None => format!("HTTP/1.1 204 No Content\r\n{cors}Access-Control-Allow-Methods: POST\r\nAccess-Control-Allow-Headers: Content-Type\r\n\r\n"),
            Some(path) => {
                let json = action(path).to_string();
                format!("HTTP/1.1 200 OK\r\n{cors}Content-Type: application/json;charset=UTF-8\r\nContent-Length: {}\r\n\r\n{json}", json.len())
            }
        };
        return stream.write_all(response.as_bytes());
    }
    stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    const HOST: &str = "127.0.0.1:57102";
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn post(host: &str) -> String {
        format!("POST /start HTTP/1.1\r\nHost: {host}\r\nOrigin: http://bigfoot.test\r\nContent-Type: text/plain;charset=UTF-8\r\nContent-Length: 64\r\n\r\n{TOKEN}")
    }

    #[test]
    fn accepts_fragmented_posts_and_only_the_three_actions() {
        let msg = post(HOST);
        for n in 0..msg.len() {
            assert!(parse(&msg.as_bytes()[..n], HOST, TOKEN).unwrap().is_none());
        }
        for path in ["/start", "/stop", "/status"] {
            let request = msg.replace("/start", path);
            let result = parse(request.as_bytes(), HOST, TOKEN).unwrap().unwrap();
            assert_eq!(result.action, Some(path));
        }
    }

    #[test]
    fn rejects_untrusted_or_ambiguous_requests() {
        let msg = post(HOST);
        for bad in [
            msg.replace("POST", "GET"),
            msg.replace("/start", "/start?exe=foo"),
            msg.replace("/start", "/open"),
            msg.replace(HOST, "localhost:57102"),
            msg.replace("57102", "57103"),
            msg.replace("bigfoot.test", "bigfoot.test.example"),
            msg.replace("Origin:", "X-Origin:"),
            msg.replace("Content-Length:", "X-Length:"),
            msg.replace(": 64", ": 65"),
            msg.replace("text/plain;charset=UTF-8", "application/json"),
            msg.replace(TOKEN, &"0".repeat(64)),
            format!("{msg}x"),
            format!("{msg}{msg}"),
            msg.replace("Host:", "Transfer-Encoding: chunked\r\nHost:"),
            msg.replace("Host:", "host: 127.0.0.1:57102\r\nHost:"),
            msg.replace("Origin:", "origin: http://bigfoot.test\r\nOrigin:"),
            msg.replace("Content-Length:", "content-length: 64\r\nContent-Length:"),
            msg.replace(
                "Content-Type:",
                "content-type: text/plain;charset=UTF-8\r\nContent-Type:",
            ),
        ] {
            assert!(parse(bad.as_bytes(), HOST, TOKEN).is_err());
        }
        let invalid = TOKEN.to_uppercase();
        assert!(parse(msg.replace(TOKEN, &invalid).as_bytes(), HOST, &invalid).is_err());
    }

    #[test]
    fn preflight_has_no_action() {
        let msg = format!("OPTIONS /stop HTTP/1.1\r\nHost: {HOST}\r\nOrigin: https://bigfoot.test\r\nAccess-Control-Request-Method: POST\r\n\r\n");
        let request = parse(msg.as_bytes(), HOST, TOKEN).unwrap().unwrap();
        assert_eq!(request.origin, "https://bigfoot.test");
        assert_eq!(request.action, None);
        assert!(parse(msg.replace("POST", "PUT").as_bytes(), HOST, TOKEN).is_err());
    }

    #[test]
    fn replies_to_an_authenticated_loopback_post_then_closes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        let (server, _) = listener.accept().unwrap();
        server.set_nonblocking(true).unwrap();
        client
            .write_all(post(&addr.to_string()).as_bytes())
            .unwrap();
        let mut calls = 0;
        serve(server, TOKEN, |path| {
            calls += 1;
            assert_eq!(path, "/start");
            serde_json::json!({"running": true})
        })
        .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert_eq!(calls, 1);
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response.contains("Access-Control-Allow-Origin: http://bigfoot.test\r\n"));
        assert!(response.ends_with("\r\n\r\n{\"running\":true}"));
    }
}
