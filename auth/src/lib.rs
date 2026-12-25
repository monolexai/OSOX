pub mod aws;
mod context;
mod credential_store;
mod device;
mod dispatch;
mod env;
mod error;
mod helpers;
mod http;
mod interaction;
mod keyring_store;
mod loopback;
mod oauth;
mod observation;
mod pkce;
mod resolve;
mod store;
mod servers;
mod store_context;
mod standby;
mod types;

#[cfg(feature="test-support")]
pub mod test_support {
    pub use crate::oauth::refresh_xai_at;
    pub fn save_api_key(provider: &str, key: &str) -> Result<(), crate::Error> {
        crate::store::save_api_key(provider, key).map(drop)
    }
}

pub use context::default_provider_auth_context;
pub use credential_store::{CredentialStore, FileCredentialStore, InMemoryCredentialStore};
pub use dispatch::{
    admit_dispatch, probe_dispatch_ticket, resolve_for_dispatch, AuthDispatchPolicy,
    AuthDispatchReceipt, AuthDispatchStatus, AuthDispatchTicket, CapturedRequestAuth,
};
pub use env::{env_api_key, env_api_key_with_source, env_keys};
pub use error::{exit_code, Error};
pub use helpers::{env_api_key_auth, EnvApiKeyAuth};
pub use interaction::{prompt_line, prompt_secret, prompt_select};
pub use oauth::load::{load_openai_codex_oauth, load_openrouter_oauth, load_xai_oauth};
pub use oauth::oauth_page::{oauth_error_html, oauth_success_html};
pub use oauth::{
    bearer, bearer_for, flow, labels_for_stored_ids, list_stored, login, login_device, login_kind,
    login_provider_rows, stored_label, to_auth, LoginRow, OAuthFlow, FLOWS, OAUTH_PROVIDERS,
};
pub use observation::{
    probe_auth_observation, probe_observed_for_request, request_observation, resolve_observed_for_request,
    AuthObservation, ObservedRequestAuth,
};
pub use resolve::{
    probe_for_request, probe_provider_auth, resolve_for_request, resolve_provider_auth, sign_in_needed,
};
pub use servers::{local, server, servers, Server};
pub use store::{auth_path, storage_description, import_api_key_file, load_stored_env, logout, logout_provider, logout_provider_kind, OAuthCred};
pub use store_context::{auth_store_context, AuthStoreBackend, AuthStoreContext};
pub use standby::{
    admit_standby_dispatch, capture_standby_api_key, delete_standby_api_key,
    default_standby_api_key_available, probe_standby_api_key, save_standby_api_key, CapturedStandbyAuth,
    StandbyDispatchReceipt, StandbyDispatchTicket,
};
pub use types::{
    AmbientAuthMaterial, AuthContext, AuthHeader, AuthPresentation, AuthResult, AuthScheme, AuthSource, BillingKind,
    BedrockAuthMaterial, Credential, CredentialInfo, CredentialKind, InvalidBaseUrl, ModelAuth,
    RequestAuth, SecretString, ValidatedBaseUrl, VertexAuthMaterial,
};
