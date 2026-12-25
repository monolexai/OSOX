use crate::device::{outcome_from_error_field, poll_device, PollOutcome};
use crate::error::Error;
use crate::http::{
    expires_at, https_only, now_ms, open_browser, post_form, req_str, DEFAULT_TOKEN_LIFETIME_SECS,
};
use crate::store::OAuthCred;
use serde_json::Value;

const XAI_CLIENT_ID: &str = "b1a00492-073a-47ea-816f-4c329264a828";
const XAI_SCOPE: &str = "openid profile email offline_access grok-cli:access api:access";
const XAI_DEVICE_CODE_URL: &str = "https://auth.x.ai/oauth2/device/code";
const XAI_TOKEN_URL: &str = "https://auth.x.ai/oauth2/token";

struct Device {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: u64,
    expires_in: u64,
}

pub fn login() -> Result<OAuthCred, Error> {
    let device = request_device_code()?;
    eprintln!("xAI login (device code)");
    eprintln!("  open: {}", device.verification_uri);
    eprintln!("  code: {}", device.user_code);
    open_browser(&device.verification_uri);
    poll_tokens(&device)
}

pub fn refresh(refresh_token: &str) -> Result<OAuthCred, Error> {
    refresh_at(XAI_TOKEN_URL,refresh_token)
}

pub fn refresh_at(token_url:&str,refresh_token:&str)->Result<OAuthCred,Error> {
    let v = post_form(
        token_url,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", XAI_CLIENT_ID),
            ("refresh_token", refresh_token),
        ],
    )?;
    cred_from_token(&v, Some(refresh_token))
}

fn request_device_code() -> Result<Device, Error> {
    let v = post_form(
        XAI_DEVICE_CODE_URL,
        &[
            ("client_id", XAI_CLIENT_ID),
            ("scope", XAI_SCOPE),
            ("referrer", "ox"),
        ],
    )?;
    let uri = https_only(
        req_str(&v, "verification_uri_complete").or_else(|_| req_str(&v, "verification_uri"))?,
    )?;
    Ok(Device {
        device_code: req_str(&v, "device_code")?,
        user_code: req_str(&v, "user_code")?,
        verification_uri: uri,
        interval: v["interval"].as_u64().filter(|n| *n > 0).unwrap_or(5),
        expires_in: v["expires_in"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| Error::Model("device expires_in missing".into()))?,
    })
}

fn poll_tokens(device: &Device) -> Result<OAuthCred, Error> {
    poll_device(device.interval, device.expires_in, || {
        let v = post_form(
            XAI_TOKEN_URL,
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", XAI_CLIENT_ID),
                ("device_code", &device.device_code),
            ],
        );
        match v {
            Ok(body) if body.get("access_token").is_some() => {
                Ok(PollOutcome::Done(cred_from_token(&body, None)?))
            }
            Ok(body) => Ok(outcome_from_error_field(
                body["error"].as_str().unwrap_or(""),
                body["interval"].as_u64(),
            )),
            Err(Error::Model(m)) if m.contains("authorization_pending") => Ok(PollOutcome::Pending),
            Err(e) => Err(e),
        }
    })
}

fn cred_from_token(body: &Value, previous_refresh: Option<&str>) -> Result<OAuthCred, Error> {
    let access = req_str(body, "access_token")?;
    let refresh = match body["refresh_token"].as_str() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => previous_refresh
            .map(str::to_string)
            .ok_or_else(|| Error::Model("refresh_token missing".into()))?,
    };
    let lifetime = body["expires_in"]
        .as_u64()
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_TOKEN_LIFETIME_SECS);
    Ok(OAuthCred::oauth(
        access,
        refresh,
        expires_at(now_ms(), lifetime),
    ))
}

