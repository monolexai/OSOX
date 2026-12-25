use std::path::{Path, PathBuf};

pub fn get_git_repo_root(path: &Path) -> Option<PathBuf> {
    let root = super::diff_context::current().repo_root?;
    path.starts_with(&root).then_some(root)
}

pub(crate) fn relativize_to_home(path: &Path) -> Option<PathBuf> {
    let home = super::diff_context::current().home?;
    path.strip_prefix(home).ok().map(Path::to_path_buf)
}
