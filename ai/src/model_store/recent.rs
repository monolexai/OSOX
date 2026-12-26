use serde_json::Value;
use std::{io::{Read,Write},path::Path};

const LIMIT: usize = 20;
pub fn load(agent_dir: &Path) -> Result<Vec<String>,String> {
    let path=agent_dir.join("recent-models.json");
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.len()>64*1024 =>
            return Err("recent model history is not a bounded regular file".into()),
        Ok(_)=>{},
        Err(error) if error.kind()==std::io::ErrorKind::NotFound=>return Ok(vec![]),
        Err(error)=>return Err(error.to_string()),
    }
    let mut bytes=Vec::new();
    std::fs::File::open(&path).map_err(|e|e.to_string())?.take(64*1024+1)
        .read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>64*1024 {return Err("recent model history exceeds its bound".into());}
    let mut values:Vec<String>=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
    if values.iter().any(|v|v.len()>1024 || v.chars().any(char::is_control)) {
        return Err("recent model history is malformed".into());
    }
    values.truncate(LIMIT);
    Ok(values)
}

pub fn used_last(agent_dir: &Path, usable: impl Fn(&str, &str) -> bool) -> Option<(String, String)> {
    load(agent_dir).ok()?.iter().filter_map(|used| used.split_once('/')).find(|(provider, id)| usable(provider, id))
        .map(|(provider, id)| (provider.to_owned(), id.to_owned()))
}

pub fn record(agent_dir:&Path,provider:&str,model:&str)->Result<(),String> {
    let key=format!("{provider}/{model}");
    if key.len()>1024 || key.chars().any(char::is_control) {
        return Err("invalid recent model identity".into());
    }
    let mut recent=load(agent_dir)?;
    recent.retain(|old|old!=&key);
    recent.insert(0,key); recent.truncate(LIMIT);
    std::fs::create_dir_all(agent_dir).map_err(|e|e.to_string())?;
    let temporary=agent_dir.join(format!(".recent-models-{}.tmp",uuid::Uuid::new_v4()));
    let result=(||{
        let mut options=std::fs::OpenOptions::new();options.write(true).create_new(true);
        #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
        let mut file=options.open(&temporary).map_err(|e|e.to_string())?;
        file.write_all(&serde_json::to_vec(&recent).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        file.sync_all().map_err(|e|e.to_string())?;
        std::fs::rename(&temporary,agent_dir.join("recent-models.json")).map_err(|e|e.to_string())
    })();
    if result.is_err(){let _=std::fs::remove_file(&temporary);}
    result
}

pub fn values(agent_dir:&Path)->Value {
    serde_json::json!(load(agent_dir).unwrap_or_default())
}
