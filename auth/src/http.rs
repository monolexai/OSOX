use crate::error::Error;
use serde_json::{json, Value};
use std::process::Command;
#[cfg(any(target_os = "macos", windows))]
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn agent() -> Result<ureq::Agent, Error> {
    bounded_agent(Duration::from_secs(60))
}

fn bounded_agent(deadline: Duration) -> Result<ureq::Agent, Error> {
    let builder = ureq::AgentBuilder::new();
    #[cfg(any(target_os = "macos", windows))]
    let builder = {
    let tls = ureq::native_tls::TlsConnector::new().map_err(|e| Error::Io(e.to_string()))?;
        builder.tls_connector(Arc::new(tls))
    };
    Ok(builder
        .timeout_connect(Duration::from_secs(15).min(deadline))
        .timeout_read(Duration::from_secs(30).min(deadline))
        .timeout_write(Duration::from_secs(30).min(deadline))
        .timeout(deadline)
        .build())
}

fn response_json(response:ureq::Response,tolerate_invalid:bool)->Result<Value,Error> {
    let result=response.into_json();
    match result {
        Ok(value)=>Ok(value),
        Err(_) if tolerate_invalid=>Ok(json!({})),
        Err(error)=>Err(Error::Model(error.to_string())),
    }
}

pub const REFRESH_SKEW_MS: u64 = 5 * 60 * 1000;
pub const DEFAULT_TOKEN_LIFETIME_SECS: u64 = 3600;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn expires_at(now: u64, lifetime_secs: u64) -> u64 {
    now.saturating_add(
        lifetime_secs
            .saturating_mul(1000)
            .saturating_sub(REFRESH_SKEW_MS),
    )
}

pub fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).status();
    #[cfg(windows)]
    let _ = Command::new("rundll32.exe").arg("url.dll,FileProtocolHandler").arg(url).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(url).status();
}

pub fn urlencoding(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<Value, Error> {
    let body = fields
        .iter()
        .map(|(k, v)| format!("{}={}", urlencoding(k), urlencoding(v)))
        .collect::<Vec<_>>()
        .join("&");
    match agent()?
        .post(url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_string(&body)
    {
        Ok(resp) => response_json(resp,false),
        Err(ureq::Error::Status(_, resp)) => response_json(resp,true),
        Err(e) => Err(Error::Model(e.to_string())),
    }
}

pub fn post_json(url: &str, body: &Value) -> Result<Value, Error> {
    Ok(post_json_status(url, body)?.1)
}

pub fn post_json_status(url: &str, body: &Value) -> Result<(u16, Value), Error> {
    match agent()?
        .post(url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_json(body.clone())
    {
        Ok(resp) => {
            let status = resp.status();
            let v = response_json(resp,false)?;
            Ok((status, v))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let v = response_json(resp,true)?;
            Ok((code, v))
        }
        Err(e) => Err(Error::Model(e.to_string())),
    }
}

pub fn https_only(raw: String) -> Result<String, Error> {
    if raw.starts_with("https://") {
        Ok(raw)
    } else {
        Err(Error::Model("Untrusted verification URI".into()))
    }
}

pub fn req_str(v: &Value, field: &str) -> Result<String, Error> {
    v[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            let answer = [&v["error"], &v["error"]["message"], &v["error_description"], &v["message"]]
                .into_iter()
                .filter_map(Value::as_str)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(": ");
            if answer.is_empty() {
                Error::Model(format!("missing {field}"))
            } else {
                Error::Deny(format!("the server answered: {answer}"))
            }
        })
}

#[derive(Debug, PartialEq, Eq)]
pub enum PollSignal {
    Pending,
    SlowDown,
    Denied,
    Expired,
    Other(String),
    Empty,
}

pub fn classify_poll_error(err: &str) -> PollSignal {
    match err {
        "authorization_pending" => PollSignal::Pending,
        "slow_down" => PollSignal::SlowDown,
        "access_denied" | "authorization_denied" => PollSignal::Denied,
        "expired_token" => PollSignal::Expired,
        other if !other.is_empty() => PollSignal::Other(other.to_string()),
        _ => PollSignal::Empty,
    }
}

