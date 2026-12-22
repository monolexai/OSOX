use std::path::PathBuf;

pub(crate) fn directory() -> Option<PathBuf> {
    ox_protocol::paths::home_directory()
}

