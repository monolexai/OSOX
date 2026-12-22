use crate::{prompt_cache::CacheRouting, AssistantTurn, ProviderOrigin};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Write};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex, OnceLock,
};
use std::time::{Duration, Instant};

pub(super) type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[derive(Clone, Hash, Eq, PartialEq)]
pub(super) struct Key {
    endpoint: String,
    model: String,
    thread: String,
    route: String,
    credential_revision: String,
}

impl Key {
    pub(super) fn new(
        endpoint: &str,
        origin: &ProviderOrigin,
        routing: Option<&CacheRouting>,
    ) -> Option<Self> {
        let routing = routing?;
        let credential_revision = routing.credential_revision.clone()?;
        Some(Self {
            endpoint: endpoint.into(),
            model: origin.model.clone(),
            thread: routing.thread_id.clone(),
            route: routing.cache_key.clone(),
            credential_revision,
        })
    }
}

pub(super) fn runtime() -> Option<&'static tokio::runtime::Runtime> {
    static IO: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    IO.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("ox-provider-io")
            .enable_all()
            .build()
            .ok()
    })
    .as_ref()
}

struct Idle {
    socket: Socket,
    cursor: Option<Cursor>,
    sequence: u64,
    expires: Option<Instant>,
    expiry: Option<tokio::task::AbortHandle>,
}

fn idle() -> &'static Mutex<HashMap<Key, Idle>> {
    static SOCKETS: OnceLock<Mutex<HashMap<Key, Idle>>> = OnceLock::new();
    SOCKETS.get_or_init(Default::default)
}

pub(super) fn sequence() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) fn take(key: &Key) -> Option<(Socket, Option<Cursor>)> {
    let slot = idle()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(key)?;
    if let Some(expiry) = slot.expiry { expiry.abort(); }
    slot.expires.is_none_or(|expires| expires > Instant::now()).then_some((slot.socket, slot.cursor))
}

pub(super) fn keep(
    key: Key,
    socket: Socket,
    cursor: Option<Cursor>,
    sequence: u64,
    lifetime: Option<Duration>,
) {
    let Some(runtime) = runtime() else { return };
    let expires = match lifetime {
        Some(lifetime) => match Instant::now().checked_add(lifetime) {
            Some(expires) => Some(expires),
            None => return,
        },
        None => None,
    };
    let mut slots = idle().lock().unwrap_or_else(|p| p.into_inner());
    if slots
        .get(&key)
        .is_some_and(|entry| entry.sequence > sequence)
    {
        return;
    }
    let expiring_key = key.clone();
    let expiry = expires.map(|expires| runtime
        .spawn(async move {
            tokio::time::sleep_until(tokio::time::Instant::from_std(expires)).await;
            let mut slots = idle().lock().unwrap_or_else(|p| p.into_inner());
            if slots
                .get(&expiring_key)
                .is_some_and(|entry| entry.sequence == sequence)
            {
                slots.remove(&expiring_key);
            }
        })
        .abort_handle());
    if let Some(old) = slots.insert(
        key,
        Idle {
            socket,
            cursor,
            sequence,
            expires,
            expiry,
        },
    ) {
        if let Some(expiry) = old.expiry { expiry.abort(); }
    }
}

pub(super) struct Cursor {
    response_id: String,
    fields: [u8; 32],
    inputs: usize,
    prefix: [u8; 32],
}

pub(super) struct Sent {
    fields: [u8; 32],
    inputs: usize,
    prefix: Sha256,
}

fn hash_item(hash: &mut impl Write, item: &Value) -> Option<()> {
    serde_json::to_writer(&mut *hash, item).ok()?;
    hash.write_all(&[0]).ok()
}

impl Sent {
    pub(super) fn prepare(body: &mut Value, previous: Option<&Cursor>) -> Option<(Self, bool)> {
        let params: BTreeMap<_, _> = body
            .as_object()?
            .iter()
            .filter(|(key, _)| key.as_str() != "input")
            .collect();
        let mut header = BufWriter::new(Sha256::new());
        serde_json::to_writer(&mut header, &params).ok()?;
        let fields = header.into_inner().ok()?.finalize().into();
        let items = body.get_mut("input")?.as_array_mut()?;
        let inputs = items.len();
        let previous = previous.filter(|p| p.fields == fields && p.inputs <= inputs);
        let mut prefix = BufWriter::new(Sha256::new());
        let mut matched = None;
        for (i, item) in items.iter().enumerate() {
            hash_item(&mut prefix, item)?;
            if let Some(p) = previous.filter(|p| p.inputs == i + 1) {
                prefix.flush().ok()?;
                if <[u8; 32]>::from(prefix.get_ref().clone().finalize()) == p.prefix {
                    matched = Some(p);
                }
            }
        }
        if let Some(p) = matched {
            items.drain(..p.inputs);
            body["previous_response_id"] = Value::String(p.response_id.clone());
        }
        Some((
            Self {
                fields,
                inputs,
                prefix: prefix.into_inner().ok()?,
            },
            matched.is_some(),
        ))
    }

    pub(super) fn finish(
        mut self,
        origin: &ProviderOrigin,
        turn: &AssistantTurn,
    ) -> Option<Cursor> {
        if turn.raw_stop_reason.as_deref() != Some("completed") {
            return None;
        }
        let (source, items) = turn.provider_content.as_deref()?.as_responses()?;
        if source != origin {
            return None;
        }
        for item in items {
            hash_item(&mut self.prefix, item)?;
        }
        Some(Cursor {
            response_id: turn.response_id.clone()?,
            fields: self.fields,
            inputs: self.inputs + items.len(),
            prefix: self.prefix.finalize().into(),
        })
    }
}

pub(super) fn rejected_cursor(event: &Value) -> bool {
    let code = event
        .pointer("/error/code")
        .or_else(|| event.pointer("/response/error/code"))
        .and_then(Value::as_str);
    matches!(event["type"].as_str(), Some("error" | "response.failed"))
        && matches!(
            code,
            Some(
                "previous_response_not_found"
                    | "invalid_previous_response_id"
                    | "previous_response_id_not_found"
            )
        )
}
