use serde_json::{json, Value};
use similar::{ChangeTag, DiffTag, TextDiff};
use std::{io::Write, path::Path, time::Duration};

pub type Result<T> = std::result::Result<T, String>;

const MAX_PATCH: usize = 512 * 1024;
const MAX_DISPLAY: usize = 50 * 1024;
const MAX_CHANGE_PREVIEW: usize = 50 * 1024;

pub const PRIOR_UNREADABLE: &str =
    "Diff omitted because the prior file was non-UTF-8 or exceeded the 8 MiB capture limit";

pub fn generate(path: &Path, old: &str, new: &str) -> Result<Value> {
    let path = path.to_str().ok_or("diff path must be UTF-8")?;
    let old_lines = old.split_inclusive('\n').count();
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(250))
        .diff_lines(old, new);
    let first = diff
        .ops()
        .iter()
        .find(|op| op.tag() != DiffTag::Equal)
        .map(|op| op.new_range().start + 1);
    let mut patch = Patch(Vec::new());
    let patch_truncated = write_patch(&diff, path, &mut patch).is_err();
    let width = old
        .split('\n')
        .count()
        .max(new.split('\n').count())
        .to_string()
        .len();
    let (display, truncated) = if first.is_none() {
        (String::new(), false)
    } else {
        display(&diff, width, old_lines)
    };
    let unified = String::from_utf8(patch.0).map_err(|error| error.to_string())?;
    Ok(
        json!({"diff":display,"patch":unified,"firstChangedLine":first,"diffTruncated":truncated,"patchTruncated":patch_truncated}),
    )
}

#[must_use]
pub fn added(path: &Path, display_path: &Value, content: &str) -> Value {
    let (preview, truncated) = bounded_preview(content);
    json!({"kind":"add","path":path,"displayPath":display_path,"content":preview,
        "contentTruncated":truncated,"addedLines":content.lines().count(),"removedLines":0})
}

#[must_use]
pub fn updated(path: &Path, display_path: Option<&str>, old: &str, new: &str) -> Value {
    match generate(path, old, new) {
        Ok(mut change) => {
            change["kind"] = json!("update");
            change["path"] = json!(path);
            change["displayPath"] = json!(display_path);
            change["addedLines"] = json!(count_patch_lines(&change["patch"], '+'));
            change["removedLines"] = json!(count_patch_lines(&change["patch"], '-'));
            change
        }
        Err(_) => omitted(path, display_path,
            "Diff omitted because it exceeded the bounded display or patch limit"),
    }
}

#[must_use]
pub fn omitted(path: &Path, display_path: Option<&str>, reason: &str) -> Value {
    json!({
            "kind":"update",
            "path":path,
            "displayPath":display_path,
            "diff":"",
            "patch":"",
            "diffTruncated":true,
            "diffOmittedReason":reason,
            "addedLines":Value::Null,
            "removedLines":Value::Null,
            "countsTruncated":true
    })
}

pub fn edited(path: &Path, display_path: &Value, old: &str, new: &str, replacements: usize, fuzzy: bool) -> Result<Value> {
    let mut details = generate(path, old, new)?;
    details["replacements"] = json!(replacements);
    details["usedFuzzyMatch"] = json!(fuzzy);
    let mut file_change = details.clone();
    file_change["kind"] = json!("update");
    file_change["path"] = json!(path);
    file_change["displayPath"] = display_path.clone();
    file_change["addedLines"] = json!(count_patch_lines(&details["patch"], '+'));
    file_change["removedLines"] = json!(count_patch_lines(&details["patch"], '-'));
    details["fileChange"] = file_change;
    Ok(details)
}

fn bounded_preview(content: &str) -> (String, bool) {
    if content.len() <= MAX_CHANGE_PREVIEW {
        return (content.to_string(), false);
    }
    let mut end = MAX_CHANGE_PREVIEW;
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    (content[..end].to_string(), true)
}

fn count_patch_lines(patch: &Value, marker: char) -> usize {
    patch
        .as_str()
        .map(|patch| {
            patch
                .lines()
                .filter(|line| {
                    line.starts_with(marker)
                        && !line.starts_with(if marker == '+' { "+++" } else { "---" })
                })
                .count()
        })
        .unwrap_or(0)
}

fn write_patch(
    diff: &TextDiff<'_, '_, '_, str>,
    path: &str,
    output: &mut Patch,
) -> std::io::Result<()> {
    writeln!(output, "--- {path}\n+++ {path}")?;
    for group in diff.grouped_ops(4) {
        let first = group.first().unwrap();
        let last = group.last().unwrap();
        let old = first.old_range().start..last.old_range().end;
        let new = first.new_range().start..last.new_range().end;
        writeln!(
            output,
            "@@ -{},{} +{},{} @@",
            old.start + usize::from(!old.is_empty()),
            old.len(),
            new.start + usize::from(!new.is_empty()),
            new.len()
        )?;
        for op in group {
            for change in diff.iter_changes(&op) {
                write!(output, "{}", change.tag())?;
                output.write_all(change.value().as_bytes())?;
                if !change.value().ends_with('\n') {
                    output.write_all(b"\n\\ No newline at end of file\n")?;
                }
            }
        }
    }
    Ok(())
}

fn display(diff: &TextDiff<'_, '_, '_, str>, width: usize, old_lines: usize) -> (String, bool) {
    let mut output = String::new();
    let mut old_end = 0;
    let mut truncated = false;
    'groups: for group in diff.grouped_ops(4) {
        let start = group.first().map(|op| op.old_range().start).unwrap_or(0);
        if start > old_end && !display_line(&mut output, &format!(" {:width$} ...", "")) {
            truncated = true;
            break;
        }
        for op in group {
            old_end = op.old_range().end;
            for change in diff.iter_changes(&op) {
                let (prefix, number) = match change.tag() {
                    ChangeTag::Equal => (' ', change.old_index().unwrap() + 1),
                    ChangeTag::Delete => ('-', change.old_index().unwrap() + 1),
                    ChangeTag::Insert => ('+', change.new_index().unwrap() + 1),
                };
                let text = change.value().strip_suffix('\n').unwrap_or(change.value());
                if !display_line(&mut output, &format!("{prefix}{number:>width$} {text}")) {
                    truncated = true;
                    break 'groups;
                }
            }
        }
    }
    if !truncated && old_end < old_lines {
        truncated = !display_line(&mut output, &format!(" {:width$} ...", ""));
    }
    if truncated {
        output.push_str("\n[Diff display truncated at 50 KiB; complete patch is in tool details]");
    }
    (output, truncated)
}

fn display_line(output: &mut String, line: &str) -> bool {
    if output.len() + line.len() + usize::from(!output.is_empty()) > MAX_DISPLAY {
        return false;
    }
    if !output.is_empty() {
        output.push('\n');
    }
    output.push_str(line);
    true
}

struct Patch(Vec<u8>);
impl Write for Patch {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + bytes.len() > MAX_PATCH {
            return Err(std::io::Error::other("patch limit exceeded"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

