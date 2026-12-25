use crate::error::Error;
use crate::http::{open_browser, post_json, urlencoding};
use crate::loopback::{accept_code_or_paste, bind_callback};
use crate::pkce::generate_pkce;
use crate::store::OAuthCred;
use serde_json::json;
use std::io::IsTerminal;

const AUTHORIZE_URL: &str = "https://openrouter.ai/auth";
const TOKEN_URL: &str = "https://openrouter.ai/api/v1/auth/keys";

fn callback_host() -> String {
    crate::loopback::callback_host()
}

pub fn login() -> Result<OAuthCred, Error> {
    let pkce = generate_pkce()?;
    let host = callback_host();
    let (listener, port) = bind_callback(&host, 0)?;
    let redirect = format!("http://localhost:{port}/callback");
    let url = format!(
        "{AUTHORIZE_URL}?callback_url={}&code_challenge={}&code_challenge_method=S256",
        urlencoding(&redirect),
        urlencoding(&pkce.challenge),
    );
    eprintln!("OpenRouter login (PKCE loopback)");
    eprintln!("  open: {url}");
    if std::io::stdin().is_terminal() {
        eprintln!("If sign-in opened on another machine, paste the callback URL or authorization code here.");
    }
    open_browser(&url);
    let (code, _) = accept_code_or_paste(listener, "/callback", None)?;
    let v = post_json(
        TOKEN_URL,
        &json!({
            "code": code,
            "code_verifier": pkce.verifier,
            "code_challenge_method": "S256",
        }),
    )?;
    let key = v["key"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Error::Model("OpenRouter OAuth response carries no key".into()))?;
    Ok(OAuthCred::oauth(
        key.to_string(),
        String::new(),
        9_007_199_254_740_991,
    ))
}

pub fn refresh(_refresh: &str) -> Result<OAuthCred, Error> {
    Err(Error::Model(
        "OpenRouter OAuth issues a permanent key; re-login instead of refresh".into(),
    ))
}
