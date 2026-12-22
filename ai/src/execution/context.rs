use crate::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone)]
pub struct ExecutionContext {
    pub policy: super::ExecutionPolicy,
    memory: Option<Arc<oxv1_memory::Quota>>,
    cancel: Arc<AtomicBool>,
    native_sync: bool,
    direct_http: bool,
    #[cfg(feature = "async-transport")]
    pub(crate) codex_effort: Option<String>,
    #[cfg(feature = "async-transport")]
    pub response_history: Option<crate::response_history::HistoryRange>,
    #[cfg(feature = "async-transport")]
    pub(crate) direct_peer: Option<Arc<str>>,
    #[cfg(feature = "async-transport")]
    pub(crate) http_client: Option<reqwest::Client>,
    #[cfg(feature = "async-transport")]
    native_thread: Option<Arc<str>>,
    #[cfg(feature = "async-transport")]
    inherited_cache: Option<Arc<crate::prompt_cache::InheritedCacheRoute>>,
    #[cfg(feature = "async-transport")]
    auth_dispatch: Option<AuthDispatchControl>,
}

#[cfg(feature = "async-transport")]
#[derive(Clone)]
enum AuthDispatchControl {
    Default {
        ticket: monolex_auth::AuthDispatchTicket,
        policy: monolex_auth::AuthDispatchPolicy,
        output: tokio::sync::mpsc::Sender<AuthDispatchEvent>,
    },
    Standby {
        ticket: monolex_auth::StandbyDispatchTicket,
        output: tokio::sync::mpsc::Sender<StandbyAuthDispatchEvent>,
    },
}

#[cfg(feature = "async-transport")]
pub struct AuthDispatchEvent {
    pub receipt: monolex_auth::AuthDispatchReceipt,
    pub boundary: String,
    pub acknowledge: tokio::sync::oneshot::Sender<Result<(), String>>,
}

#[cfg(feature = "async-transport")]
pub struct StandbyAuthDispatchEvent {
    pub receipt: monolex_auth::StandbyDispatchReceipt,
    pub boundary: String,
    pub acknowledge: tokio::sync::oneshot::Sender<Result<(), String>>,
}

pub struct ParserGuard {
    _memory: crate::budget::MemoryGuard,
}

pub struct EncodedRequest(crate::budget::ProviderBytes);
impl AsRef<[u8]> for EncodedRequest {
    fn as_ref(&self) -> &[u8] { self.0.as_slice() }
}
impl EncodedRequest {
    pub fn into_bytes(self) -> bytes::Bytes { bytes::Bytes::from_owner(self) }

    #[cfg(feature = "async-transport")]
    pub fn into_http_body(self) -> reqwest::Body { self.into_bytes().into() }
}

impl ExecutionContext {
    pub fn new(
        policy: super::ExecutionPolicy,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        Self {
            policy,
            memory: crate::budget::memory_owner(),
            cancel,
            native_sync: false,
            direct_http: false,
            #[cfg(feature = "async-transport")]
            codex_effort: None,
            #[cfg(feature = "async-transport")]
            response_history: None,
            #[cfg(feature = "async-transport")]
            direct_peer: None,
            #[cfg(feature = "async-transport")]
            http_client: None,
            #[cfg(feature = "async-transport")]
            native_thread: None,
            #[cfg(feature = "async-transport")]
            inherited_cache: None,
            #[cfg(feature = "async-transport")]
            auth_dispatch: None,
        }
    }

    pub fn cancellation(&self) -> Arc<AtomicBool> { self.cancel.clone() }

    #[cfg(feature = "async-transport")]
    pub fn with_codex_effort(mut self, effort: Option<String>) -> Self {
        self.codex_effort = effort;
        self
    }

    #[cfg(feature = "async-transport")]
    pub fn with_inherited_cache(mut self, route: Option<crate::prompt_cache::InheritedCacheRoute>) -> Self {
        self.inherited_cache = route.map(Arc::new);
        self
    }

    #[cfg(feature = "async-transport")]
    pub(crate) fn with_native_thread(mut self, thread: Option<&str>) -> Self {
        self.native_thread = thread.map(Arc::from);
        self
    }

    #[cfg(feature = "async-transport")]
    pub(crate) fn thread(&self) -> Option<&str> { self.native_thread.as_deref() }

    #[cfg(feature = "async-transport")]
    pub(crate) fn cache_routing(&self, origin: &crate::ProviderOrigin, base: &str, auth: &monolex_auth::RequestAuth)
        -> Option<crate::prompt_cache::CacheRouting>
    {
        crate::prompt_cache::CacheRouting::resolve(self.native_thread.as_deref(), self.inherited_cache.as_deref(),
            origin, base, auth)
    }

    pub fn with_direct_http(mut self) -> Self { self.direct_http = true; self }

    #[cfg(feature = "async-transport")]
    pub fn with_direct_http_peer(mut self, peer: impl Into<Arc<str>>) -> Self {
        self.direct_http = true;
        self.direct_peer = Some(peer.into());
        self.http_client = None;
        self
    }

    #[cfg(feature = "async-transport")]
    pub(crate) fn direct_http(&self) -> bool { self.direct_http }

    pub(crate) fn with_native_sync(mut self) -> Self { self.native_sync = true; self }
    #[cfg(feature = "async-transport")]
    pub(crate) async fn admit_http_request(&self, boundary: &str) -> Result<(), Error> {
        if self.native_sync && crate::sync_auth::reserve_http()? { return Ok(()); }
        self.admit_auth_dispatch(boundary).await
    }

    #[cfg(feature = "async-transport")]
    pub fn with_auth_dispatch(mut self, ticket: monolex_auth::AuthDispatchTicket,
        policy: monolex_auth::AuthDispatchPolicy,
        output: tokio::sync::mpsc::Sender<AuthDispatchEvent>) -> Self {
        self.auth_dispatch = Some(AuthDispatchControl::Default { ticket, policy, output });
        self
    }

    #[cfg(feature = "async-transport")]
    pub fn with_standby_auth_dispatch(mut self,
        ticket: monolex_auth::StandbyDispatchTicket,
        output: tokio::sync::mpsc::Sender<StandbyAuthDispatchEvent>) -> Self {
        self.auth_dispatch = Some(AuthDispatchControl::Standby { ticket, output });
        self
    }

    #[cfg(feature = "async-transport")]
    pub(crate) async fn admit_auth_dispatch(&self, boundary: &str) -> Result<(), Error> {
        self.check()?;
        if let Some(AuthDispatchControl::Standby { ticket, output }) = self.auth_dispatch.clone() {
            if self.native_sync {
                return Err(Error::Custody("standby dispatch requires asynchronous receipt custody".into()));
            }
            return self.admit_standby_auth_dispatch(ticket, output, boundary).await;
        }
        if self.native_sync { return crate::sync_auth::admit(); }
        let Some(AuthDispatchControl::Default { ticket, policy, output }) = self.auth_dispatch.clone() else { return Ok(()); };
        let prepared_ticket = ticket.clone();
        let mut receipt = self.join_dispatch_worker(tokio::task::spawn_blocking(move || monolex_auth::admit_dispatch(&prepared_ticket, policy))).await?;
        let verdict = receipt.ensure_admitted();
        if verdict.is_ok() {
            receipt.status = monolex_auth::AuthDispatchStatus::DispatchPrepared;
            receipt.admitted_observation = None;
        }
        let (acknowledge, accepted) = tokio::sync::oneshot::channel();
        self.wait_for_dispatch(output.send(AuthDispatchEvent { receipt, boundary: boundary.into(), acknowledge }))
            .await?.map_err(|_| Error::Custody("auth dispatch receipt owner closed".into()))?;
        self.wait_for_dispatch(accepted).await?.map_err(|_| Error::Custody("auth dispatch receipt was not acknowledged".into()))?
            .map_err(|_| Error::Custody("auth dispatch receipt persistence failed".into()))?;
        verdict.map_err(Error::from)?;
        self.check()?;
        let receipt = self.join_dispatch_worker(tokio::task::spawn_blocking(move || monolex_auth::admit_dispatch(&ticket, policy))).await?;
        self.check()?;
        let verdict = receipt.ensure_admitted();
        let (acknowledge, accepted) = tokio::sync::oneshot::channel();
        output.try_send(AuthDispatchEvent { receipt, boundary: boundary.into(), acknowledge })
            .map_err(|_| Error::Custody("auth dispatch receipt owner unavailable at transport admission".into()))?;
        if verdict.is_err() {
            self.wait_for_dispatch(accepted).await?.map_err(|_| Error::Custody("auth refusal receipt was not acknowledged".into()))?
                .map_err(|_| Error::Custody("auth refusal receipt persistence failed".into()))?;
        }
        verdict.map_err(Error::from)
    }

    #[cfg(feature = "async-transport")]
    async fn admit_standby_auth_dispatch(&self,
        ticket: monolex_auth::StandbyDispatchTicket,
        output: tokio::sync::mpsc::Sender<StandbyAuthDispatchEvent>,
        boundary: &str) -> Result<(), Error> {
        let prepared_ticket = ticket.clone();
        let mut receipt = self.join_dispatch_worker(tokio::task::spawn_blocking(move ||
            monolex_auth::admit_standby_dispatch(&prepared_ticket))).await?;
        let verdict = receipt.ensure_admitted();
        if verdict.is_ok() {
            receipt.dispatch.status = monolex_auth::AuthDispatchStatus::DispatchPrepared;
            receipt.dispatch.admitted_observation = None;
        }
        let (acknowledge, accepted) = tokio::sync::oneshot::channel();
        self.wait_for_dispatch(output.send(StandbyAuthDispatchEvent {
            receipt, boundary: boundary.into(), acknowledge,
        })).await?.map_err(|_| Error::Custody("standby dispatch receipt owner closed".into()))?;
        self.wait_for_dispatch(accepted).await?
            .map_err(|_| Error::Custody("standby dispatch receipt was not acknowledged".into()))?
            .map_err(|_| Error::Custody("standby dispatch receipt persistence failed".into()))?;
        verdict.map_err(Error::from)?;
        self.check()?;
        let receipt = self.join_dispatch_worker(tokio::task::spawn_blocking(move ||
            monolex_auth::admit_standby_dispatch(&ticket))).await?;
        self.check()?;
        let verdict = receipt.ensure_admitted();
        let (acknowledge, accepted) = tokio::sync::oneshot::channel();
        output.try_send(StandbyAuthDispatchEvent {
            receipt, boundary: boundary.into(), acknowledge,
        }).map_err(|_| Error::Custody("standby dispatch receipt owner unavailable at transport admission".into()))?;
        if verdict.is_err() {
            self.wait_for_dispatch(accepted).await?
                .map_err(|_| Error::Custody("standby refusal receipt was not acknowledged".into()))?
                .map_err(|_| Error::Custody("standby refusal receipt persistence failed".into()))?;
        }
        verdict.map_err(Error::from)
    }

    #[cfg(feature = "async-transport")]
    async fn join_dispatch_worker<T>(&self, worker: tokio::task::JoinHandle<T>) -> Result<T, Error> {
        let result = worker.await;
        self.check()?;
        result.map_err(|_| Error::Custody("auth dispatch worker failed".into()))
    }

    #[cfg(feature = "async-transport")]
    async fn wait_for_dispatch<T>(&self, future: impl std::future::Future<Output = T>) -> Result<T, Error> {
        tokio::pin!(future);
        loop {
            self.check()?;
            tokio::select! {
                result = &mut future => { self.check()?; return Ok(result); },
                _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
            }
        }
    }

    pub fn cancel(&self) { self.cancel.store(true, Ordering::SeqCst); }

    pub fn check(&self) -> Result<(), Error> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(Error::Deny("aborted".into()))
        } else if self.native_sync {
            crate::sync_auth::check_cancelled()
        } else {
            Ok(())
        }
    }

    pub fn bind_parser_thread(&self) -> ParserGuard {
        ParserGuard {
            _memory: crate::budget::bind_memory(self.memory.clone()),
        }
    }

    pub fn encode_owned<T: serde::Serialize>(&self, value: &T) -> Result<EncodedRequest, Error> {
        self.encode_messages(value,&[])
    }

    pub(crate) fn encode_messages<T: serde::Serialize>(&self, value: &T, messages:&[crate::LlmMsg]) -> Result<EncodedRequest, Error> {
        self.check()?;
        let _parser = self.bind_parser_thread();
        let bytes = match crate::budget::encode_messages(value,messages) {
            Err(Error::Limited(_)) if self.native_sync && crate::sync_auth::flush_prepared()? => {
                crate::budget::encode_messages(value,messages)?
            }
            result => result?,
        };
        self.check()?;
        Ok(EncodedRequest(bytes))
    }

    pub fn encode<T: serde::Serialize>(&self, value: &T) -> Result<Vec<u8>, Error> {
        self.check()?;
        let bytes = crate::budget::encode_request(value)?;
        self.check()?;
        Ok(bytes)
    }
}

