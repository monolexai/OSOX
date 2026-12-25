use crate::management::Target;
use crate::management::{Query, Snapshot};
use std::sync::mpsc::{self, Receiver};
use std::{collections::BTreeMap, path::PathBuf};
#[derive(Default)]
pub(crate) struct Observation {
    pub snapshot: Snapshot,
    pub routes: BTreeMap<Target, PathBuf>,
    pub opens: BTreeMap<Target, PathBuf>,
}

pub(crate) struct Read {
    pub query: Query,
    receiver: Receiver<Result<Observation, String>>,
}
impl Read {
    pub fn start(query: Query, endpoint: Option<PathBuf>) -> Self {
        let (send, receiver) = mpsc::sync_channel(1);
        let work = query.clone();
        let spawned = std::thread::Builder::new()
            .name("ox-management-observer".into())
            .spawn(move || {
                let _ = send.send(read(&work, endpoint.as_deref()));
            });
        if let Err(error) = spawned {
            let (send, receiver) = mpsc::sync_channel(1);
            let _ = send.send(Err(error.to_string()));
            return Self {
                query,
                receiver,
            };
        }
        Self {
            query,
            receiver,
        }
    }
    pub fn poll(&self) -> Option<Result<Observation, String>> {
        match self.receiver.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("management worker disconnected".into()))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}
fn read(query: &Query, endpoint: Option<&std::path::Path>) -> Result<Observation, String> {
    let roots = crate::live::list_living()?;
    let mut result = Snapshot {
        scope: "local runtime brokers".into(),
        ..Default::default()
    };
    let mut routes = BTreeMap::new();
    let mut opens = BTreeMap::new();
    let mut scopes = std::collections::BTreeSet::new();
    for root in roots
        .iter()
        .filter(|root| endpoint.is_none_or(|path| root.socket == path))
    {
        let mut page = query.clone();
        let mut cursors = std::collections::BTreeSet::new();
        let mut observer = None;
        loop {
            match socket_query(&mut observer, &root.socket, &page) {
                Ok(snapshot) => {
                    scopes.insert(crate::management::preview(&snapshot.scope));
                    result.warnings.extend(snapshot.warnings);
                    for task in snapshot.tasks {
                        routes.insert(task.target.clone(), root.socket.clone());
                        if task.parent.is_none() && task.target.session_id == root.session_id {
                            opens.insert(task.target.clone(), root.socket.clone());
                        }
                        crate::management::merge_task(
                            &mut result.tasks,
                            task,
                            matches!(query, Query::Detail { .. }),
                        );
                    }
                    let Some(cursor) = snapshot.next_cursor else {
                        break;
                    };
                    let next = match query {
                        Query::List { limit, .. } => Query::List {
                            cursor: Some(cursor.clone()),
                            limit: *limit,
                        },
                        Query::Detail { target, .. } => Query::Detail {
                            target: target.clone(),
                            cursor: Some(cursor.clone()),
                        },
                        _ => break,
                    };
                    if !cursors.insert(cursor) {
                        result.warnings.push(format!(
                            "{}: the inventory gave the same cursor twice; later rows were not read",
                            root.session_id
                        ));
                        break;
                    }
                    page = next;
                }
                Err(error) => {
                    result
                        .warnings
                        .push(format!("{}: {error}", root.session_id));
                    break;
                }
            }
        }
    }

    if !scopes.is_empty() {
        result.scope = format!(
            "local runtime brokers; owner scopes: {}",
            scopes.into_iter().collect::<Vec<_>>().join("; ")
        );
    }
    let top: Vec<_> = result
        .tasks
        .iter()
        .filter(|task| task.parent.is_none())
        .collect();
    result.loaded_roots =
        if result.warnings.is_empty() && top.iter().all(|task| task.loaded.is_some()) {
            Some(top.iter().filter(|task| task.loaded == Some(true)).count())
        } else {
            None
        };
    result.freshness = if result.warnings.is_empty() {
        crate::management::Freshness::Snapshot
    } else {
        crate::management::Freshness::Unknown
    };
    result.observed_at_ms = Some(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    );
    Ok(Observation {
        snapshot: result,
        routes,
        opens,
    })
}
#[cfg(unix)]
struct Observer {
    stream: std::os::unix::net::UnixStream,
    reader: std::io::BufReader<std::os::unix::net::UnixStream>,
    asked: u64,
}
#[cfg(not(unix))]
type Observer = ();
#[cfg(unix)]
fn socket_query(
    observer: &mut Option<Observer>,
    path: &std::path::Path,
    query: &Query,
) -> Result<Snapshot, String> {
    use ox_protocol::ui::Intent;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let observer = match observer {
        Some(observer) => observer,
        None => {
            let mut stream = UnixStream::connect(crate::socket_address::SocketAddress::of(path).path()).map_err(|e| e.to_string())?;
            stream
                .set_read_timeout(Some(std::time::Duration::from_millis(2000)))
                .map_err(|e| e.to_string())?;
            stream
                .set_write_timeout(Some(std::time::Duration::from_millis(2000)))
                .map_err(|e| e.to_string())?;
            let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
            let mut line = String::new();
            reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if line.is_empty() {
                return Err("owner closed before hello".into());
            }
            stream
                .write_all(Intent::Observe.raw_line()?.as_bytes())
                .map_err(|e| e.to_string())?;
            observer.insert(Observer {
                stream,
                reader,
                asked: 0,
            })
        }
    };
    observer.asked += 1;
    let id = format!("management-observe-{}", observer.asked);
    let mut request = Intent::Agent {
        request: serde_json::json!({"op":"management_observe","query":query}),
    }
    .to_value();
    request["id"] = serde_json::json!(id);
    observer
        .stream
        .write_all(
            ox_protocol::serialize_json_line(&request)
                .map_err(|e| e.to_string())?
                .as_bytes(),
        )
        .map_err(|e| e.to_string())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(2500);
    let mut line = String::new();
    loop {
        if std::time::Instant::now() >= deadline {
            return Err("management observation timed out".into());
        }
        line.clear();
        if observer.reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("management owner closed".into());
        }
        let value: serde_json::Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if value.get("id").and_then(|v| v.as_str()) != Some(id.as_str()) {
            continue;
        }
        if value.get("success").and_then(|v| v.as_bool()) == Some(false) {
            return Err(value
                .get("error")
                .map_or_else(|| "management query refused".into(), ToString::to_string));
        }
        let data = value
            .get("data")
            .cloned()
            .ok_or("management response missing data")?;
        let snapshot: Snapshot = serde_json::from_value(data)
            .map_err(|e| format!("invalid management response: {e}"))?;
        return Ok(snapshot);
    }
}
#[cfg(not(unix))]
fn socket_query(
    _: &mut Option<Observer>,
    _: &std::path::Path,
    _: &Query,
) -> Result<Snapshot, String> {
    Err("runtime socket observation unavailable on this platform".into())
}

