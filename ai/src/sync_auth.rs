use crate::Error;
use monolex_auth::{AuthDispatchPolicy, AuthDispatchReceipt, AuthDispatchStatus, AuthScheme, CapturedRequestAuth, RequestAuth};
use std::{cell::RefCell, rc::Rc};

type Receipt = Rc<dyn Fn(&AuthDispatchReceipt) -> Result<(), Error>>;
pub type HttpDispatch = Rc<dyn Fn(&AuthDispatchReceipt, &dyn Fn() -> Result<AuthDispatchReceipt, Error>)
    -> Result<AuthDispatchReceipt, Error>>;
struct Scope {
    captured: CapturedRequestAuth,
    policy: AuthDispatchPolicy,
    receipt: Receipt,
    cancelled: Rc<dyn Fn() -> bool>,
    prepared: RefCell<Option<AuthDispatchReceipt>>,
    http: Option<HttpDispatch>,
}
impl Scope {
    fn flush_prepared(&self) -> Result<bool, Error> {
        let Some(prepared) = self.prepared.take() else { return Ok(false) };
        (self.receipt)(&prepared)?;
        Ok(true)
    }
}
thread_local! { static ACTIVE: RefCell<Option<Rc<Scope>>> = const { RefCell::new(None) }; }
pub struct Guard { previous: Option<Rc<Scope>>, scope: Rc<Scope> }
impl Guard {
    pub fn finish(&self) -> Result<(), Error> { self.scope.flush_prepared().map(|_| ()) }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if let Err(error) = self.finish() { eprintln!("Could not retain prepared model dispatch: {error}"); }
        ACTIVE.with(|slot| *slot.borrow_mut() = self.previous.take());
    }
}

pub fn bind(captured: CapturedRequestAuth, policy: AuthDispatchPolicy,
    receipt: Receipt, cancelled: Rc<dyn Fn() -> bool>) -> Result<Guard, Error> {
    bind_with_http(captured, policy, receipt, cancelled, None)
}

pub fn bind_with_http(captured: CapturedRequestAuth, policy: AuthDispatchPolicy,
    receipt: Receipt, cancelled: Rc<dyn Fn() -> bool>, http: Option<HttpDispatch>) -> Result<Guard, Error> {
    if cancelled() { return Err(Error::Custody("authentication request cancelled".into())); }
    let prepared = AuthDispatchReceipt { schema_version: 1, policy, ticket: captured.ticket.clone(),
        status: AuthDispatchStatus::DispatchPrepared, admitted_observation: None };
    let scope = Rc::new(Scope { captured, policy, receipt, cancelled, prepared: RefCell::new(Some(prepared)), http });
    if scope.http.is_none() { scope.flush_prepared()?; }
    let previous = ACTIVE.with(|slot| slot.replace(Some(scope.clone())));
    Ok(Guard { previous, scope })
}

pub(crate) fn flush_prepared() -> Result<bool, Error> {
    match ACTIVE.with(|slot| slot.borrow().clone()) {
        Some(scope) => scope.flush_prepared(),
        None => Ok(false),
    }
}

fn provider_scope(provider: &str) -> Result<Option<Rc<Scope>>, Error> {
    let scope = ACTIVE.with(|slot| slot.borrow().clone());
    if scope.as_ref().is_some_and(|scope| scope.captured.auth.provider_id != provider) {
        return Err(Error::Custody("AccountMismatch: request provider differs from captured owner".into()));
    }
    Ok(scope)
}

pub(crate) fn request(provider: &str) -> Result<RequestAuth, Error> {
    if let Some(scope) = provider_scope(provider)? {
        return Ok(scope.captured.auth.clone());
    }
    monolex_auth::resolve_for_request(provider)?.ok_or_else(|| Error::Custody(monolex_auth::sign_in_needed(provider)))
}

pub(crate) struct BedrockSendAuth {
    pub auth: RequestAuth,
    ticket: monolex_auth::AuthDispatchTicket,
    scope: Rc<Scope>,
}

impl BedrockSendAuth {
    pub(crate) fn admit(self) -> Result<(), Error> {
        check_cancelled()?;
        let mut receipt = monolex_auth::admit_dispatch(&self.ticket, AuthDispatchPolicy::CaptureTime);
        receipt.policy = AuthDispatchPolicy::SendTime;
        (self.scope.receipt)(&receipt)?;
        receipt.ensure_admitted()?;
        check_cancelled()
    }
}

pub(crate) fn resolve_bedrock_for_send(provider: &str) -> Result<Option<BedrockSendAuth>, Error> {
    let Some(scope) = provider_scope(provider)?.filter(|scope| scope.policy == AuthDispatchPolicy::SendTime) else {
        return Ok(None);
    };
    check_cancelled()?;
    let captured = monolex_auth::resolve_for_dispatch(provider)?
        .ok_or_else(|| Error::Custody(monolex_auth::sign_in_needed(provider)))?;
    Ok(Some(BedrockSendAuth { auth: captured.auth, ticket: captured.ticket, scope }))
}

pub(crate) fn bearer(provider: &str) -> Result<String, Error> {
    if ACTIVE.with(|slot| slot.borrow().is_none()) { return monolex_auth::bearer_for(provider).map_err(Error::from); }
    request(provider)?.secret.map(|secret| secret.expose().to_owned())
        .ok_or_else(|| Error::Custody("captured authentication has no bearer".into()))
}

pub(crate) fn check_cancelled() -> Result<(), Error> {
    if ACTIVE.with(|slot| slot.borrow().as_ref().is_some_and(|scope| (scope.cancelled)())) {
        return Err(Error::Custody("authentication request cancelled".into()));
    }
    Ok(())
}

pub(crate) fn admit() -> Result<(), Error> {
    let Some(scope) = ACTIVE.with(|slot| slot.borrow().clone()) else { return Ok(()); };
    scope.flush_prepared()?;
    if (scope.cancelled)() { return Err(Error::Custody("authentication request cancelled".into())); }
    let receipt = monolex_auth::admit_dispatch(&scope.captured.ticket, scope.policy);
    (scope.receipt)(&receipt)?;
    confirm(&scope, &receipt)
}

#[cfg(feature = "async-transport")]
pub(crate) fn reserve_http() -> Result<bool, Error> {
    let Some(scope) = ACTIVE.with(|slot| slot.borrow().clone()) else { return Ok(false) };
    let Some(dispatch) = &scope.http else { return Ok(false) };
    let Some(prepared) = scope.prepared.take() else { return Ok(false) };
    let decide = || {
        if (scope.cancelled)() { return Err(Error::Custody("authentication request cancelled".into())); }
        Ok(monolex_auth::admit_dispatch(&scope.captured.ticket, scope.policy))
    };
    let receipt = dispatch(&prepared, &decide)?;
    confirm(&scope, &receipt)?;
    Ok(true)
}

fn confirm(scope: &Scope, receipt: &AuthDispatchReceipt) -> Result<(), Error> {
    receipt.ensure_admitted()?;
    if (scope.cancelled)() { return Err(Error::Custody("authentication request cancelled".into())); }
    if scope.captured.auth.scheme != AuthScheme::AwsSigV4 {
        let final_receipt = monolex_auth::admit_dispatch(&scope.captured.ticket, scope.policy);
        if final_receipt.status != AuthDispatchStatus::DispatchAdmitted {
            (scope.receipt)(&final_receipt)?;
            final_receipt.ensure_admitted()?;
        }
    }
    check_cancelled()
}

