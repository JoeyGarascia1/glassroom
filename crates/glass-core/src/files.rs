//! Files that go to a local model whole, so nobody has to paste them.
//!
//! An agent names them by path, and its frontier model never has to read them. Only folders the
//! user added in Settings can be read, and the contents never go back to the agent. The user drops
//! them on the window, from anywhere.
use crate::documents;
use crate::runner::estimate_tokens;
use anyhow::{Result, anyhow, bail};
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Cursor, ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const MAX_FILES: usize = 20;
/// So many are still read, to tell an agent which of them fit into one job together.
const MAX_LISTED: usize = 5 * MAX_FILES;
/// Per file, after cutting it to the requested lines. More than a local model's context holds.
const MAX_TEXT_BYTES: usize = 1_000_000;
/// How far into a file a range of lines may lie.
const MAX_SCAN_BYTES: u64 = 100_000_000;

const SECRET_FOLDERS: [&str; 6] = [".ssh", ".aws", ".gnupg", ".git", ".kube", ".docker"];
const SECRET_NAMES: [&str; 17] = [
    ".env",
    ".envrc",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    ".git-credentials",
    ".htpasswd",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
    "secrets.toml",
    ".credentials.json",
    "credentials.toml",
    "auth.json",
];
const SECRET_STARTS: [&str; 8] = [".env.", ".env-", ".env_", ".env~", "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
const SECRET_ENDS: [&str; 14] = [
    ".env",
    ".pem",
    ".key",
    ".p12",
    ".pfx",
    ".kdbx",
    ".keychain-db",
    ".p8",
    ".jks",
    ".keystore",
    ".ppk",
    ".tfvars",
    ".tfstate",
    ".tfstate.backup",
];

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct FileRequest {
    /// Absolute path of a text, PDF, Word or Excel file. No wildcards.
    pub path: String,
    /// First line, counting from 1.
    #[serde(default)]
    pub start_line: Option<u32>,
    /// Last line.
    #[serde(default)]
    pub end_line: Option<u32>,
}

/// Also accepts a bare path, which agents often send instead of an object.
pub fn file_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<FileRequest>, D::Error> {
    let items = Option::<Vec<Value>>::deserialize(d)?.unwrap_or_default();
    items
        .into_iter()
        .map(|item| match item {
            Value::String(path) => Ok(FileRequest {
                path,
                start_line: None,
                end_line: None,
            }),
            other => serde_json::from_value(other).map_err(serde::de::Error::custom),
        })
        .collect()
}

/// Text read from a file, ready to go to the model.
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct AttachedFile {
    pub path: String,
    /// First and last line, when it isn't the whole file
    pub lines: Option<(u32, u32)>,
    pub text: String,
    pub tokens: u32,
    /// What stands above these lines and says what they are: the page of a PDF, or the sheet and
    /// its first row
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<String>,
}

impl AttachedFile {
    /// Stored with the message, and what the chat shows about the file.
    pub fn describe(&self) -> Value {
        let mut about = json!({ "path": self.path, "lines": self.lines, "tokens": self.tokens });
        if let Some(part) = &self.part_of {
            about["part_of"] = json!(part);
        }
        about
    }

    pub fn label(&self) -> String {
        label(&self.describe())
    }

    /// Tokens for the lines around the text.
    pub fn wrapping(&self) -> u32 {
        wrapping(&self.path)
    }

    /// What an agent has to pass to get this again.
    pub fn request(&self) -> Value {
        match self.lines {
            Some((from, to)) => json!({ "path": self.path, "start_line": from, "end_line": to }),
            None => json!(self.path),
        }
    }

    /// What to say if the text has characters nobody can read.
    pub fn damage(&self) -> Option<String> {
        let count = self.text.matches(char::REPLACEMENT_CHARACTER).count();
        if count > 0 {
            let what = if count == 1 { "1 character".into() } else { format!("{count} characters") };
            return Some(format!("{what} in {} can't be read. The model sees \u{fffd} there.", self.label()));
        }
        let (empty, pages) = documents::pages_without_text(&self.text);
        (empty > 0 && documents::kind_of(&self.path) == Some(documents::Kind::Pdf)).then(|| {
            format!("{empty} of {pages} pages in {} have no text. They are probably scans or pictures, and the model can't see them.", self.label())
        })
    }

    /// Lines to ask for instead, if this file alone is more than `room` tokens.
    pub fn suggest_parts(&self, room: u32) -> Option<String> {
        let mut parts = Parts::new(self.lines.map_or(1, |(from, _)| from), room);
        self.text.lines().for_each(|line| parts.add(line));
        (self.tokens > room).then(|| parts.describe())
    }
}

/// Colours and other commands to a terminal, as in a log that was saved from one. They cost tokens,
/// and a model that quotes the line leaves them out.
static TERMINAL_CODES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[()][0-9A-Za-z]|[=>78DEHMc])")
        .expect("a fixed pattern")
});

fn without_terminal_codes(text: &str) -> Cow<'_, str> {
    TERMINAL_CODES.replace_all(text, "")
}

/// The text of a file without what no model needs. A log with a few damaged characters is still a
/// log; with many it is a picture, a program or text in another encoding.
fn readable(bytes: &[u8], first_line: u32) -> Result<String, String> {
    if bytes.contains(&0) {
        return Err("is not a UTF-8 text file".to_string());
    }
    let mut broken = bytes.utf8_chunks().filter(|chunk| !chunk.invalid().is_empty());
    if let Some(first) = broken.next() {
        let damaged = 1 + broken.count();
        if damaged > (bytes.len() / 1000).max(3) || damaged * 20 > bytes.len() {
            let until = first.valid().as_ptr() as usize - bytes.as_ptr() as usize + first.valid().len();
            let line = first_line as usize + bytes[..until].iter().filter(|b| **b == b'\n').count();
            return Err(format!("is not a UTF-8 text file: {damaged} of its characters can't be read, the first in line {line}. If it is text, convert it to UTF-8 first"));
        }
    }
    let text = String::from_utf8_lossy(bytes);
    let text = without_terminal_codes(&text);
    let text = documents::without_pictures(&text);
    Ok(text.trim_start_matches('\u{feff}').trim_end().to_string())
}

fn line_range(about: &Value) -> Option<(u64, u64)> {
    Some((about["lines"][0].as_u64()?, about["lines"][1].as_u64()?))
}

/// The name of a file for people and agents. `about` is what `describe` returned.
pub fn label(about: &Value) -> String {
    let path = about["path"].as_str().unwrap_or_default();
    match line_range(about) {
        Some((from, to)) => format!("{path} (lines {from}-{to})"),
        None => path.to_string(),
    }
}

/// The path and the lines in a name that `label` made.
pub fn read_label(name: &str) -> (String, Option<(u32, u32)>) {
    let read = || {
        let (path, lines) = name.strip_suffix(')')?.rsplit_once(" (lines ")?;
        let (from, to) = lines.split_once('-')?;
        Some((path.to_string(), Some((from.parse().ok()?, to.parse().ok()?))))
    };
    read().unwrap_or_else(|| (name.to_string(), None))
}

/// The line that stands above a file's text in a prompt.
pub fn header(about: &Value) -> String {
    let path = about["path"].as_str().unwrap_or_default();
    let lines = line_range(about).map(|(from, to)| format!(" lines=\"{from}-{to}\""));
    let part = about["part_of"].as_str().map(|part| format!(" part_of=\"{}\"", part.replace('"', "'")));
    format!("<file path=\"{path}\"{}{}>", lines.unwrap_or_default(), part.unwrap_or_default())
}

/// The path and the first and last line a stored file covers.
pub fn covers(about: &Value) -> (&str, u32, u32) {
    let (from, to) = line_range(about).map_or((1, u32::MAX), |(from, to)| (from as u32, to as u32));
    (about["path"].as_str().unwrap_or_default(), from, to)
}

/// A stored file as the model sees it.
pub fn for_model(about: &Value, text: &str) -> String {
    format!("{}\n{text}\n</file>", header(about))
}

/// Generous, because the line numbers in it aren't known yet.
fn wrapping(path: &str) -> u32 {
    estimate_tokens(path) + 40
}

/// Splits a text into ranges of lines that each fit a model.
struct Parts {
    room: u32,
    from: u32,
    next: u32,
    used: u32,
    done: Vec<(u32, u32)>,
    /// Lines that don't fit even alone
    too_long: Vec<u32>,
}

impl Parts {
    /// Beyond this many, an agent should look for the interesting lines first.
    const MANY: usize = 8;

    fn new(first_line: u32, room: u32) -> Self {
        let (done, too_long) = (Vec::new(), Vec::new());
        Self { room, from: first_line, next: first_line, used: 0, done, too_long }
    }

    fn add(&mut self, line: &str) {
        // The line break is a token of its own at worst
        let tokens = estimate_tokens(line) + 1;
        if self.used + tokens > self.room {
            self.end_part();
        }
        self.next += 1;
        if tokens > self.room {
            self.too_long.push(self.next - 1);
            self.from = self.next;
        } else {
            self.used += tokens;
        }
    }

    fn end_part(&mut self) {
        if self.next > self.from {
            self.done.push((self.from, self.next - 1));
        }
        (self.from, self.used) = (self.next, 0);
    }

    fn describe(mut self) -> String {
        self.end_part();
        let mut text = format!("It ends at line {}", self.next.saturating_sub(1));
        let many = self.done.len() > Self::MANY;
        let shown = if many { 3 } else { self.done.len() };
        let ranges: Vec<String> =
            self.done.iter().take(shown).map(|(from, to)| format!("{from}-{to}")).collect();
        let (jobs, ranges) = (self.done.len(), ranges.join(", "));
        if many {
            let _ = write!(text, " and would take {jobs} jobs ({ranges} and so on), so first search it and write only the lines that matter to a file");
        } else if jobs > 0 {
            let _ = write!(text, "; one job for each of these ranges fits: {ranges}");
        }
        if let Some(first) = self.too_long.first() {
            let which = match self.too_long.len() {
                1 => format!("Line {first} is"),
                n => format!("{n} lines, the first of them line {first}, are"),
            };
            let _ = write!(text, ". {which} too long for any job, so search there and write only what matters to a file");
        }
        text
    }
}

/// Checks a folder the user wants to share with agents and returns its real path. Refuses the home
/// folder and anything above it: that would share mail, browser data and keys along with the work.
pub fn shareable_folder(path: &str) -> Result<PathBuf> {
    let typed = expand_home(path.trim());
    if !typed.is_absolute() {
        bail!("Enter the folder's full path, for example ~/Desktop/project.");
    }
    let real = fs::canonicalize(&typed)
        .map_err(|err| anyhow!("{}: {}", typed.display(), describe_error(&err)))?;
    if !real.is_dir() {
        bail!("{} is not a folder.", real.display());
    }
    if let Some(home) = dirs::home_dir().and_then(|h| fs::canonicalize(h).ok()) {
        if home.starts_with(&real) {
            bail!(
                "{} holds far more than your work. Choose a project folder inside it.",
                real.display()
            );
        }
        // Other apps keep their data in there, and GLASSROOM its chats. Only iCloud Drive and other
        // cloud drives inside it hold the user's own folders
        let library = home.join("Library");
        let in_a_drive = ["Mobile Documents", "CloudStorage"].iter().any(|drives| {
            real.strip_prefix(library.join(drives)).is_ok_and(|rest| rest.components().count() > 1)
        });
        if real.starts_with(&library) && !in_a_drive {
            bail!(
                "{} is where macOS keeps the data of your apps. Choose a folder with your own work.",
                real.display()
            );
        }
    }
    if let Some(secret) = secret_part(&real) {
        bail!("GLASSROOM never shares {secret} with agents.");
    }
    Ok(real)
}

/// Why no file was read, in words for the agent.
#[derive(Debug)]
pub struct NotRead {
    message: String,
    /// The first file that lies outside the shared folders
    pub outside: Option<String>,
}

impl std::fmt::Display for NotRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NotRead {}

/// The folder to offer the user for sharing, so that an agent may read this file. Stricter than
/// what the user may type: an agent chose the path, so no system folder and no whole disk.
pub fn folder_to_share(path: &str) -> Option<PathBuf> {
    let asked = expand_home(path.trim());
    let folder = if asked.is_dir() { asked } else { asked.parent()?.to_path_buf() };
    let real = shareable_folder(folder.to_str()?).ok()?;
    let usual = [dirs::home_dir(), Some("/Volumes".into()), Some("/tmp".into()), Some(std::env::temp_dir())];
    let in_usual_place = usual
        .into_iter()
        .flatten()
        .filter_map(|place| fs::canonicalize(place).ok())
        .any(|place| real != place && real.starts_with(place));
    (in_usual_place && real.components().count() > 3).then_some(real)
}

struct Problem {
    text: String,
    outside: bool,
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self { text, outside: false }
    }
}

/// Reads every file or none. Errors name each problem, so the agent can fix them all at once.
/// `room` is how many tokens one job can take, to suggest parts of a file that is far too long.
pub fn read_shared(
    wanted: &[FileRequest],
    folders: &[String],
    room: u32,
) -> Result<Vec<AttachedFile>> {
    if wanted.len() > MAX_LISTED {
        bail!("Pass at most {MAX_FILES} files per job; this call has {}.", wanted.len());
    }
    // Checked again on every call. A folder that was replaced by a link since the user added it
    // now leads somewhere they never agreed to, so it no longer counts.
    let folders: Vec<PathBuf> = folders
        .iter()
        .filter_map(|f| shareable_folder(f).ok().filter(|real| real == Path::new(f)))
        .collect();
    let mut files = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut outside = None;
    for want in wanted {
        let read = resolve(&want.path, &folders)
            .and_then(|real| Ok(read_text(want, &real, room)?));
        match read {
            Ok(file) => files.push(file),
            Err(problem) => {
                if problem.outside {
                    outside.get_or_insert_with(|| want.path.clone());
                }
                problems.push(problem.text);
            }
        }
    }
    if problems.is_empty() {
        Ok(files)
    } else {
        problems.dedup();
        let message = format!("No file was read. {}", problems.join(" "));
        Err(NotRead { message, outside }.into())
    }
}

/// Reads files the user dropped on the window. Dropping a file is the permission to read it, so
/// folders and names don't matter here. Returns what could be read and why the rest couldn't.
pub fn read_dropped(paths: &[PathBuf]) -> (Vec<AttachedFile>, Vec<String>) {
    let mut files = Vec::new();
    let mut problems = Vec::new();
    if paths.len() > MAX_FILES {
        problems.push(format!("Only the first {MAX_FILES} files were added."));
    }
    for path in paths.iter().take(MAX_FILES) {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
        let read = fs::canonicalize(path)
            .and_then(|real| Ok((fs::metadata(&real)?, real)))
            .map_err(|err| format!("{name}: {}.", describe_error(&err)))
            .and_then(|(meta, real)| {
                if meta.is_dir() {
                    return Err(format!("{name} is a folder. Drop the files in it."));
                }
                if documents::kind_of(&name).is_some() {
                    let shown = real.display().to_string();
                    let content = read_whole(&real).map_err(|why| format!("{name}{why}."))?;
                    return Ok(AttachedFile { path: shown, ..read_chosen(&name, content)? });
                }
                if let Some(why) = documents::no_way(&name) {
                    return Err(format!("{name} {why}."));
                }
                if meta.len() > MAX_TEXT_BYTES as u64 {
                    return Err(format!("{name} is larger than 1 MB, more than a model can take in."));
                }
                let whole = FileRequest {
                    path: name.to_string(),
                    start_line: None,
                    end_line: None,
                };
                read_text(&whole, &real, u32::MAX).map_err(|problem| problem.replace('`', ""))
            });
        match read {
            Ok(file) => {
                problems.extend(file.damage());
                files.push(file);
            }
            Err(problem) => problems.push(problem),
        }
    }
    (files, problems)
}

/// A file the user chose in the window, which is told only its name and content.
pub fn read_chosen(name: &str, content: Vec<u8>) -> Result<AttachedFile, String> {
    let content = match documents::kind_of(name) {
        Some(_) if content.len() > documents::MAX_BYTES => return Err(format!("{name}{TOO_LARGE}.")),
        Some(kind) => documents::to_text(kind, content).map_err(|why| format!("{name} {why}."))?,
        None => match documents::no_way(name) {
            Some(why) => return Err(format!("{name} {why}.")),
            None => content,
        },
    };
    if content.len() > MAX_TEXT_BYTES {
        let is = if documents::kind_of(name).is_some() { "has more than 1 MB of text" } else { "is larger than 1 MB" };
        return Err(format!("{name} {is}, more than a model can take in."));
    }
    let text = readable(&content, 1).map_err(|why| format!("{name} {why}."))?;
    Ok(AttachedFile {
        path: name.to_string(),
        lines: None,
        tokens: estimate_tokens(&text),
        text,
        part_of: None,
    })
}

fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), dirs::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(path),
    }
}

/// The file's real location, if that is inside a shared folder and doesn't look like a secret.
fn resolve(path: &str, folders: &[PathBuf]) -> Result<PathBuf, Problem> {
    let asked = expand_home(path.trim());
    if !asked.is_absolute() {
        return Err(format!("`{path}` is not an absolute path.").into());
    }
    let shared = |p: &Path| folders.iter().any(|f| p.starts_with(f));
    let outside = || {
        let folder = asked.parent().unwrap_or(&asked).display();
        let now = if folders.is_empty() {
            "none are shared yet".to_string()
        } else {
            let list: Vec<String> = folders.iter().map(|f| f.display().to_string()).collect();
            format!("shared now: {}", list.join(", "))
        };
        let text = format!(
            "`{path}` is outside the folders shared with agents ({now}). Only the user can share {folder}, in GLASSROOM under Settings > Files for Agents. Ask them, or pass the text in `context`."
        );
        Problem { text, outside: true }
    };
    let real = match fs::canonicalize(&asked) {
        Ok(real) => real,
        Err(err) => {
            // Say that a file is missing only where the agent may look
            let parent = asked.parent().and_then(|p| fs::canonicalize(p).ok());
            return Err(match parent {
                Some(parent) if shared(&parent) => {
                    format!("`{path}`: {}.", describe_error(&err)).into()
                }
                _ => outside(),
            });
        }
    };
    if !shared(&real) {
        return Err(outside());
    }
    match secret_part(&real) {
        Some(secret) => Err(format!(
            "`{path}` is never read for agents, because {secret} usually holds secrets."
        )
        .into()),
        None => Ok(real),
    }
}

/// The part of a path that marks it as a likely secret. This goes by name only: it can't find a
/// password inside an ordinary file.
fn secret_part(path: &Path) -> Option<String> {
    let names: Vec<String> = path
        .iter()
        .map(|part| part.to_string_lossy().to_lowercase())
        .collect();
    if let Some(folder) = names.iter().find(|n| SECRET_FOLDERS.contains(&n.as_str())) {
        return Some(folder.clone());
    }
    let name = names.last()?;
    let secret = SECRET_NAMES.contains(&name.as_str())
        || SECRET_STARTS.iter().any(|s| name.starts_with(s))
        || SECRET_ENDS.iter().any(|s| name.ends_with(s))
        // Google's key files
        || (name.ends_with(".json") && name.replace('_', "-").starts_with("service-account"));
    secret.then(|| name.clone())
}

fn describe_error(err: &std::io::Error) -> String {
    match err.kind() {
        ErrorKind::NotFound => "not found".to_string(),
        ErrorKind::PermissionDenied => "macOS doesn't let GLASSROOM read it. The user can allow that in System Settings > Privacy & Security > Files and Folders".to_string(),
        _ => err.to_string(),
    }
}

/// Opens a path that was just resolved. It has no links in it, so a link found now was put there
/// after the check, to lead out of the shared folder; the open then fails. Without O_NONBLOCK, a
/// named pipe would wait forever.
fn open_resolved(real: &Path) -> std::io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
        .open(real)
}

const TOO_LARGE: &str = " is larger than 50 MB";

/// The content of a document. Errors go behind the file's name.
fn read_whole(real: &Path) -> Result<Vec<u8>, String> {
    let failed = |err: std::io::Error| format!(": {}", describe_error(&err));
    let file = open_resolved(real).map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(" is not a regular file".to_string());
    }
    let mut content = Vec::new();
    file.take(documents::MAX_BYTES as u64 + 1).read_to_end(&mut content).map_err(failed)?;
    if content.len() > documents::MAX_BYTES { Err(TOO_LARGE.to_string()) } else { Ok(content) }
}

fn read_text(want: &FileRequest, real: &Path, room: u32) -> Result<AttachedFile, String> {
    let path = &want.path;
    let failed = |err: std::io::Error| format!("`{path}`: {}.", describe_error(&err));
    let file = open_resolved(real).map_err(failed)?;
    let meta = file.metadata().map_err(failed)?;
    if meta.is_dir() {
        return Err(format!("`{path}` is a folder. Pass the files in it."));
    }
    if !meta.is_file() {
        return Err(format!("`{path}` is not a regular file."));
    }
    let ranged = want.start_line.is_some() || want.end_line.is_some();
    let (from, to) = (
        want.start_line.unwrap_or(1).max(1),
        want.end_line.unwrap_or(u32::MAX),
    );
    if from > to {
        return Err(format!("`{path}`: start_line {from} is after end_line {to}."));
    }

    // Lines of a document are the lines of the text in it
    let name = real.to_string_lossy();
    let kind = documents::kind_of(&name);
    let mut reader: Box<dyn BufRead> = match kind {
        Some(kind) => {
            let content = read_whole(real).map_err(|why| format!("`{path}`{why}."))?;
            let text = documents::to_text(kind, content).map_err(|why| format!("`{path}` {why}."))?;
            Box::new(Cursor::new(text))
        }
        None => match documents::no_way(&name) {
            Some(why) => return Err(format!("`{path}` {why}.")),
            None => Box::new(BufReader::new(file.take(MAX_SCAN_BYTES))),
        },
    };
    let mut text: Vec<u8> = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    let mut scanned: u64 = 0;
    let mut last: u32 = 0;
    let mut parts = Parts::new(from, room.saturating_sub(wrapping(path)));
    let mut too_long = false;
    let mut place = documents::Place::default();
    while last < to {
        line.clear();
        let n = reader.read_until(b'\n', &mut line).map_err(failed)?;
        if n == 0 {
            break;
        }
        scanned += n as u64;
        last += 1;
        if last < from && kind.is_some() {
            place.pass(&String::from_utf8_lossy(&line));
        }
        if last >= from {
            parts.add(&documents::without_pictures(&without_terminal_codes(&String::from_utf8_lossy(&line))));
            too_long |= text.len() + line.len() > MAX_TEXT_BYTES;
            // Read on only to say how long it is
            if !too_long {
                text.extend_from_slice(&line);
            }
        }
    }
    if scanned >= MAX_SCAN_BYTES {
        return Err(format!(
            "`{path}` is larger than 100 MB. Search it first and write only the lines that matter to a file."
        ));
    }
    if ranged && last < from {
        return Err(format!("`{path}` has only {last} lines."));
    }
    let text = readable(&text, from).map_err(|why| format!("`{path}` {why}."))?;
    let part_of = kind.and_then(|kind| place.name(kind, &text));
    let around = part_of.as_deref().map_or(0, estimate_tokens);
    if too_long {
        return Err(format!(
            "`{path}`: that is more than 1 MB of text. Use start_line and end_line. {}.",
            parts.describe()
        ));
    }
    Ok(AttachedFile {
        path: real.display().to_string(),
        lines: ranged.then_some((from, last)),
        tokens: estimate_tokens(&text) + around,
        text,
        part_of,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_chosen_file_goes_by_the_same_rules_as_a_dropped_one() {
        let file = read_chosen("notes.md", b"\xef\xbb\xbf# Notes\n\n".to_vec()).unwrap();
        assert_eq!((file.path.as_str(), file.text.as_str()), ("notes.md", "# Notes"));
        assert!(file.tokens > 0);
        let problem = |content| read_chosen("a.dat", content).unwrap_err();
        assert!(problem(vec![b'a', 0]).contains("not a UTF-8 text file"));
        assert!(problem(vec![0xff, 0xfe]).contains("not a UTF-8 text file"));
        assert!(problem(vec![b'x'; MAX_TEXT_BYTES + 1]).contains("larger than 1 MB"));
        let picture = read_chosen("a.png", vec![b'a', 0]).unwrap_err();
        assert_eq!(picture, "a.png is a picture. GLASSROOM reads only text.");
        assert!(read_chosen("a.pptx", vec![0]).unwrap_err().contains("Save it as a PDF first"));
    }

    /// The first page of a contract alone would look like all of it.
    #[test]
    fn pages_nobody_can_read_are_told() {
        let file = |path: &str, text: &str| AttachedFile { path: path.into(), text: text.into(), ..Default::default() };
        let text = "[Page 1]\nCover\n\n[Page 2]\n(no text on this page)\n\n[Page 3]\n(no text on this page)";
        let said = file("/w/a.pdf", text).damage().unwrap();
        assert!(said.starts_with("2 of 3 pages in /w/a.pdf have no text"), "{said}");
        assert_eq!(file("/w/a.txt", text).damage(), None);
        assert_eq!(file("/w/a.pdf", "[Page 1]\nCover").damage(), None);
    }

    /// Every way in: chosen, dropped, and named by an agent, also with lines and through a link.
    #[test]
    fn documents_come_in_as_their_text() {
        let d = dir();
        let table = include_bytes!("../tests/fixtures/table.xlsx");
        let at = d.0.join("shared/table.xlsx");
        fs::write(&at, table).unwrap();
        symlink(&at, d.0.join("shared/latest")).unwrap();
        let folders = [d.0.join("shared").display().to_string()];

        let chosen = read_chosen("table.xlsx", table.to_vec()).unwrap();
        assert!(chosen.text.starts_with("[Sheet Kosten 2026]\nPosten\tDatum") && chosen.tokens > 20);
        let (files, problems) = read_dropped(std::slice::from_ref(&at));
        assert_eq!((files[0].text.as_str(), problems.len()), (chosen.text.as_str(), 0));
        assert_eq!(files[0].path, at.display().to_string());
        for path in ["shared/table.xlsx", "shared/latest"] {
            assert_eq!(read_shared(&[want(d.0.join(path))], &folders, 40_000).unwrap()[0].text, chosen.text);
        }
        let row = FileRequest { start_line: Some(3), end_line: Some(3), ..want(&at) };
        let row = read_shared(&[row], &folders, 40_000).unwrap().remove(0);
        assert_eq!((row.text.as_str(), row.lines), ("Miete\t2026-03-01\t1200.5", Some((3, 3))));

        // Lines from the middle don't say what they are
        let header = header(&row.describe());
        assert!(header.ends_with(" lines=\"3-3\" part_of=\"Sheet Kosten 2026, first row: Posten | Datum | Betrag €\">"), "{header}");
        assert!(row.tokens > estimate_tokens(&row.text));
        let top = FileRequest { start_line: Some(1), end_line: Some(3), ..want(&at) };
        assert_eq!(read_shared(&[top], &folders, 40_000).unwrap()[0].part_of, None);

        fs::write(d.0.join("shared/broken.pdf"), "nothing").unwrap();
        let broken = d.0.join("shared/broken.pdf");
        let err = read_shared(&[want(&broken)], &folders, 40_000).unwrap_err().to_string();
        assert!(err.contains("broken.pdf` can't be read. It may be damaged"), "{err}");
        assert_eq!(read_dropped(&[broken]).1, ["broken.pdf can't be read. It may be damaged or locked with a password."]);

        // A notebook that is large only because of its pictures
        let picture = "iVBORw0KGgoAAAANSUhEUgAA".repeat(100_000);
        let notebook = format!("{{\n\"image/png\": \"{picture}\",\n\"source\": \"plot(x)\"\n}}");
        let (files, problems) = {
            fs::write(d.0.join("a.ipynb"), &notebook).unwrap();
            read_dropped(&[d.0.join("a.ipynb")])
        };
        assert!(files[0].text.contains("\"source\": \"plot(x)\"") && files[0].tokens < 100, "{problems:?}");
        // The same as plain text, asked for by its line
        let log = d.0.join("shared/a.log");
        fs::write(&log, &notebook[..900_000]).unwrap();
        let text = &read_shared(&[want(&log)], &folders, 40_000).unwrap()[0].text;
        assert!(text.starts_with("{\n\"image/png\": \"[") && text.len() < 100, "{}", &text[..60]);
    }

    #[test]
    fn dropped_files_are_read_and_the_rest_is_explained() {
        let d = dir();
        let at = |name: &str| d.0.join(name);
        fs::write(at("notes.md"), "\u{feff}# Notes\nÜber alles\n").unwrap();
        fs::write(at(".env"), "KEY=1").unwrap();
        fs::write(at("photo.png"), [0x89, b'P', 0, 0xff]).unwrap();
        fs::write(at("huge.log"), vec![b'x'; MAX_TEXT_BYTES + 1]).unwrap();
        symlink(at("notes.md"), at("link.md")).unwrap();
        let names = ["notes.md", ".env", "link.md", "photo.png", "huge.log", "shared", "gone.txt"];
        let paths: Vec<PathBuf> = names.iter().map(|n| at(n)).collect();

        let (files, problems) = read_dropped(&paths);
        let texts: Vec<&str> = files.iter().map(|f| f.text.as_str()).collect();
        assert_eq!(texts, ["# Notes\nÜber alles", "KEY=1", "# Notes\nÜber alles"]);
        assert!(files[0].path.ends_with("/notes.md") && files[0].tokens > 0);
        assert_eq!(
            problems,
            [
                "photo.png is a picture. GLASSROOM reads only text.",
                "huge.log is larger than 1 MB, more than a model can take in.",
                "shared is a folder. Drop the files in it.",
                "gone.txt: not found.",
            ]
        );

        let many = vec![at("notes.md"); MAX_FILES + 2];
        let (files, problems) = read_dropped(&many);
        assert_eq!((files.len(), problems.len()), (MAX_FILES, 1));
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn dir() -> Dir {
        let d = std::env::temp_dir().join(format!("glassroom_files_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(d.join("shared/sub")).unwrap();
        fs::create_dir_all(d.join("shared-not")).unwrap();
        Dir(fs::canonicalize(d).unwrap())
    }

    fn want(path: impl AsRef<Path>) -> FileRequest {
        FileRequest {
            path: path.as_ref().display().to_string(),
            start_line: None,
            end_line: None,
        }
    }

    #[test]
    fn only_ordinary_files_in_shared_folders_are_read() {
        let d = dir();
        let shared = d.0.join("shared");
        let folders = [shared.display().to_string()];
        let read = |p: &Path| read_shared(&[want(p)], &folders, 40_000);
        let refused = |p: &Path, why: &str| {
            let err = read(p).expect_err(&p.display().to_string()).to_string();
            assert!(err.contains(why), "{}: {err}", p.display());
            assert!(!err.contains("hunter2"), "{err}");
        };
        let put = |name: &str, body: &[u8]| {
            let p = d.0.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
            p
        };

        let ok = put("shared/sub/notes.txt", b"one\ntwo\nthree\n");
        assert_eq!(read(&ok).unwrap()[0].text, "one\ntwo\nthree");

        // Outside: next to it, through "..", through a link, and by a name that only starts alike
        let secret = put("secret.txt", b"hunter2");
        refused(&secret, "outside the folders");
        refused(&shared.join("../secret.txt"), "outside the folders");
        refused(&put("shared-not/a.txt", b"hunter2"), "outside the folders");
        symlink(&secret, shared.join("innocent.txt")).unwrap();
        refused(&shared.join("innocent.txt"), "outside the folders");
        symlink(&d.0, shared.join("up")).unwrap();
        refused(&shared.join("up/secret.txt"), "outside the folders");
        // The answer must not reveal what exists elsewhere
        refused(&d.0.join("no-such-file"), "outside the folders");
        refused(&shared.join("no-such-file"), "not found");

        // Likely secrets inside, however they are written or linked
        for name in [".env", ".ENV", ".env.local", "prod.env", "server.PEM", "id_rsa", "credentials.json", ".env-prod", ".credentials.json", "main.tfstate", "service_account-1.json"] {
            refused(&put(&format!("shared/sub/{name}"), b"hunter2"), "secrets");
        }
        refused(&put("shared/.git/config", b"hunter2"), "secrets");
        symlink(shared.join("sub/server.PEM"), shared.join("cert.txt")).unwrap();
        refused(&shared.join("cert.txt"), "secrets");

        // Swapped for a link after the check
        for late in ["innocent.txt", "up/secret.txt"] {
            assert!(open_resolved(&shared.join(late)).is_err(), "{late}");
        }
        assert!(open_resolved(&ok).is_ok());

        // Not text
        refused(&put("shared/data.bin", b"a\0b"), "not a UTF-8");
        refused(&put("shared/latin1.txt", b"caf\xe9"), "not a UTF-8");
        refused(&shared.join("sub"), "is a folder");
        let pipe = shared.join("pipe");
        assert!(
            std::process::Command::new("/usr/bin/mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        refused(&pipe, "not a regular file");
        refused(Path::new("sub/notes.txt"), "not an absolute path");

        // All or nothing, and every problem is named
        let err = read_shared(&[want(&ok), want(&secret), want(shared.join("gone"))], &folders, 40_000)
            .unwrap_err()
            .to_string();
        assert!(err.contains("secret.txt") && err.contains("gone"), "{err}");
        // Nothing is shared by default
        let err = read_shared(&[want(&ok)], &[], 40_000).unwrap_err().to_string();
        assert!(err.contains("none are shared yet"), "{err}");
    }

    #[test]
    fn a_folder_replaced_by_a_link_is_no_longer_shared() {
        let d = dir();
        let (shared, elsewhere) = (d.0.join("shared"), d.0.join("elsewhere"));
        let folders = [shared.display().to_string()];
        fs::write(shared.join("a.txt"), "mine").unwrap();
        assert!(read_shared(&[want(shared.join("a.txt"))], &folders, 40_000).is_ok());
        fs::rename(&shared, &elsewhere).unwrap();
        symlink(&elsewhere, &shared).unwrap();
        for path in [shared.join("a.txt"), elsewhere.join("a.txt")] {
            let err = read_shared(&[want(path)], &folders, 40_000).unwrap_err().to_string();
            assert!(err.contains("none are shared yet"), "{err}");
        }
    }

    #[test]
    fn ranges_and_size_limits() {
        let d = dir();
        let shared = d.0.join("shared");
        let folders = [shared.display().to_string()];
        let big = shared.join("big.log");
        let body: String = (1..=100_000).map(|n| format!("line number {n}\n")).collect();
        fs::write(&big, &body).unwrap();
        let range = |from, to| {
            let req = FileRequest {
                start_line: from,
                end_line: to,
                ..want(&big)
            };
            read_shared(&[req], &folders, 40_000).map(|mut f| f.remove(0))
        };
        let err = range(None, None).unwrap_err().to_string();
        assert!(err.contains("1 MB") && err.contains("ends at line 100000"), "{err}");
        assert!(err.contains("would take 25 jobs (1-"), "{err}");
        assert!(range(Some(2), None).unwrap_err().to_string().contains("1 MB"));
        let part = range(Some(99_999), None).unwrap();
        assert_eq!(part.text, "line number 99999\nline number 100000");
        assert_eq!(part.lines, Some((99_999, 100_000)));
        assert_eq!(range(None, Some(1)).unwrap().text, "line number 1");
        assert!(range(Some(5), Some(4)).is_err());
        let err = range(Some(200_000), None).unwrap_err().to_string();
        assert!(err.contains("only 100000 lines"), "{err}");
        assert!(for_model(&part.describe(), "x").contains("lines=\"99999-100000\""));

        // Every suggested part fits, and together they are the whole file
        let whole = range(None, Some(30_000)).unwrap();
        let parts = whole.suggest_parts(40_000).unwrap();
        let ranges = parts.rsplit(": ").next().unwrap();
        let mut next = 1;
        for part in ranges.split(", ") {
            let (from, to) = part.split_once('-').unwrap();
            let (from, to): (u32, u32) = (from.parse().unwrap(), to.parse().unwrap());
            assert_eq!(from, next, "{parts}");
            assert!(range(Some(from), Some(to)).unwrap().tokens <= 40_000);
            next = to + 1;
        }
        assert_eq!(next, 30_001);
        assert!(whole.suggest_parts(whole.tokens).is_none());

        // A line that no job can hold is never offered as a part that fits
        let giant = "x1 ".repeat(5_000);
        let file = |text: String| AttachedFile {
            path: "/tmp/a.log".into(),
            lines: None,
            tokens: estimate_tokens(&text),
            text,
            part_of: None,
        };
        let parts = file(giant.clone()).suggest_parts(1_000).unwrap();
        assert!(!parts.contains("fits") && parts.contains("Line 1 is too long for any job"), "{parts}");
        let parts = file(format!("one\ntwo\n{giant}\nfour")).suggest_parts(1_000).unwrap();
        assert!(parts.contains("ranges fits: 1-2, 4-4. Line 3 is too long"), "{parts}");

        let many: Vec<FileRequest> = (0..=MAX_LISTED).map(|_| want(&big)).collect();
        assert!(read_shared(&many, &folders, 40_000).is_err());
    }

    #[test]
    fn logs_are_read_as_they_really_are() {
        let d = dir();
        let folders = vec![d.0.join("shared").display().to_string()];
        let read = |name: &str, content: &[u8]| {
            let path = d.0.join("shared").join(name);
            fs::write(&path, content).unwrap();
            read_shared(&[want(&path)], &folders, 40_000).map(|mut files| files.remove(0))
        };
        // Colours, a window title and a cursor command go; brackets in the text stay
        let log = read("colour.log", b"\x1b[2m12:01\x1b[0m \x1b[1;31mERROR\x1b[0m [db] \x1b]0;title\x07gone\x1b[K\n").unwrap();
        assert_eq!(log.text, "12:01 ERROR [db] gone");
        assert_eq!((log.tokens, log.damage()), (estimate_tokens(&log.text), None));

        let mut long = b"all is well here\n".repeat(100);
        long.extend_from_slice(b"caf\xe9 closed\n");
        let log = read("damaged.log", &long).unwrap();
        assert!(log.text.ends_with("caf\u{fffd} closed"));
        assert!(log.damage().unwrap().starts_with("1 character in "), "{:?}", log.damage());

        // Text in another encoding has too many of them. The way out is in the answer
        let other = b"stra\xdfe, caf\xe9, \xfcber, m\xfcde\n".repeat(50);
        let refused = read("latin1.txt", &other).unwrap_err().to_string();
        assert!(refused.contains("200 of its characters can't be read, the first in line 1"), "{refused}");
        assert!(read("utf16.txt", b"\xff\xfea\0b\0").is_err());
    }

    #[test]
    fn whole_disks_and_the_home_folder_cannot_be_shared() {
        let home = dirs::home_dir().unwrap();
        for path in ["/", "/Users", "~", "~/Library", "relative", ""] {
            assert!(shareable_folder(path).is_err(), "{path}");
        }
        assert!(shareable_folder(&home.display().to_string()).is_err());
        // The data of other apps, and this app's own chats
        for inside in ["Library/Application Support", "Library/Mobile Documents"] {
            if home.join(inside).is_dir() {
                assert!(shareable_folder(&format!("~/{inside}")).is_err(), "{inside}");
            }
        }
        let icloud_drive = "Library/Mobile Documents/com~apple~CloudDocs";
        if fs::read_dir(home.join(icloud_drive)).is_ok() {
            assert!(shareable_folder(&format!("~/{icloud_drive}")).is_ok());
        }
        let d = dir();
        assert_eq!(
            shareable_folder(&format!("{}/shared/../shared", d.0.display())).unwrap(),
            d.0.join("shared")
        );
    }

    #[test]
    fn a_bare_path_is_accepted() {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default, deserialize_with = "file_list")]
            files: Vec<FileRequest>,
        }
        let parse = |v: Value| serde_json::from_value::<Args>(v).map(|a| a.files);
        let files = parse(json!({"files": ["/a", {"path": "/b", "start_line": 3}]})).unwrap();
        assert_eq!((files[0].path.as_str(), files[1].start_line), ("/a", Some(3)));
        assert!(parse(json!({"files": null})).unwrap().is_empty());
        assert!(parse(json!({"files": [7]})).is_err());
        let misspelled = parse(json!({"files": [{"path": "/a", "lines": "1-5"}]})).unwrap_err();
        assert!(misspelled.to_string().contains("`start_line`"), "{misspelled}");
    }
}
