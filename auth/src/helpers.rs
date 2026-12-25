use crate::error::Error;
use crate::types::{AuthContext, AuthResult, Credential, ModelAuth};

pub struct EnvApiKeyAuth {
    pub name: &'static str,
    pub env_vars: &'static [&'static str],
}

pub fn env_api_key_auth(name: &'static str, env_vars: &'static [&'static str]) -> EnvApiKeyAuth {
    EnvApiKeyAuth { name, env_vars }
}

impl EnvApiKeyAuth {
    pub fn resolve(
        &self,
        ctx: &AuthContext,
        credential: Option<&Credential>,
    ) -> Result<Option<AuthResult>, Error> {
        if let Some(Credential::ApiKey { key }) = credential {
            if !key.trim().is_empty() {
                return Ok(Some(AuthResult {
                    auth: ModelAuth {
                        api_key: Some(key.clone()),
                        ..ModelAuth::default()
                    },
                    source: "stored credential".into(),
                }));
            }
        }
        for name in self.env_vars {
            if let Some(value) = ctx.env(name) {
                return Ok(Some(AuthResult {
                    auth: ModelAuth {
                        api_key: Some(value),
                        ..ModelAuth::default()
                    },
                    source: (*name).into(),
                }));
            }
        }
        Ok(None)
    }
}
