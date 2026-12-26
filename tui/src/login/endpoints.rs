use std::path::PathBuf;
use serde::Deserialize;

#[derive(Deserialize)]
struct Endpoints { routes: Vec<Route> }

#[derive(Deserialize)]
struct Route { host_name: String, generation: String, program: PathBuf }

pub(super) fn selected(host: &str, generation: &str) -> Option<PathBuf> {
    let encoded = std::env::var("OX_AUTH_ENDPOINTS").ok()?;
    let endpoints: Endpoints = serde_json::from_str(&encoded).ok()?;
    endpoints.routes.into_iter()
        .find(|route| route.host_name == host && route.generation == generation)
        .map(|route| route.program)
}
