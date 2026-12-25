use std::path::{Path, PathBuf};

pub(super) fn shadowed(cwd: &Path) -> Result<Option<PathBuf>, String> {
    for dir in cwd.ancestors() {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Ok(None);
        }
        let Some(pointer) = super::read(&dot_git)? else {
            continue;
        };
        let Some(gitdir) = pointer.trim().strip_prefix("gitdir: ") else {
            return Ok(None);
        };
        let gitdir = dir.join(gitdir.trim());
        if !gitdir.join("HEAD").exists() {
            return Ok(None);
        }
        let Some(common) = super::read(&gitdir.join("commondir"))? else {
            return Ok(None);
        };
        let Ok(common) = std::fs::canonicalize(gitdir.join(common.trim())) else {
            return Ok(None);
        };
        let Some(main) = common.parent() else {
            return Ok(None);
        };
        let Ok(root) = std::fs::canonicalize(dir) else {
            return Ok(None);
        };
        if root == main
            || !root.starts_with(main)
            || std::fs::canonicalize(main.join(".git")).ok().as_ref() != Some(&common)
        {
            return Ok(None);
        }
        return Ok(super::first(&root)?.and_then(|context| {
            context
                .path
                .file_name()
                .and_then(|name| std::fs::canonicalize(main.join(name)).ok())
        }));
    }
    Ok(None)
}
