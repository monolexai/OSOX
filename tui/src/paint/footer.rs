use super::{cells, truncate_cells, Transcript};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

impl Transcript {
    pub fn footer_line(&self) -> String {
        self.footer_lines(0).join("\n")
    }

    #[must_use]
    pub fn footer_lines(&self, width: usize) -> Vec<String> {
        vec![self.stats_for(width)]
    }

    #[must_use]
    pub fn footer_for(&self, width: usize) -> String {
        let cwd = if self.cwd.is_empty() {
            env::current_dir().unwrap_or_else(|_| ".".into())
        } else {
            PathBuf::from(&self.cwd)
        };
        footer_at(&cwd, width)
    }
}

#[must_use]
pub(crate) fn footer_at(cwd: &Path, width: usize) -> String {
    let left = cwd_label(cwd);
    if width == 0 {
        left
    } else {
        truncate_cells(&left, width)
    }
}

fn cwd_label(cwd: &Path) -> String {
    let left = short_cwd_path(cwd);
    match git_branch_in(cwd) {
        Some(branch) => format!("{left} ({branch})"),
        None => left,
    }
}

fn git_branch_in(cwd: &Path) -> Option<String> {
    let head = git_head_path_in(cwd)?;
    let content = fs::read_to_string(head).ok()?;
    let content = content.trim();
    if let Some(branch) = content.strip_prefix("ref: refs/heads/") {
        let branch = branch.trim();
        if branch.is_empty() || branch == ".invalid" {
            return Some("detached".into());
        }
        return Some(branch.to_string());
    }
    if content.is_empty() {
        None
    } else {
        Some("detached".into())
    }
}

fn git_head_path_in(cwd: &Path) -> Option<PathBuf> {
    let mut dir = cwd.to_path_buf();
    loop {
        let git = dir.join(".git");
        if git.is_file() {
            let body = fs::read_to_string(&git).ok()?;
            let gitdir = body.lines().find_map(|line| {
                line.trim()
                    .strip_prefix("gitdir:")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            })?;
            let git_dir = Path::new(gitdir);
            let git_dir = if git_dir.is_absolute() {
                git_dir.to_path_buf()
            } else {
                dir.join(git_dir)
            };
            let head = git_dir.join("HEAD");
            if head.is_file() {
                return Some(head);
            }
            return None;
        }
        if git.is_dir() {
            let head = git.join("HEAD");
            if head.is_file() {
                return Some(head);
            }
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn short_cwd_path(cwd: &Path) -> String {
    let home = crate::home::directory();
    if let Some(home) = home {
        if let Ok(rest) = cwd.strip_prefix(&home) {
            let rest = rest.to_string_lossy();
            return if rest.is_empty() {
                "~".into()
            } else {
                format!("~/{rest}", rest = rest.trim_start_matches('/'))
            };
        }
    }
    cwd.display().to_string()
}

pub(crate) fn pad_footer(left: &str, right: &str, width: usize) -> String {
    if width == 0 {
        if left.is_empty() {
            return right.to_string();
        }
        return format!("{left}  {right}");
    }
    let left = if cells(left) > width {
        truncate_cells(left, width)
    } else {
        left.to_string()
    };
    let left_w = cells(&left);
    let right_w = cells(right);
    if left_w + right_w + 2 <= width {
        let pad = width - left_w - right_w;
        format!("{left}{}{right}", " ".repeat(pad))
    } else if left_w + 2 < width {
        let avail = width - left_w - 2;
        let truncated_right = truncate_cells(right, avail);
        let pad = width.saturating_sub(left_w + cells(&truncated_right));
        format!("{left}{}{truncated_right}", " ".repeat(pad))
    } else {
        truncate_cells(&left, width)
    }
}
