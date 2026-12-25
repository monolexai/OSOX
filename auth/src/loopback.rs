use crate::error::Error;
use crate::oauth::oauth_page::{oauth_error_html, oauth_success_html};
use std::io::{self, IsTerminal, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub fn callback_host() -> String {
    std::env::var("OX_OAUTH_CALLBACK_HOST").unwrap_or_else(|_| "127.0.0.1".into())
}

pub fn bind_callback(host: &str, port: u16) -> Result<(TcpListener, u16), Error> {
    let listener = TcpListener::bind((host, port)).map_err(|e| Error::Io(e.to_string()))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| Error::Io(e.to_string()))?;
    let bound = listener
        .local_addr()
        .map_err(|e| Error::Io(e.to_string()))?;
    Ok((listener, bound.port()))
}

pub fn accept_code_or_paste(
    listener: TcpListener,
    path: &str,
    expected_state: Option<&str>,
) -> Result<(String, Option<String>), Error> {
    let expected = expected_state.map(str::to_string);
    let path = path.to_string();
    let (tx, rx) = mpsc::channel();
    let tx_loop = tx.clone();
    let expected_loop = expected.clone();
    thread::spawn(move || {
        let r = accept_code(listener, &path, expected_loop.as_deref());
        let _ = tx_loop.send(r);
    });
    if io::stdin().is_terminal() {
        let expected_paste = expected.clone();
        thread::spawn(move || loop {
            let mut line = String::new();
            match io::stdin().read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let (code, st) = parse_authorization_input(line.trim());
            let Some(code) = code else {
                continue;
            };
            if let (Some(exp), Some(got)) = (expected_paste.as_deref(), st.as_deref()) {
                if exp != got {
                    crate::interaction::terminal_output(format_args!("this code belongs to another login attempt; paste the one from this attempt:\n"));
                    continue;
                }
            }
            let st = st.or_else(|| expected_paste.clone());
            let _ = tx.send(Ok((code, st)));
            return;
        });
    }
    rx.recv_timeout(Duration::from_secs(5 * 60))
        .map_err(|_| Error::Model("OAuth callback timed out".into()))?
}

pub fn parse_authorization_input(input: &str) -> (Option<String>, Option<String>) {
    let value = input.trim();
    if value.is_empty() {
        return (None, None);
    }
    if value.contains('?') {
        if let Some((_, q)) = value.split_once('?') {
            return (query_param(q, "code"), query_param(q, "state"));
        }
    }
    if let Some((c, s)) = value.split_once('#') {
        if !c.is_empty() {
            return (Some(c.to_string()), Some(s.to_string()));
        }
    }
    if value.contains("code=") {
        return (query_param(value, "code"), query_param(value, "state"));
    }
    (Some(value.to_string()), None)
}

pub fn accept_code(
    listener: TcpListener,
    path: &str,
    expected_state: Option<&str>,
) -> Result<(String, Option<String>), Error> {
    let deadline = Instant::now() + Duration::from_secs(5 * 60);
    loop {
        if Instant::now() > deadline {
            return Err(Error::Model("OAuth callback timed out".into()));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let target = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("");
                let (got_path, query) = split_target(target);
                if got_path != path {
                    send_html(
                        &mut stream,
                        "404 Not Found",
                        &oauth_error_html("not found", None),
                    );
                    continue;
                }
                let code = query_param(query, "code");
                let state = query_param(query, "state");
                if let (Some(exp), Some(st)) = (expected_state, state.as_deref()) {
                    if exp != st {
                        send_html(
                            &mut stream,
                            "400 Bad Request",
                            &oauth_error_html("state mismatch", None),
                        );
                        continue;
                    }
                }
                let Some(code) = code else {
                    let reason = url::form_urlencoded::parse(query.as_bytes())
                        .filter(|(key, _)| key == "error" || key == "error_description")
                        .map(|(_, value)| value.into_owned())
                        .collect::<Vec<_>>()
                        .join(": ");
                    send_html(
                        &mut stream,
                        "400 Bad Request",
                        &oauth_error_html("missing code", None),
                    );
                    return Err(Error::Model(if reason.is_empty() {
                        "Missing authorization code".into()
                    } else {
                        format!("Authorization was not granted: {reason}")
                    }));
                };
                send_html(
                    &mut stream,
                    "200 OK",
                    &oauth_success_html("ok - you can close this window"),
                );
                return Ok((code, state));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(Error::Io(e.to_string())),
        }
    }
}

fn send_html(stream: &mut impl Write, status: &str, html: &str) {
    let body = html.as_bytes();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}

fn split_target(target: &str) -> (&str, &str) {
    match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key && !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

