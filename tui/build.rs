fn main() {
    println!("cargo:rerun-if-changed=openclis.json");
    let card = serde_json::from_str::<serde_json::Value>(include_str!("openclis.json")).unwrap_or_default();
    let version = card["version"].as_str().unwrap_or(env!("CARGO_PKG_VERSION"));
    println!("cargo:rustc-env=OPENCLIS_CARD_VERSION={version}");
}
