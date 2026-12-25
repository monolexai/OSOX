use crate::Error;
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, marker::PhantomData, rc::Rc, time::Duration};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub http_idle_timeout_ms: Option<u64>,
}
impl Settings {
    pub fn is_default(&self) -> bool { self == &Self::default() }
    pub fn validate(&self) -> Result<(), Error> {
        match self.transport.as_str() {
            "" | "auto" | "sse" => Ok(()),
            #[cfg(feature = "websocket")]
            "websocket" => Ok(()),
            _ => Err(Error::Usage("unsupported native transport; use a value from supportedTransports (cached WebSocket is unavailable)".into())),
        }
    }
    pub fn validate_for(&self, provider: &str, model: &str) -> Result<(), Error> {
        self.validate()?;
        if self.transport == "websocket" && !supported_transports(provider,model).contains(&"websocket") {
            return Err(Error::Usage(format!("WebSocket transport is unavailable for {provider}/{model}")));
        }
        Ok(())
    }
}
pub fn supported_transports(provider: &str, model: &str) -> &'static [&'static str] {
    if cfg!(feature="websocket") && matches!(provider,"openai"|"openai-codex")
        && matches!(crate::resolve_api(provider,model),Ok(crate::Api::OpenaiResponses|crate::Api::OpenaiCodexResponses)) {
        &["auto","sse","websocket"]
    } else { &["auto","sse"] }
}
pub(crate) fn current() -> Settings { SETTINGS.with(|slot|slot.borrow().clone().unwrap_or_default()) }
pub(crate) fn uses_websocket(provider: &str, model: &str) -> Result<bool, Error> {
    let settings = current(); settings.validate_for(provider,model)?;
    Ok(settings.transport == "websocket")
}
#[cfg(feature = "websocket")]
pub(crate) fn uses_native_async(provider: &str, model: &str) -> Result<bool, Error> {
    let websocket = uses_websocket(provider,model)?;
    let native = SETTINGS.with(|slot|slot.borrow().is_some());
    Ok(websocket || (native && matches!(crate::resolve_api(provider,model)?,
        crate::Api::OpenaiResponses | crate::Api::OpenaiCodexResponses |
        crate::Api::AnthropicMessages | crate::Api::OpenaiCompletions)))
}
thread_local! { static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) }; }
pub struct Scope { previous: Option<Settings>, _thread: PhantomData<Rc<()>> }
pub fn bind(settings: Settings) -> Result<Scope, Error> {
    settings.validate()?;
    let previous = SETTINGS.with(|slot| slot.replace(Some(settings)));
    Ok(Scope { previous, _thread: PhantomData })
}
impl Drop for Scope {
    fn drop(&mut self) { SETTINGS.with(|slot| *slot.borrow_mut() = self.previous.take()); }
}
pub(crate) fn read_timeout(default: Option<Duration>) -> Option<Duration> {
    SETTINGS.with(|slot| match slot.borrow().as_ref().and_then(|s| s.http_idle_timeout_ms) {
        Some(0) => None,
        Some(ms) => Some(Duration::from_millis(ms)),
        None => default,
    })
}
pub(crate) fn agent_builder() -> ureq::AgentBuilder {
    let builder = ureq::AgentBuilder::new().redirects(0);
    match read_timeout(None) {
        Some(timeout) => builder.timeout_read(timeout),
        None => builder,
    }
}

