use ox_auth::{
    bearer_for, exit_code, list_stored, login, login_kind, login_provider_rows, logout,
    logout_provider, Error,
};
use std::io::{self, IsTerminal};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let err = dispatch(&args);
    if let Err(e) = err {
        eprintln!("{e}");
        std::process::exit(exit_code(&e));
    }
}

fn dispatch(args: &[String]) -> Result<(), Error> {
    let parts: Vec<&str> = args.iter().map(String::as_str).collect();
    match parts.as_slice() {
        [] | ["--help"] | ["-h"] => {
            println!("{}", include_str!("initiate/initiate.md"));
            println!("Per-kind logout: ox-auth logout <provider> --kind oauth|api_key [--org <reference>]");
            Ok(())
        }
        ["--version"] => { println!("ox-auth {}", env!("CARGO_PKG_VERSION")); Ok(()) }
        ["login"] => login("xai"),
        ["login", provider] => login(provider),
        ["login", provider, "--api-key"] => login_kind(provider, true),
        ["logout"] => logout(),
        ["logout", provider] => logout_provider(provider),
        ["logout", provider, "--kind", kind] => logout_kind(provider, kind, None),
        ["logout", provider, "--kind", kind, "--org", organization] => logout_kind(provider, kind, Some(organization)),
        ["standby-key", action, provider] => standby_key(action, provider, None),
        ["standby-key", action, provider, "--org", organization] => {
            standby_key(action, provider, Some(organization))
        }
        ["bearer"] => {
            let _ = bearer_for("xai")?;
            eprintln!("ok");
            Ok(())
        }
        ["bearer", "--print"] => print_bearer("xai"),
        ["bearer", provider, "--print"] => print_bearer(provider),
        ["bearer", provider] => {
            let _ = bearer_for(provider)?;
            eprintln!("ok");
            Ok(())
        }
        ["providers"] => {
            for row in login_provider_rows() {
                println!("{}", row.line());
            }
            Ok(())
        }
        ["logged-in"] => {
            for row in list_stored()? {
                println!("{}", row.line());
            }
            Ok(())
        }
        _ => {
            eprintln!("{}", include_str!("initiate/initiate.md"));
            Err(Error::Usage("usage".into()))
        }
    }
}

fn logout_kind(provider: &str, kind: &str, organization: Option<&str>) -> Result<(), Error> {
    let kind = match kind {
        "api_key" => ox_auth::CredentialKind::ApiKey,
        "oauth" => ox_auth::CredentialKind::OAuth,
        _ => return Err(Error::Usage("logout --kind requires api_key or oauth".into())),
    };
    let removed = ox_auth::logout_provider_kind(provider, kind, organization)?;
    eprintln!("{}", if removed { "ok removed selected stored credential kind" } else { "ok selected stored credential kind already absent" });
    Ok(())
}

fn standby_key(action: &str, provider: &str, organization: Option<&str>) -> Result<(), Error> {
    if !matches!(action, "save" | "status" | "delete") {
        return Err(Error::Usage("standby-key requires save, status or delete".into()));
    }
    let primary = ox_auth::probe_dispatch_ticket(provider)?
        .ok_or_else(|| Error::Custody("a stored primary OAuth selection is required".into()))?;
    match action {
        "save" => {
            ox_auth::probe_standby_api_key(&primary, organization)?;
            let key = ox_auth::SecretString::new(ox_auth::prompt_secret("Standby API key:")?);
            ox_auth::save_standby_api_key(&primary, organization, &key)?;
            eprintln!("ok saved standby API key");
        }
        "status" => {
            let present = ox_auth::probe_standby_api_key(&primary, organization)?.is_some();
            println!("{}", if present { "available" } else { "absent" });
        }
        "delete" => {
            let deleted = ox_auth::delete_standby_api_key(&primary, organization)?;
            eprintln!("{}", if deleted { "ok removed standby API key" } else { "ok already absent" });
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn print_bearer(provider: &str) -> Result<(), Error> {
    if !io::stdout().is_terminal() {
        return Err(Error::Usage("bearer --print requires a tty".into()));
    }
    println!("{}", bearer_for(provider)?);
    Ok(())
}
