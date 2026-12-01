//! Read-only Project Replace previews for the desktop and command line.

use std::io::{Read, Write};
use std::path::Path;

pub type RepHits = Vec<(std::path::PathBuf, usize, Vec<(usize, String)>)>;
const REPLACE_MAX_FILES: usize = 5000;
const REPLACE_MAX_DIRS: usize = 10000;
const REPLACE_MAX_TOTAL_BYTES: u64 = 100_000_000;

/// Enumerate bounded, in-root regular files for Project Replace. Symlinks and
/// reparse-point escapes are ignored; canonical directory tracking blocks
/// cycles even when the platform reports a junction as a directory.
fn replace_scan_files(root: &std::path::Path) -> Result<(Vec<std::path::PathBuf>, bool), String> {
    let canonical_root = root
        .canonicalize()
        .map_err(|e| format!("Could not resolve the selected folder: {e}"))?;
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut visited = std::collections::HashSet::new();
    let mut truncated = false;
    let mut total_bytes = 0u64;

    'walk: while let Some(dir) = stack.pop() {
        if visited.len() >= REPLACE_MAX_DIRS {
            truncated = true;
            break;
        }
        let Ok(canonical_dir) = dir.canonicalize() else {
            continue;
        };
        if !canonical_dir.starts_with(&canonical_root) || !visited.insert(canonical_dir) {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if !matches!(name.as_str(), ".git" | "target" | "node_modules") {
                    stack.push(path);
                }
                continue;
            }
            let Ok(canonical_path) = path.canonicalize() else {
                continue;
            };
            if !canonical_path.starts_with(&canonical_root) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() > 2_000_000 {
                continue;
            }
            if total_bytes.saturating_add(metadata.len()) > REPLACE_MAX_TOTAL_BYTES {
                truncated = true;
                break 'walk;
            }
            if files.len() == REPLACE_MAX_FILES {
                truncated = true;
                break 'walk;
            }
            total_bytes += metadata.len();
            files.push(path);
        }
    }
    Ok((files, truncated))
}

const MAX_INPUT: u64 = 2_000_000;
const MAX_OUTPUT: usize = 8_000_000;

fn read_text(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Could not open the source: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Source must be a regular file.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Could not read the source: {e}"))?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err("Source is larger than 2 MB.".into());
    }
    String::from_utf8(bytes).map_err(|_| "Source is not UTF-8 text.".into())
}

pub fn compile_pattern(find: &str, regex: bool) -> Result<Option<regex::Regex>, String> {
    if find.is_empty() {
        return Err("Type what to find.".into());
    }
    if regex {
        regex::Regex::new(find)
            .map(Some)
            .map_err(|e| format!("Bad pattern: {e}"))
    } else {
        Ok(None)
    }
}

/// Replace text with the same literal/regex rules in the desktop and CLI.
/// Refuse to allocate unbounded output for a short but expanding request.
pub fn replace_text(
    text: &str,
    find: &str,
    replacement: &str,
    pattern: Option<&regex::Regex>,
) -> Result<(String, usize), String> {
    let mut output = String::new();
    let mut last = 0;
    let mut count = 0;
    let too_large = || "Replacement output would exceed 8 MB.".to_string();
    if let Some(re) = pattern {
        for caps in re.captures_iter(text) {
            let Some(m) = caps.get(0) else { continue };
            // Each capture is contained in the full match. The replacement
            // byte length conservatively bounds the number of references.
            let expansion_limit = if replacement.contains('$') {
                replacement.len().saturating_mul(m.len().max(1))
            } else {
                replacement.len()
            };
            if output
                .len()
                .saturating_add(m.start() - last)
                .saturating_add(expansion_limit)
                > MAX_OUTPUT
            {
                return Err(too_large());
            }
            output.push_str(&text[last..m.start()]);
            caps.expand(replacement, &mut output);
            last = m.end();
            count += 1;
        }
    } else {
        for (offset, matched) in text.match_indices(find) {
            if output
                .len()
                .saturating_add(offset - last)
                .saturating_add(replacement.len())
                > MAX_OUTPUT
            {
                return Err(too_large());
            }
            output.push_str(&text[last..offset]);
            output.push_str(replacement);
            last = offset + matched.len();
            count += 1;
        }
    }
    if output.len().saturating_add(text.len() - last) > MAX_OUTPUT {
        return Err(too_large());
    }
    output.push_str(&text[last..]);
    Ok((output, count))
}

/// Transform a single explicit source and publish a new copy only after
/// writing it completely. Never opens an existing destination for writing.
pub fn replace_copy(
    source: &Path,
    dest: &Path,
    find: &str,
    replacement: &str,
    regex: bool,
) -> Result<(usize, usize), String> {
    if std::fs::symlink_metadata(dest).is_ok() {
        return Err("Destination already exists; choose a new file.".into());
    }
    let pattern = compile_pattern(find, regex)?;
    let text = read_text(source)?;
    let (output, matches) = replace_text(&text, find, replacement, pattern.as_ref())?;
    let parent = dest.parent().unwrap_or_else(|| Path::new(""));
    let stage = parent.join(format!(
        ".devtexttools-replace-{:016x}.tmp",
        rand::random::<u64>()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage)
        .map_err(|e| format!("Could not create a staging file: {e}"))?;
    let result = file
        .write_all(output.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| std::fs::hard_link(&stage, dest));
    let _ = std::fs::remove_file(&stage);
    result
        .map(|()| (matches, output.len()))
        .map_err(|e| format!("Could not save the new file: {e}"))
}

/// Find matching files and a few example lines without modifying anything.
pub fn preview(
    root: &Path,
    find: &str,
    regex: bool,
    extensions: &str,
) -> Result<(RepHits, bool), String> {
    if !root.is_dir() {
        return Err("Pick a folder first.".into());
    }
    let re = compile_pattern(find, regex)?;
    let exts: Vec<String> = extensions
        .split(',')
        .map(|e| e.trim().trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    let (files, truncated) = replace_scan_files(root)?;
    let mut hits: RepHits = Vec::new();
    for path in files {
        if !exts.is_empty() {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !exts.contains(&ext) {
                continue;
            }
        }
        let Ok(text) = read_text(&path) else {
            continue;
        };
        let mut count = 0usize;
        let mut samples: Vec<(usize, String)> = Vec::new();
        for (ln, line) in text.lines().enumerate() {
            let c = match &re {
                Some(re) => re.find_iter(line).count(),
                None => line.matches(find).count(),
            };
            if c > 0 {
                count += c;
                if samples.len() < 3 {
                    samples.push((ln + 1, line.trim().chars().take(120).collect()));
                }
            }
        }
        if count > 0 {
            hits.push((path, count, samples));
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((hits, truncated))
}

#[cfg(all(test, unix))]
mod tests {
    use super::replace_scan_files;

    #[test]
    fn replace_scan_skips_symlinks_and_stays_within_selected_folder() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("devtext-replace-{}", std::process::id()));
        let outside = root.with_extension("outside");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(root.join("nested")).expect("create test root");
        std::fs::create_dir_all(&outside).expect("create outside folder");
        std::fs::write(root.join("inside.txt"), "inside").expect("write in-root file");
        std::fs::write(root.join("nested/child.txt"), "child").expect("write nested file");
        std::fs::write(outside.join("secret.txt"), "outside").expect("write outside file");
        symlink(&outside, root.join("escape")).expect("create outside directory link");
        symlink(&root, root.join("nested/back")).expect("create directory cycle");

        let (files, truncated) = replace_scan_files(&root).expect("scan bounded test folder");
        let paths: Vec<_> = files
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        assert!(!truncated);
        assert!(paths.iter().any(|name| name == "inside.txt"));
        assert!(paths.iter().any(|name| name == "child.txt"));
        assert!(paths.iter().all(|name| name != "secret.txt"));

        std::fs::remove_dir_all(root).expect("remove test root");
        std::fs::remove_dir_all(outside).expect("remove outside folder");
    }
}
