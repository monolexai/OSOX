use crate::error::Error;

pub fn load_openai_codex_oauth() -> Result<(), Error> {
    crate::oauth::login("openai-codex")
}
pub fn load_openrouter_oauth() -> Result<(), Error> {
    crate::oauth::login("openrouter")
}
pub fn load_xai_oauth() -> Result<(), Error> {
    crate::oauth::login("xai")
}
