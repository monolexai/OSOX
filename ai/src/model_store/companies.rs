use super::listing;
use crate::providers::catalog::{catalog_models, embedded_catalog};
use ox_auth::{Error, LoginRow, Server};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const SOURCE: &str = "https://models.dev/api.json";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const PLACES: [(&str, &str, &str); 6] = [
    ("aihubmix", "aihubmix", "https://aihubmix.com/v1"),
    ("cohere", "cohere", "https://api.cohere.ai/compatibility/v1"),
    ("deepinfra", "deepinfra", "https://api.deepinfra.com/v1/openai"),
    ("perplexity", "perplexity", "https://api.perplexity.ai"),
    ("venice", "venice", "https://api.venice.ai/api/v1"),
    ("zai-api", "zai", "https://api.z.ai/api/paas/v4"),
];

pub fn login_rows() -> Vec<LoginRow> {
    let mut rows = ox_auth::login_provider_rows();
    if rows.iter().any(|row| !row.address.is_empty()) {
        for row in &mut rows {
            let ids: Vec<&str> = catalog_models(&row.id).unwrap_or(&[]).iter().map(|entry| entry.id.as_str())
                .filter(|id| listing::converses(id)).collect();
            row.models = ids.join(" ");
        }
    }
    rows
}

pub fn more_rows(agent_dir: &Path) -> Result<Vec<LoginRow>, Error> {
    let known = known(agent_dir)?;
    let carried: Vec<&str> = embedded_catalog().map(|catalog| catalog.models().map(|entry| entry.base_url.as_str()).collect()).unwrap_or_default();
    let saved = ox_auth::servers();
    let mut rows: Vec<LoginRow> = known.as_object().into_iter().flatten().filter_map(|(id, company)| {
        let placed = PLACES.iter().find(|(_, from, _)| from == id);
        let address = match placed {
            Some((_, _, address)) => address,
            None => company["api"].as_str().filter(|_| company["npm"] == "@ai-sdk/openai-compatible" || company["npm"] == "@ai-sdk/openai")?,
        }.trim_end_matches('/');
        let id = placed.map_or(id.as_str(), |(id, _, _)| id);
        if !address.starts_with("https://") || address.contains('$') || carried.contains(&address) || catalog_models(id).is_ok()
            || carried.iter().any(|base| address.strip_suffix("/v1") == Some(*base)) || saved.iter().any(|server| server.id == id) || id == "perplexity-agent" { return None; }
        let variable = company["env"][0].as_str()?;
        let ids: Vec<&str> = company["models"].as_object()?.iter().filter(|(_, model)| talks(model)).map(|(id, _)| id.as_str()).collect();
        if ids.is_empty() { return None; }
        Some(LoginRow {
            id: id.into(),
            name: company["name"].as_str().unwrap_or(id).into(),
            kind: "api_key",
            how: "key",
            state: if std::env::var(variable).is_ok_and(|key| !key.trim().is_empty()) { "environment" } else { "" },
            variable: variable.into(),
            page: company["doc"].as_str().unwrap_or_default().into(),
            address: address.into(),
            models: ids.join(" "),
            server_status: "",
        })
    }).collect();
    rows.sort_by_key(|row| row.name.to_ascii_lowercase());
    Ok(rows)
}

pub(super) fn plain(id: &str) -> String {
    id.rsplit('/').next().unwrap_or(id).to_ascii_lowercase().replace('.', "-")
}

fn talks(model: &Value) -> bool {
    model["status"] != "deprecated" && model["id"].as_str().is_some_and(listing::converses) && listing::answers_chat(model)
}

pub(super) fn rows_of(server: &Server, listed: Result<Value, Error>, agent_dir: &Path) -> Result<(Vec<Value>,bool), Error> {
    let known = known(agent_dir).unwrap_or_default();
    let from = PLACES.iter().find(|(id, _, _)| *id == server.id).map_or(server.id.as_str(), |(_, from, _)| from);
    let models = &known[from]["models"];
    let described: Vec<&Value> = models.as_object().into_iter().flatten().map(|(_, model)| model).collect();
    let priced = described.iter().any(|model| model["cost"]["input"].as_f64().is_some_and(|cost| cost > 0.0));
    let told = |id: &str| {
        let mut row = described.iter().find(|model| model["id"] == id)
            .or_else(|| described.iter().find(|model| model["id"].as_str().is_some_and(|known| plain(known) == plain(id))))
            .map_or_else(|| json!({}), |model| (*model).clone());
        if row["cost"]["input"].as_f64() == Some(0.0) && row["cost"]["output"].as_f64() == Some(0.0) { row["free"] = json!(priced); }
        if row["reasoning"] == false { row["reasoning_options"] = json!([{"values":[]}]); }
        row
    };
    let mut seen = BTreeSet::new();
    let mut public_only = false;
    let mut rows = match listed {
        Ok(listed) if listing::rows(&listed).is_some() => listing::rows(&listed).unwrap_or_default().into_iter().filter_map(|own| {
            let id = own["id"].as_str().or_else(|| own["slug"].as_str()).or_else(|| own["name"].as_str())?;
            if !listing::converses(id) || !listing::answers_chat(own) || !seen.insert(id.to_owned()) { return None; }
            let mut row = told(id);
            for (field, value) in own.as_object()?.iter().filter(|(_, value)| !value.is_null()) { row[field] = value.clone(); }
            row["id"] = json!(id);
            listing::answers_chat(&row).then_some(row)
        }).collect::<Vec<_>>(),
        Err(refused @ Error::Deny(_)) => return Err(refused),
        Ok(_) if described.is_empty() => return Err(Error::Model(format!("{} answered without a list of models", server.address))),
        Err(silent) if described.is_empty() => return Err(silent),
        _ => {
            eprintln!("Models: Using the public catalog. Access has not been verified.");
            public_only = true;
            described.iter().filter(|model| talks(model)).filter_map(|model| Some(told(model["id"].as_str()?))).collect()
        }
    };
    rows.sort_by(|left, right| right["release_date"].as_str().cmp(&left["release_date"].as_str()));
    Ok((rows,public_only))
}

fn known(agent_dir: &Path) -> Result<Value, Error> {
    let path = agent_dir.join("companies.json");
    let kept = || serde_json::from_slice::<Value>(&std::fs::read(&path).ok()?).ok();
    let young = std::fs::metadata(&path).and_then(|file| file.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < DAY));
    if let Some(known) = young.then(kept).flatten() { return Ok(known); }
    let bytes = match download() {
        Ok(bytes) => bytes,
        Err(error) => return kept().ok_or(error),
    };
    let Some(read) = serde_json::from_slice::<Value>(&bytes).ok().filter(|data| {
        data.as_object().is_some_and(|companies| companies.values().any(|company|
            company["models"].as_object().is_some_and(|models| models.values().any(talks))))
    }) else {
        return kept().ok_or_else(|| Error::Model(format!("{SOURCE} answered without a list")));
    };
    let part = agent_dir.join(format!(".companies-{}.tmp", uuid::Uuid::new_v4()));
    if std::fs::create_dir_all(agent_dir).and_then(|()| std::fs::write(&part, &bytes)).and_then(|()| std::fs::rename(&part, &path)).is_err() {
        let _ = std::fs::remove_file(&part);
    }
    Ok(read)
}

fn download() -> Result<Vec<u8>, Error> {
    let response = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).build().get(SOURCE).call()
        .map_err(|error| Error::Model(match error {
            ureq::Error::Status(status, _) => format!("{SOURCE} answered HTTP {status}"),
            ureq::Error::Transport(_) => format!("No answer from {SOURCE}"),
        }))?;
    let mut bytes = Vec::new();
    response.into_reader().take(256 * 1024 * 1024).read_to_end(&mut bytes).map_err(|_| Error::Model(format!("{SOURCE} stopped answering")))?;
    Ok(bytes)
}
