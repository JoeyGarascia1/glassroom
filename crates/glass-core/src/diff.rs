use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const GIT_CMD_TIMEOUT: Duration = Duration::from_secs(6);
/// So many new files are read, and the others only counted.
const MAX_NEW_FILES: usize = 32;
const MAX_NEW_FILE_BYTES: u64 = 96 * 1024;

/// Folders whose git settings the user allowed, with the settings they saw at the time.
pub type TrustedRepos = HashMap<String, String>;

/// Runs git inside a folder that may come from anywhere. A repository's own config can name
/// programs for git to run, so everything that could start one is switched off here. What can't be
/// switched off is found by `programs_in_git_config`.
async fn git_output_bounded(args: &[&str]) -> Option<std::process::Output> {
    let run = Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(["-c", "core.hooksPath=/dev/null", "-c", "core.quotepath=off"])
        .args(args)
        // A partial clone would otherwise fetch missing files, through a program of its choice
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "none")
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(GIT_CMD_TIMEOUT, run)
        .await
        .ok()
        .and_then(|r| r.ok())
}

/// What git compares the files with: the last commit, or nothing at all before the first one.
async fn compared_with(path: &str) -> Option<String> {
    let head = git_output_bounded(&["-C", path, "rev-parse", "--verify", "-q", "HEAD"]).await?;
    if head.status.success() {
        return Some("HEAD".to_string());
    }
    let nothing = git_output_bounded(&["-C", path, "hash-object", "-t", "tree", "--no-filters", "/dev/null"]).await?;
    let id = String::from_utf8_lossy(&nothing.stdout).trim().to_string();
    (nothing.status.success() && !id.is_empty()).then_some(id)
}

/// The changes in this folder, which can be a part of a larger project. None if git fails.
async fn changes(path: &str, form: &str) -> Option<String> {
    let base = compared_with(path).await?;
    let out = git_output_bounded(&[
        "-C",
        path,
        "diff",
        &base,
        form,
        "--relative",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
    ])
    .await?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The files in this folder that git doesn't know yet.
async fn new_files(path: &str) -> Option<Vec<String>> {
    let out = git_output_bounded(&["-C", path, "ls-files", "--others", "--exclude-standard", "-z"]).await?;
    let names = String::from_utf8_lossy(&out.stdout);
    // A repository inside this one is listed as a folder
    let names = names.split('\0').filter(|name| !name.is_empty() && !name.ends_with('/'));
    out.status.success().then(|| names.map(str::to_string).collect())
}

/// A new file with its start, or with the reason why its text isn't there.
async fn new_file(folder: &Path, name: String) -> FileDiffEntry {
    let at = folder.join(&name);
    let text = match tokio::fs::symlink_metadata(&at).await {
        // Git keeps where a link leads, not what is there
        Ok(about) if about.is_symlink() => {
            let to = tokio::fs::read_link(&at).await.unwrap_or_default();
            Err(format!("a link to {}", to.display()))
        }
        Ok(about) if about.len() > MAX_NEW_FILE_BYTES => {
            Err(format!("not shown, because it is large: {} KB", about.len().div_ceil(1000)))
        }
        Ok(about) if about.is_file() => match tokio::fs::read(&at).await.map(String::from_utf8) {
            Ok(Ok(text)) => Ok(text),
            Ok(Err(_)) => Err("not shown, because it isn't text".to_string()),
            Err(_) => Err("not shown, because it can't be read".to_string()),
        },
        _ => Err("not shown, because it can't be read".to_string()),
    };
    let additions = text.as_ref().map_or(0, |text| text.lines().count()) as u32;
    let line = |kind: &str, at: Option<u32>, text: String| DiffLine { kind: kind.to_string(), old_line: None, new_line: at, text };
    let lines = match text {
        Ok(text) => {
            let head = line("hunk", Some(1), format!("@@ -0,0 +1,{additions} @@ new file"));
            let start = text.lines().take(NEW_FILE_LINES).zip(1..);
            std::iter::once(head).chain(start.map(|(text, at)| line("add", Some(at), text.to_string()))).collect()
        }
        Err(why) => vec![line("hunk", None, format!("({why})"))],
    };
    FileDiffEntry { path: name, status: "A".to_string(), additions, deletions: 0, lines }
}

/// Settings in a repository's own config that make git run a program even for a diff (`filter`) or
/// that pull in settings from another file (`include`). One `key = value` per line, empty if there
/// are none, `None` if the config can't be read.
async fn programs_in_git_config(path: &str) -> Option<String> {
    let mut entries = read_git_config(path, "--local").await?;
    let per_worktree = |(key, _): &(String, String)| key == "extensions.worktreeconfig";
    if entries.iter().any(per_worktree) {
        entries.extend(read_git_config(path, "--worktree").await?);
    }
    let mut found: Vec<String> = entries
        .into_iter()
        .filter(|(key, value)| {
            let section = key.split('.').next().unwrap_or_default();
            matches!(section, "filter" | "include" | "includeif") && !is_git_lfs(key, value)
        })
        .map(|(key, value)| format!("{key} = {value}"))
        .collect();
    found.sort();
    Some(found.join("\n"))
}

async fn read_git_config(path: &str, scope: &str) -> Option<Vec<(String, String)>> {
    let out = git_output_bounded(&["-C", path, "config", scope, "--list", "-z"])
        .await
        .filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Some(
        text.split('\0')
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
                // Section names come back in lowercase; the middle part keeps its case
                (key.to_string(), value.to_string())
            })
            .collect(),
    )
}

/// The exact settings `git lfs install --local` writes. They run the Git LFS the user installed.
fn is_git_lfs(key: &str, value: &str) -> bool {
    matches!(
        (key, value),
        ("filter.lfs.clean", "git-lfs clean -- %f")
            | ("filter.lfs.smudge", "git-lfs smudge -- %f")
            | ("filter.lfs.process", "git-lfs filter-process")
            | ("filter.lfs.required", "true")
    )
}

/// The settings that keep this folder from being compared, or `None` if it may be.
async fn blocked_by_config(path: &str, trusted: &TrustedRepos) -> Option<String> {
    let Some(programs) = programs_in_git_config(path).await else {
        return Some("The git settings of this folder could not be read".to_string());
    };
    let allowed = programs.is_empty() || trusted.get(path) == Some(&programs);
    (!allowed).then_some(programs)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: String, // "hunk" | "context" | "add" | "del"
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDiffEntry {
    pub path: String,
    pub status: String, // "M" | "A" | "D" | "??"
    pub additions: u32,
    pub deletions: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceDiffSummary {
    pub repo_path: String,
    pub repo_name: String,
    pub branch: String,
    pub files_changed: usize,
    pub total_additions: u32,
    pub total_deletions: u32,
    pub files: Vec<FileDiffEntry>,
    /// New files beyond those in `files`
    #[serde(default)]
    pub more_new_files: usize,
    /// Git took too long or failed, so nobody knows whether anything changed
    #[serde(default)]
    pub failed: bool,
    pub is_simulated: bool,
    /// Set when the folder was not compared because its own git settings run programs
    #[serde(default)]
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkedWorkspaceInfo {
    pub path: String,
    pub name: String,
    pub is_git: bool,
    pub branch: String,
    pub files_changed: usize,
    pub total_additions: u32,
    pub total_deletions: u32,
    /// Git took too long or failed, so nobody knows whether anything changed
    #[serde(default)]
    pub failed: bool,
    pub blocked: Option<String>,
}

/// Inspects a real local VS Code / Git folder and returns structured file diffs (`+add -del` + hunks).
/// Of a new file only the start is read, see below.
const NEW_FILE_LINES: usize = 120;

impl WorkspaceDiffSummary {
    /// The changes as text for a model, in the form every model knows. `None` if there are none.
    pub fn as_text(&self) -> Option<String> {
        let mut text = String::new();
        for file in &self.files {
            let what = match file.status.as_str() {
                "A" => ", new file",
                "D" => ", deleted",
                _ => "",
            };
            let _ = writeln!(text, "--- {}{what} (+{} -{})", file.path, file.additions, file.deletions);
            for line in &file.lines {
                let sign = match line.kind.as_str() {
                    "add" => "+",
                    "del" => "-",
                    "context" => " ",
                    _ => "",
                };
                let _ = writeln!(text, "{sign}{}", line.text);
            }
            let changed = (file.additions + file.deletions) as usize;
            let shown = file.lines.iter().filter(|l| matches!(l.kind.as_str(), "add" | "del")).count();
            if shown < changed {
                let _ = writeln!(text, "({} more changed lines of this file are not shown)", changed - shown);
            }
            text.push('\n');
        }
        if self.more_new_files > 0 {
            let _ = writeln!(text, "({} more new files are not shown)", self.more_new_files);
        }
        (!text.is_empty()).then(|| text.trim_end().to_string())
    }
}

pub async fn inspect_workspace_diff(
    repo_path: &Path,
    trusted: &TrustedRepos,
) -> Result<WorkspaceDiffSummary> {
    if !repo_path.is_dir() {
        return Err(anyhow!("Folder does not exist: {}", repo_path.display()));
    }

    let repo_name = repo_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| repo_path.display().to_string());

    let is_git = git_output_bounded(&[
        "-C",
        &repo_path.to_string_lossy(),
        "rev-parse",
        "--is-inside-work-tree",
    ])
    .await
    .map(|o| o.status.success())
    .unwrap_or(false);

    if !is_git {
        return Ok(WorkspaceDiffSummary {
            repo_path: repo_path.display().to_string(),
            repo_name,
            branch: "no-git".to_string(),
            files_changed: 0,
            total_additions: 0,
            total_deletions: 0,
            files: Vec::new(),
            more_new_files: 0,
            failed: false,
            is_simulated: false,
            blocked: None,
        });
    }

    let path_str = repo_path.to_string_lossy().to_string();

    let branch = git_output_bounded(&["-C", &path_str, "rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".to_string());

    let blocked = blocked_by_config(&path_str, trusted).await;
    if blocked.is_some() {
        return Ok(WorkspaceDiffSummary {
            repo_path: path_str,
            repo_name,
            branch,
            files_changed: 0,
            total_additions: 0,
            total_deletions: 0,
            files: Vec::new(),
            more_new_files: 0,
            failed: false,
            is_simulated: false,
            blocked,
        });
    }

    let (changes, new) = tokio::join!(changes(&path_str, "-U3"), new_files(&path_str));
    let failed = changes.is_none() || new.is_none();
    let mut files = parse_unified_diff(&changes.unwrap_or_default());
    let mut new = new.unwrap_or_default();
    let more_new_files = new.len().saturating_sub(MAX_NEW_FILES);
    new.truncate(MAX_NEW_FILES);
    for name in new {
        files.push(new_file(repo_path, name).await);
    }

    let total_additions: u32 = files.iter().map(|f| f.additions).sum();
    let total_deletions: u32 = files.iter().map(|f| f.deletions).sum();
    let files_changed = files.len() + more_new_files;

    Ok(WorkspaceDiffSummary {
        repo_path: path_str,
        repo_name,
        branch,
        files_changed,
        total_additions,
        total_deletions,
        files,
        more_new_files,
        failed,
        is_simulated: false,
        blocked: None,
    })
}

/// Discovers folders recently opened in VS Code, Antigravity, Cursor or Windsurf, plus common project roots.
pub fn discover_vscode_workspaces() -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_if_dir = |p: PathBuf| {
        if p.is_dir() {
            let s = p.display().to_string();
            if seen.insert(s.clone()) {
                found.push(s);
            }
        }
    };

    // 1. Recently opened folders of VS Code and the editors built on it
    if let Some(home) = dirs::home_dir() {
        let support = home.join("Library").join("Application Support");
        for editor in ["Antigravity", "Cursor", "Code", "Code - Insiders", "Windsurf"] {
            let storage = support
                .join(editor)
                .join("User")
                .join("globalStorage")
                .join("storage.json");
            let Ok(raw) = std::fs::read_to_string(&storage) else {
                continue;
            };
            let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            extract_file_uris(&val, &mut |uri| {
                if let Some(path) = uri.strip_prefix("file://") {
                    push_if_dir(PathBuf::from(percent_decode(path)));
                }
            });
        }

        // 2. Scan common local project roots for git repos / folders (depth 1)
        for root in [
            home.join(".gemini/antigravity/scratch"),
            home.join("Projects"),
            home.join("Code"),
            home.join("Developer"),
            home.join("Documents/GitHub"),
        ] {
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir()
                        && !p
                            .file_name()
                            .map(|n| n.to_string_lossy().starts_with('.'))
                            .unwrap_or(false)
                    {
                        push_if_dir(p);
                    }
                }
            }
        }
    }

    found.truncate(16);
    found
}

/// Fast lightweight workspace summary using `git diff --numstat` (never loads full hunks for 16 repos).
pub async fn inspect_workspace_info_fast(
    repo_path: &Path,
    trusted: &TrustedRepos,
) -> LinkedWorkspaceInfo {
    let name = repo_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| repo_path.display().to_string());
    let path_str = repo_path.display().to_string();

    if !repo_path.is_dir() {
        return LinkedWorkspaceInfo {
            path: path_str,
            name,
            is_git: false,
            branch: "no-git".to_string(),
            files_changed: 0,
            failed: false,
            total_additions: 0,
            total_deletions: 0,
            blocked: None,
        };
    }

    let is_git = git_output_bounded(&["-C", &path_str, "rev-parse", "--is-inside-work-tree"])
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !is_git {
        return LinkedWorkspaceInfo {
            path: path_str,
            name,
            is_git: false,
            branch: "no-git".to_string(),
            files_changed: 0,
            failed: false,
            total_additions: 0,
            total_deletions: 0,
            blocked: None,
        };
    }

    let branch = git_output_bounded(&["-C", &path_str, "rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "main".to_string());

    let blocked = blocked_by_config(&path_str, trusted).await;
    if blocked.is_some() {
        return LinkedWorkspaceInfo {
            path: path_str,
            name,
            is_git: true,
            branch,
            files_changed: 0,
            failed: false,
            total_additions: 0,
            total_deletions: 0,
            blocked,
        };
    }

    let (changes, new) = tokio::join!(changes(&path_str, "--numstat"), new_files(&path_str));
    let failed = changes.is_none() || new.is_none();
    let numstat = changes.unwrap_or_default();

    let mut files_changed = new.map_or(0, |new| new.len());
    let mut total_additions = 0u32;
    let mut total_deletions = 0u32;
    for line in numstat.lines() {
        let mut parts = line.split('\t');
        if let (Some(a), Some(d), Some(_p)) = (parts.next(), parts.next(), parts.next()) {
            files_changed += 1;
            total_additions += a.parse::<u32>().unwrap_or(0);
            total_deletions += d.parse::<u32>().unwrap_or(0);
        }
    }

    LinkedWorkspaceInfo {
        path: path_str,
        name,
        is_git: true,
        branch,
        files_changed,
        total_additions,
        total_deletions,
        failed,
        blocked: None,
    }
}

pub async fn open_in_vscode(path: &str) -> Result<()> {
    let status = Command::new("open")
        .args(["-a", "Visual Studio Code", "--", path])
        .status()
        .await?;
    if !status.success() {
        return Err(anyhow!("Could not launch Visual Studio Code for {path}"));
    }
    Ok(())
}

/// Realistic mock diff summary emitted during Mock Mode coding runs so users can click & review diffs immediately.
pub fn mock_coding_diff(origin: &str, model_id: &str) -> WorkspaceDiffSummary {
    let files = vec![
        FileDiffEntry {
            path: "crates/glass-core/src/runner/mod.rs".to_string(),
            status: "M".to_string(),
            additions: 94,
            deletions: 8,
            lines: vec![
                DiffLine {
                    kind: "hunk".to_string(),
                    old_line: Some(112),
                    new_line: Some(112),
                    text: "@@ -112,8 +112,14 @@ impl StreamRunner {".to_string(),
                },
                DiffLine {
                    kind: "context".to_string(),
                    old_line: Some(112),
                    new_line: Some(112),
                    text: "    pub async fn start_turn(".to_string(),
                },
                DiffLine {
                    kind: "del".to_string(),
                    old_line: Some(113),
                    new_line: None,
                    text: "        let mut batch = Vec::new();".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(113),
                    text: "        let mut batch = Vec::with_capacity(64);".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(114),
                    text: format!("        // Routed from {} on {}", origin, model_id),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(115),
                    text: "        self.events.publish(AppEvent::ChatUpdated(chat.clone()));".to_string(),
                },
                DiffLine {
                    kind: "context".to_string(),
                    old_line: Some(114),
                    new_line: Some(116),
                    text: "        Ok((started, done_rx))".to_string(),
                },
            ],
        },
        FileDiffEntry {
            path: "src/components/Stage/StreamPane.tsx".to_string(),
            status: "M".to_string(),
            additions: 46,
            deletions: 6,
            lines: vec![
                DiffLine {
                    kind: "hunk".to_string(),
                    old_line: Some(218),
                    new_line: Some(218),
                    text: "@@ -218,6 +218,12 @@ export const StreamPane = () => {".to_string(),
                },
                DiffLine {
                    kind: "del".to_string(),
                    old_line: Some(219),
                    new_line: None,
                    text: "  const ratio = 0.5;".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(219),
                    text: "  const splitRatio = useCockpitStore((s) => s.splitRatio);".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(220),
                    text: "  // Draggable glass splitter with 15%..85% bounds".to_string(),
                },
            ],
        },
        FileDiffEntry {
            path: "crates/glass-core/src/diff.rs".to_string(),
            status: "A".to_string(),
            additions: 22,
            deletions: 0,
            lines: vec![
                DiffLine {
                    kind: "hunk".to_string(),
                    old_line: None,
                    new_line: Some(1),
                    text: "@@ -0,0 +1,22 @@ new file".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(1),
                    text: "pub async fn inspect_workspace_diff(repo_path: &Path) -> Result<WorkspaceDiffSummary> {".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(2),
                    text: "    // Parses live git unified diffs + untracked files for VS Code review".to_string(),
                },
                DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(3),
                    text: "}".to_string(),
                },
            ],
        },
    ];

    WorkspaceDiffSummary {
        repo_path: "~/Projects/glassroom".to_string(),
        repo_name: "glassroom".to_string(),
        branch: "main".to_string(),
        files_changed: files.len(),
        total_additions: files.iter().map(|f| f.additions).sum(),
        total_deletions: files.iter().map(|f| f.deletions).sum(),
        files,
        more_new_files: 0,
        failed: false,
        is_simulated: true,
        blocked: None,
    }
}

pub fn parse_unified_diff(raw: &str) -> Vec<FileDiffEntry> {
    let mut files: Vec<FileDiffEntry> = Vec::new();
    let mut current: Option<FileDiffEntry> = None;
    let mut old_ln: u32 = 0;
    let mut new_ln: u32 = 0;
    // Lines of the old and the new text that are left in this hunk. In there only the first sign
    // counts: "--- a rule" is the deleted line "-- a rule"
    let (mut old_left, mut new_left) = (0_u32, 0_u32);

    for line in raw.lines() {
        let in_hunk = (old_left > 0 || new_left > 0) && (line.is_empty() || line.starts_with(['+', '-', ' ', '\\']));
        if in_hunk {
            old_left = old_left.saturating_sub(u32::from(!line.starts_with(['+', '\\'])));
            new_left = new_left.saturating_sub(u32::from(!line.starts_with(['-', '\\'])));
        } else if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(prev) = current.take() {
                files.push(prev);
            }
            let path = parse_diff_git_path(rest);
            current = Some(FileDiffEntry {
                path,
                status: "M".to_string(),
                additions: 0,
                deletions: 0,
                lines: Vec::new(),
            });
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };

        if !in_hunk && line.starts_with("new file mode") {
            entry.status = "A".to_string();
        } else if !in_hunk && line.starts_with("deleted file mode") {
            entry.status = "D".to_string();
        } else if let Some(rename_to) = line.strip_prefix("rename to ").filter(|_| !in_hunk) {
            entry.path = unquote_git_path(rename_to.trim());
        } else if !in_hunk && line.starts_with("Binary files ") {
            entry.lines.push(DiffLine {
                kind: "hunk".to_string(),
                old_line: None,
                new_line: None,
                text: line.to_string(),
            });
        } else if !in_hunk && line.starts_with("@@ ") {
            ((old_ln, old_left), (new_ln, new_left)) = parse_hunk(line);
            entry.lines.push(DiffLine {
                kind: "hunk".to_string(),
                old_line: Some(old_ln),
                new_line: Some(new_ln),
                text: line.to_string(),
            });
        } else if !in_hunk && ["+++ ", "--- ", "index "].iter().any(|begin| line.starts_with(begin)) {
            continue;
        } else if let Some(added) = line.strip_prefix('+') {
            entry.additions += 1;
            if entry.lines.len() < 400 {
                entry.lines.push(DiffLine {
                    kind: "add".to_string(),
                    old_line: None,
                    new_line: Some(new_ln),
                    text: added.to_string(),
                });
            }
            new_ln += 1;
        } else if let Some(removed) = line.strip_prefix('-') {
            entry.deletions += 1;
            if entry.lines.len() < 400 {
                entry.lines.push(DiffLine {
                    kind: "del".to_string(),
                    old_line: Some(old_ln),
                    new_line: None,
                    text: removed.to_string(),
                });
            }
            old_ln += 1;
        } else if let Some(ctx) = line.strip_prefix(' ') {
            if entry.lines.len() < 400 {
                entry.lines.push(DiffLine {
                    kind: "context".to_string(),
                    old_line: Some(old_ln),
                    new_line: Some(new_ln),
                    text: ctx.to_string(),
                });
            }
            old_ln += 1;
            new_ln += 1;
        }
    }

    if let Some(last) = current {
        files.push(last);
    }
    files
}

/// Where a hunk begins and how many lines it has, in the old and in the new text. In
/// "@@ -112,8 +118,14 @@ return -1" what follows the second "@@" is a line of the file.
fn parse_hunk(hunk: &str) -> ((u32, u32), (u32, u32)) {
    let mut ranges = hunk.split(' ').skip(1).map(|range| {
        let (start, count) = range[range.len().min(1)..].split_once(',').unwrap_or((&range[range.len().min(1)..], "1"));
        (start.parse().unwrap_or(1), count.parse().unwrap_or(1))
    });
    let mut next = || ranges.next().unwrap_or((1, 0));
    (next(), next())
}

fn extract_file_uris(val: &serde_json::Value, cb: &mut impl FnMut(&str)) {
    match val {
        serde_json::Value::String(s) if s.starts_with("file:///") => cb(s),
        serde_json::Value::Array(arr) => {
            for item in arr {
                extract_file_uris(item, cb);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if k.contains("folder")
                    || k.contains("Workspace")
                    || k.contains("workspace")
                    || k.contains("opened")
                    || k.contains("entries")
                    || k == "folderUri"
                {
                    extract_file_uris(v, cb);
                }
            }
        }
        _ => {}
    }
}

fn parse_diff_git_path(rest: &str) -> String {
    // Handles both `a/foo b/foo` and quoted `"a/foo bar" "b/foo bar"`
    if let Some(idx) = rest.rfind(" \"b/") {
        return unquote_git_path(&rest[idx + 1..]).trim_start_matches("b/").to_string();
    }
    if let Some(idx) = rest.rfind(" b/") {
        return unquote_git_path(rest[idx + 3..].trim());
    }
    unquote_git_path(rest.trim())
}

fn unquote_git_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut bytes = Vec::with_capacity(inner.len());
        let mut chars = inner.as_bytes().iter().copied().peekable();
        while let Some(b) = chars.next() {
            if b == b'\\' {
                match chars.next() {
                    Some(b'n') => bytes.push(b'\n'),
                    Some(b't') => bytes.push(b'\t'),
                    Some(b'"') => bytes.push(b'"'),
                    Some(b'\\') => bytes.push(b'\\'),
                    Some(d1 @ b'0'..=b'7') => {
                        let d2 = chars.next().unwrap_or(b'0');
                        let d3 = chars.next().unwrap_or(b'0');
                        let oct = ((d1 - b'0') << 6)
                            | ((d2.saturating_sub(b'0')) << 3)
                            | (d3.saturating_sub(b'0'));
                        bytes.push(oct);
                    }
                    Some(other) => bytes.push(other),
                    None => {}
                }
            } else {
                bytes.push(b);
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        trimmed.to_string()
    }
}

pub fn percent_decode(input: &str) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
