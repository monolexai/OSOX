use crate::device::{poll_device, PollOutcome};
use crate::error::Error;
use crate::http::{
    expires_at, now_ms, open_browser, post_form, post_json_status, req_str, urlencoding,
};
use crate::loopback::{accept_code_or_paste, bind_callback};
use std::io::IsTerminal;
use crate::pkce::{generate_pkce, random_hex};
use crate::store::OAuthCred;
use serde_json::{json, Value};

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const REDIRECT_URI: &str = "http://localhost:1455/auth/callback";
const SCOPE: &str = "openid profile email offline_access";
const DEVICE_USER_CODE_URL: &str = "https://auth.openai.com/api/accounts/deviceauth/usercode";
const DEVICE_TOKEN_URL: &str = "https://auth.openai.com/api/accounts/deviceauth/token";
const DEVICE_VERIFICATION_URI: &str = "https://auth.openai.com/codex/device";
const DEVICE_REDIRECT_URI: &str = "https://auth.openai.com/deviceauth/callback";

fn callback_host() -> String {
    crate::loopback::callback_host()
}

pub fn login() -> Result<OAuthCred, Error> {
    let host = callback_host();
    let listener = match bind_callback(&host, 1455) {
        Ok((listener, _)) => listener,
        Err(error) => {
            eprintln!("Cannot listen on {host}:1455 ({error}). Continuing with device-code sign-in.");
            return login_device();
        }
    };
    let pkce = generate_pkce()?;
    let state = random_hex(16)?;
    let url = format!(
        "{AUTHORIZE_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}&id_token_add_organizations=true&codex_cli_simplified_flow=true&originator=ox",
        urlencoding(CLIENT_ID),
        urlencoding(REDIRECT_URI),
        urlencoding(SCOPE),
        urlencoding(&pkce.challenge),
        urlencoding(&state),
    );
    eprintln!("OpenAI Codex login (PKCE loopback :1455)");
    eprintln!("  open: {url}");
    open_browser(&url);
    if std::io::stdin().is_terminal() {
        eprintln!("If sign-in opened on another machine, paste the callback URL or authorization code here.");
    }
    let (code, _) = accept_code_or_paste(listener, "/auth/callback", Some(&state))?;
    exchange(&code, &pkce.verifier, REDIRECT_URI)
}

pub fn login_device() -> Result<OAuthCred, Error> {
    let (status, v) = post_json_status(DEVICE_USER_CODE_URL, &json!({"client_id": CLIENT_ID}))?;
    if status == 404 {
        return Err(Error::Model(
            "OpenAI Codex device code login is not enabled for this server".into(),
        ));
    }
    if status / 100 != 2 {
        return Err(Error::Model(format!(
            "OpenAI Codex device code HTTP {status}"
        )));
    }
    let auth_id = req_str(&v, "device_auth_id")?;
    let user_code = req_str(&v, "user_code")?;
    let interval = v["interval"]
        .as_u64()
        .or_else(|| v["interval"].as_str().and_then(|s| s.trim().parse().ok()))
        .unwrap_or(5);
    eprintln!("OpenAI Codex login (device code)");
    eprintln!("  open: {DEVICE_VERIFICATION_URI}");
    eprintln!("  code: {user_code}");
    open_browser(DEVICE_VERIFICATION_URI);
    let pair = poll_device(interval.max(1), 15 * 60, || {
        let (st, body) = match post_json_status(
            DEVICE_TOKEN_URL,
            &json!({
                "device_auth_id": auth_id,
                "user_code": user_code,
            }),
        ) {
            Ok(answer) => answer,
            Err(Error::Model(_)) => return Ok(PollOutcome::Pending),
            Err(error) => return Err(error),
        };
        if st / 100 == 2 {
            let code = body["authorization_code"].as_str().unwrap_or("");
            let verifier = body["code_verifier"].as_str().unwrap_or("");
            if code.is_empty() || verifier.is_empty() {
                return Ok(PollOutcome::Fail(
                    "invalid device auth token response".into(),
                ));
            }
            return Ok(PollOutcome::Done((code.to_string(), verifier.to_string())));
        }
        if st == 403 || st == 404 || st >= 500 {
            return Ok(PollOutcome::Pending);
        }
        if st == 429 {
            return Ok(PollOutcome::SlowDown(None));
        }
        let err = body["error"]["code"]
            .as_str()
            .or_else(|| body["error"].as_str())
            .unwrap_or("");
        if err == "deviceauth_authorization_pending" {
            return Ok(PollOutcome::Pending);
        }
        if err == "slow_down" {
            return Ok(PollOutcome::SlowDown(None));
        }
        Ok(PollOutcome::Fail(format!(
            "OpenAI Codex device auth HTTP {st}"
        )))
    })?;
    exchange(&pair.0, &pair.1, DEVICE_REDIRECT_URI)
}

pub fn refresh(refresh_token: &str) -> Result<OAuthCred, Error> {
    let v = post_form(
        TOKEN_URL,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", CLIENT_ID),
        ],
    )?;
    cred_from_token(&v, Some(refresh_token))
}

fn exchange(code: &str, verifier: &str, redirect: &str) -> Result<OAuthCred, Error> {
    let v = post_form(
        TOKEN_URL,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT_ID),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect),
        ],
    )?;
    cred_from_token(&v, None)
}

fn cred_from_token(v: &Value, previous: Option<&str>) -> Result<OAuthCred, Error> {
    let access = req_str(v, "access_token")?;
    let refresh = match v["refresh_token"].as_str() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => previous
            .map(str::to_string)
            .ok_or_else(|| Error::Model("refresh_token missing".into()))?,
    };
    let lifetime = v["expires_in"].as_u64().filter(|n| *n > 0).unwrap_or(3600);
    let mut cred = OAuthCred::oauth(access.clone(), refresh, expires_at(now_ms(), lifetime));
    cred.account_id = account_id(&access);
    if cred.account_id.is_none() {
        return Err(Error::Model(
            "Failed to extract accountId from token".into(),
        ));
    }
    Ok(cred)
}

pub(crate) fn account_id(access: &str) -> Option<String> {
    let payload = access.split('.').nth(1)?;
    let padded = match payload.len() % 4 {
        0 => payload.to_string(),
        2 => format!("{payload}=="),
        3 => format!("{payload}="),
        _ => return None,
    };
    let b64 = padded.replace('-', "+").replace('_', "/");
    let raw = decode_b64(&b64)?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    v["https://api.openai.com/auth"]["chatgpt_account_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn decode_b64(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let a = val(bytes[i])?;
        let b = val(bytes[i + 1])?;
        let c = if bytes[i + 2] == b'=' {
            0
        } else {
            val(bytes[i + 2])?
        };
        let d = if bytes[i + 3] == b'=' {
            0
        } else {
            val(bytes[i + 3])?
        };
        out.push((a << 2) | (b >> 4));
        if bytes[i + 2] != b'=' {
            out.push((b << 4) | (c >> 2));
        }
        if bytes[i + 3] != b'=' {
            out.push((c << 6) | d);
        }
        i += 4;
    }
    Some(out)
}
