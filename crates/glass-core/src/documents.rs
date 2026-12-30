//! The text of files that aren't text: PDF, Word and Excel, and the parts of notebooks, web pages
//! and e-mails that a model can read.
//!
//! PDF and Word go through macOS's own readers, as programs of their own: a damaged file can end
//! or stall them, but not GLASSROOM. They get the content, never a path, and write no files.
mod mail;
mod word;

use crate::quotes::re;
use calamine::{Data, DataRef, ExcelDateTime, Reader, Xls, Xlsx};
use regex::Regex;
use serde_json::Value;
use std::borrow::Cow;
use std::io::{Cursor, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

/// Of the file itself. Its text is far smaller and has a limit of its own.
pub const MAX_BYTES: usize = 50_000_000;
/// A book of 1,000 pages takes a few seconds.
const PATIENCE: Duration = Duration::from_secs(60);
/// A small file can unpack to more than this Mac has. Nothing reads further into a text than this.
const MAX_TEXT: usize = 100_000_000;
const TOO_MUCH: &str = "holds far more than a model can take in, or takes too long to read. Save the part you need as a file of its own";
/// Shorter runs of letters and digits can be a key or a checksum that someone asks about.
const EMBEDDED: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Pdf,
    /// With the name `textutil` has for it
    Word(&'static str),
    Excel,
    OldExcel,
    Notebook,
    Mail,
    /// Text, but often with whole pictures written as letters in it
    WithPictures,
}

fn ending(name: &str) -> String {
    Path::new(name).extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

pub fn kind_of(name: &str) -> Option<Kind> {
    Some(match ending(name).as_str() {
        "pdf" => Kind::Pdf,
        "docx" | "docm" | "dotx" => Kind::Word("docx"),
        "doc" => Kind::Word("doc"),
        "rtf" => Kind::Word("rtf"),
        "odt" => Kind::Word("odt"),
        "xlsx" | "xlsm" | "xltx" => Kind::Excel,
        "xls" => Kind::OldExcel,
        "ipynb" => Kind::Notebook,
        "eml" => Kind::Mail,
        "html" | "htm" | "svg" => Kind::WithPictures,
        _ => return None,
    })
}

/// What a file is that no model can get from here, and what to do instead.
pub fn no_way(name: &str) -> Option<&'static str> {
    Some(match ending(name).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif" | "tif" | "tiff" | "bmp" | "ico" => {
            "is a picture. GLASSROOM reads only text"
        }
        "ppt" | "pptx" | "pages" => "can't be read here. Save it as a PDF first",
        "numbers" | "ods" | "xlsb" => "can't be read here. Save it as an Excel file (.xlsx) first",
        "mp3" | "m4a" | "wav" | "mp4" | "mov" => "is a recording. GLASSROOM reads only text",
        "zip" | "gz" | "7z" | "rar" | "tar" | "dmg" => "is an archive. Unpack it and take the files in it",
        _ => return None,
    })
}

/// The text of a file of this kind, or why there is none, as the end of a sentence.
pub fn to_text(kind: Kind, content: Vec<u8>) -> Result<Vec<u8>, String> {
    let unreadable = || "can't be read. It may be damaged or locked with a password".to_string();
    let text = match kind {
        Kind::Pdf => {
            let out = run("/usr/bin/osascript", &["-l", "JavaScript", "-e", PDF_TEXT], content)?;
            let (state, text) = out.split_once('\n').unwrap_or((&out, ""));
            match state.trim() {
                "read" => text.replace('\u{fffc}', ""),
                "locked" => return Err("is locked with a password. Save a copy without one first".to_string()),
                "scan" => return Err("has no text in it. It is probably a scan or made of pictures".to_string()),
                _ => return Err(unreadable()),
            }
        }
        Kind::Word(format) => {
            // Many a ".doc" is one of the others inside
            let begins = |sign: &[u8]| content.starts_with(sign);
            let format = match () {
                _ if begins(b"{\\rtf") => "rtf",
                _ if begins(b"PK") && format == "doc" => "docx",
                _ if begins(b"\xd0\xcf\x11\xe0") => "doc",
                _ => format,
            };
            // A damaged file must not end a job with it, and one that is only built in a way that
            // this doesn't know goes to macOS's reader
            let whole = || catch_unwind(|| word::text(content.clone())).ok().flatten();
            if format == "docx" && let Some(text) = whole().filter(|text| !text.trim().is_empty()) {
                return Ok(text.into_bytes());
            }
            let options = ["-stdin", "-stdout", "-noload", "-convert", "txt", "-encoding", "UTF-8", "-format", format];
            let text = run("/usr/bin/textutil", &options, content)?;
            if text.trim().is_empty() {
                return Err(unreadable().replace("read. It", "read, or has no text. It"));
            }
            text.replace('\u{fffc}', "")
        }
        Kind::Excel | Kind::OldExcel => {
            if kind == Kind::Excel && !shared_texts_fit(&content, 2 * MAX_TEXT) {
                return Err(TOO_MUCH.to_string());
            }
            // The reader is a package from outside, and a damaged file must not end a job with it
            let read = catch_unwind(AssertUnwindSafe(|| match kind {
                Kind::Excel => sheets(content, MAX_TEXT).ok(),
                _ => old_sheets(content).ok(),
            }));
            let text = read.ok().flatten().ok_or_else(unreadable)?.ok_or(TOO_MUCH)?;
            if text.is_empty() {
                return Err("has no filled cells".to_string());
            }
            text
        }
        Kind::Mail => {
            let from_html = |page: String| {
                let options = ["-stdin", "-stdout", "-noload", "-convert", "txt", "-encoding", "UTF-8", "-format", "html", "-inputencoding", "UTF-8"];
                run("/usr/bin/textutil", &options, page.into_bytes()).ok().filter(|text| !text.trim().is_empty())
            };
            match mail::text(&content, &from_html) {
                Some(text) => without_pictures(&text).into_owned(),
                None => return Ok(content),
            }
        }
        Kind::Notebook | Kind::WithPictures => match String::from_utf8(content) {
            Ok(text) => {
                let read = if kind == Kind::Notebook { notebook(&text) } else { None };
                let text = read.unwrap_or(text);
                match without_pictures(&text) {
                    Cow::Borrowed(_) => text,
                    Cow::Owned(short) => short,
                }
            }
            // Whoever reads it as text says what is wrong with it
            Err(other) => return Ok(other.into_bytes()),
        },
    };
    Ok(text.into_bytes())
}

/// The cells of a notebook with their results. As it is saved, a table stands in it twice and each
/// line in quotation marks, which takes several times the room. None if it is no notebook.
fn notebook(saved: &str) -> Option<String> {
    // One text, or its lines
    let said = |value: &Value| match value {
        Value::Array(lines) => lines.iter().filter_map(Value::as_str).collect::<String>(),
        other => other.as_str().unwrap_or_default().to_string(),
    };
    let book: Value = serde_json::from_str(saved).ok()?;
    let mut parts = Vec::new();
    for (at, cell) in book["cells"].as_array()?.iter().enumerate() {
        let kind = cell["cell_type"].as_str().unwrap_or("text");
        parts.push(format!("[Cell {}, {kind}]\n{}", at + 1, said(&cell["source"]).trim_end()));
        for output in cell["outputs"].as_array().into_iter().flatten() {
            let data = &output["data"];
            let text = match output["output_type"].as_str() {
                Some("stream") => said(&output["text"]),
                Some("error") => {
                    let trace = output["traceback"].as_array().into_iter().flatten().filter_map(Value::as_str);
                    trace.collect::<Vec<_>>().join("\n")
                }
                _ => {
                    let plain = said(&data["text/plain"]);
                    // "<IPython.core.display.Markdown object>" is all that some have as plain text
                    let is_name = plain.trim().is_empty() || plain.starts_with('<') && plain.trim_end().ends_with('>') && !plain.trim().contains('\n');
                    let better = [said(&data["text/markdown"]), from_page(&said(&data["text/html"])), said(&data["text/latex"])];
                    better.into_iter().find(|text| is_name && !text.trim().is_empty()).unwrap_or(plain)
                }
            };
            let picture = data.as_object().is_some_and(|kinds| kinds.keys().any(|kind| kind.starts_with("image/")));
            let picture = if picture { " (with a picture that was left out)" } else { "" };
            parts.push(format!("[Result{picture}]\n{}", text.trim_end()));
        }
    }
    Some(parts.join("\n\n"))
}

/// The text of a small piece of a web page, with the rows of its tables as rows.
fn from_page(page: &str) -> String {
    static UNSEEN: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<(style|script)\b.*?</(style|script)>|<!--.*?-->"));
    static SPACE: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
    static CELL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)</t[dh]> ?"));
    static LINE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i) ?(</(tr|p|div|li|h\d|caption)>|<br ?/?>) ?"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"</?[a-zA-Z][^>]*>"));
    let text = SPACE.replace_all(&UNSEEN.replace_all(page, ""), " ").into_owned();
    let text = LINE.replace_all(&CELL.replace_all(&text, "\t"), "\n").into_owned();
    let text = TAG.replace_all(&text, "").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let lines = text.lines().map(|line| line.trim_end().trim_start_matches(' ')).filter(|line| !line.is_empty());
    lines.collect::<Vec<_>>().join("\n")
}

/// What `PDF_TEXT` writes for a page without any.
const NO_TEXT: &str = "(no text on this page)";

/// How many pages of a PDF have no text, and how many there are.
pub fn pages_without_text(text: &str) -> (usize, usize) {
    let is_page = |line: &&str| line.strip_prefix("[Page ").and_then(|rest| rest.strip_suffix(']')).is_some_and(|n| n.parse::<u32>().is_ok());
    (text.lines().filter(|line| *line == NO_TEXT).count(), text.lines().filter(is_page).count())
}

/// Where in a document some lines begin.
#[derive(Default)]
pub struct Place {
    mark: String,
    /// Of a sheet: mostly the names of its columns
    first_row: String,
}

impl Place {
    /// For each line above them, in order.
    pub fn pass(&mut self, line: &str) {
        let line = line.trim_end();
        if ["[Sheet ", "[Page ", "[Cell "].iter().any(|mark| line.starts_with(mark)) && line.ends_with(']') {
            self.mark = line.trim_matches(['[', ']']).to_string();
            self.first_row.clear();
        } else if self.first_row.is_empty() {
            self.first_row = line.chars().take(1_000).collect();
        }
    }

    /// None if the lines say it themselves, or it is no such document.
    pub fn name(self, kind: Kind, lines: &str) -> Option<String> {
        if self.mark.is_empty() || lines.starts_with('[') {
            return None;
        }
        match kind {
            Kind::Pdf | Kind::Notebook => Some(self.mark),
            Kind::Excel | Kind::OldExcel if self.first_row.is_empty() => Some(self.mark),
            Kind::Excel | Kind::OldExcel => Some(format!("{}, first row: {}", self.mark, self.first_row.replace('\t', " | "))),
            _ => None,
        }
    }
}

/// Reads the PDF from standard input. The first line of the answer says how it went. With several
/// pages each begins with its number, so that an answer can name the page. What was filled into a
/// form or stuck onto a page isn't part of the page's own text.
const PDF_TEXT: &str = r#"
ObjC.import("PDFKit");
function run() {
  const say = (text) => $.NSFileHandle.fileHandleWithStandardOutput.writeData(
    $(text).dataUsingEncoding($.NSUTF8StringEncoding));
  const pdf = $.PDFDocument.alloc.initWithData(
    $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile);
  if (pdf.isNil()) return say("damaged");
  if (pdf.isLocked) return say("locked");
  const pages = [];
  let hasText = false;
  for (let i = 0; i < pdf.pageCount; i++) {
    const page = pdf.pageAtIndex(i);
    const lines = [(ObjC.unwrap(page.string) || "").trim()];
    const added = page.annotations;
    for (let k = 0; k < added.count; k++) {
      const one = added.objectAtIndex(k);
      const kind = ObjC.unwrap(one.type);
      if (kind === "Widget") {
        const name = ObjC.unwrap(one.fieldName) || "field";
        const isButton = ObjC.unwrap(one.widgetFieldType) === "/Btn";
        const value = isButton ? "" : ObjC.unwrap(one.widgetStringValue);
        if (value) lines.push("[Filled in] " + name + ": " + value);
        if (isButton && Number(one.buttonWidgetState) === 1) lines.push("[Ticked] " + name);
      } else if (kind !== "Link" && kind !== "Popup") {
        const said = ObjC.unwrap(one.contents);
        if (said) lines.push("[Comment] " + said);
      }
    }
    const text = lines.join("\n").trim();
    hasText = hasText || /[^\s\ufffc]/.test(text);
    pages.push(pdf.pageCount > 1 ? "[Page " + (i + 1) + "]\n" + (text || "(no text on this page)") : text);
  }
  say(hasText ? "read\n" + pages.join("\n\n") : "scan");
}
"#;

fn run(program: &str, options: &[&str], content: Vec<u8>) -> Result<String, String> {
    let failed = |err: std::io::Error| format!("can't be read: {err}");
    let mut child = Command::new(program)
        .args(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let (Some(mut to), Some(mut from)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("can't be read".to_string());
    };
    // Both at once, or each side could wait for the other. If the program ends early, writing fails
    std::thread::spawn(move || to.write_all(&content));
    let (done, out) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let read = from.read_to_end(&mut text).map(|_| text);
        let _ = done.send(read);
    });
    let out = out.recv_timeout(PATIENCE);
    if out.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    match out {
        Ok(text) => Ok(String::from_utf8_lossy(&text.map_err(failed)?).into_owned()),
        Err(_) => Err("takes too long to read".to_string()),
    }
}

/// Excel saves each text once, however many cells have it, and all of them are read at once.
fn shared_texts_fit(content: &[u8], most: usize) -> bool {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(content)) else { return true };
    let Ok(part) = zip.by_name("xl/sharedStrings.xml") else { return true };
    let most = most as u64;
    std::io::copy(&mut part.take(most + 1), &mut std::io::sink()).is_ok_and(|size| size <= most)
}

/// One block per sheet, one line per row, tabs between the cells. Cell by cell: a sheet with one
/// value far below the others would otherwise take memory for all the empty ones.
/// None if it is more than `most`.
fn sheets(content: Vec<u8>, most: usize) -> Result<Option<String>, calamine::XlsxError> {
    let begun = Instant::now();
    let mut book = Xlsx::new(Cursor::new(content))?;
    let mut text = String::new();
    for name in book.sheet_names() {
        let mut table = Table::default();
        // A sheet that only holds a chart has no cells
        let Ok(mut cells) = book.worksheet_cells_reader(&name) else { continue };
        while let Some(cell) = cells.next_cell_with_formula()? {
            let value = match (&cell.value, &cell.formula) {
                // Saved by a program that doesn't calculate, as Python's are
                (DataRef::Empty, Some(formula)) => format!("={}", clean(formula)),
                (DataRef::SharedString(text), _) => clean(text),
                (other, _) => shown(&other.clone().into()),
            };
            table.add(cell.pos, &value);
            if text.len() + table.text.len() > most || begun.elapsed() > PATIENCE {
                return Ok(None);
            }
        }
        table.finish(&name, &mut text);
    }
    Ok(Some(text))
}

fn old_sheets(content: Vec<u8>) -> Result<Option<String>, calamine::XlsError> {
    let mut book = Xls::new(Cursor::new(content))?;
    let mut text = String::new();
    for (name, range) in book.worksheets() {
        let mut table = Table::default();
        for (row, column, value) in range.used_cells() {
            table.add((row as u32, column as u32), &shown(value));
            if text.len() + table.text.len() > MAX_TEXT {
                return Ok(None);
            }
        }
        table.finish(&name, &mut text);
    }
    Ok(Some(text))
}

/// Rows without a value are left out, and so are empty cells at the end of a row.
#[derive(Default)]
struct Table {
    text: String,
    row: u32,
    column: u32,
}

impl Table {
    /// Beyond this many empty cells in a row, nobody meant a table.
    const GAP: u32 = 100;

    fn add(&mut self, (row, column): (u32, u32), value: &str) {
        if value.is_empty() {
            return;
        }
        if row != self.row && !self.text.is_empty() {
            self.text.push('\n');
            self.column = 0;
        }
        self.row = row;
        let gap = column.saturating_sub(self.column).min(Self::GAP);
        self.text.extend((0..gap).map(|_| '\t'));
        self.text.push_str(value);
        self.column = column;
    }

    fn finish(self, name: &str, text: &mut String) {
        if !self.text.is_empty() {
            let before = if text.is_empty() { "" } else { "\n\n" };
            text.push_str(&format!("{before}[Sheet {name}]\n{}", self.text));
        }
    }
}

/// A line break or tab inside a cell would look like the next row or cell.
fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shown(value: &Data) -> String {
    match value {
        Data::Empty => String::new(),
        Data::Int(n) => n.to_string(),
        Data::Float(n) => number(*n),
        Data::Bool(is) => if *is { "TRUE" } else { "FALSE" }.to_string(),
        Data::DateTime(at) => date(at),
        Data::Error(what) => what.to_string(),
        Data::String(text) | Data::DateTimeIso(text) | Data::DurationIso(text) => clean(text),
    }
}

/// As Excel shows it, with 15 digits: 0.1 + 0.2 is stored as 0.30000000000000004.
fn number(n: f64) -> String {
    format!("{n:.14e}").parse::<f64>().unwrap_or(n).to_string()
}

fn date(at: &ExcelDateTime) -> String {
    if at.is_duration() {
        let seconds = (at.as_f64() * 86_400.0).round() as i64;
        return format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60);
    }
    let Some(shown) = at.as_datetime() else { return number(at.as_f64()) };
    let text = shown.format("%Y-%m-%d %H:%M:%S").to_string();
    match (text.strip_suffix(" 00:00:00"), at.as_f64() < 1.0) {
        // A time without a day
        (_, true) => shown.format("%H:%M:%S").to_string(),
        (Some(day), _) => day.to_string(),
        (None, _) => text,
    }
}

/// Leaves out pictures and other files that are written as letters (Base64). One of 150 KB takes
/// more room than a model has for a whole job, and none can read it. The line numbers stay.
pub fn without_pictures(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut kept = String::new();
    let (mut from, mut at) = (0, 0);
    while at < bytes.len() {
        if !is_letter(bytes[at]) {
            at += 1;
            continue;
        }
        let run = Run::at(bytes, at);
        if run.is_embedded(&bytes[at..run.end]) {
            kept.push_str(&text[from..at]);
            kept.push_str(&format!("[{} KB of embedded data left out]", (run.letters * 3 / 4).div_ceil(1000)));
            kept.extend((0..run.lines).map(|_| '\n'));
            from = run.end;
        }
        at = run.end;
    }
    if from == 0 {
        return Cow::Borrowed(text);
    }
    kept.push_str(&text[from..]);
    Cow::Owned(kept)
}

fn is_letter(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/'
}

/// Base64 without anything in between, also when it goes on in the next line.
struct Run {
    end: usize,
    letters: usize,
    /// Line breaks in it
    lines: usize,
}

impl Run {
    /// E-mails break it after 76 letters, others after 60 or 64
    const LINE: usize = 60;

    fn at(bytes: &[u8], start: usize) -> Self {
        let mut run = Self { end: start, letters: 0, lines: 0 };
        loop {
            let rest = &bytes[run.end..];
            let length = rest.iter().take_while(|b| is_letter(**b)).count();
            run.end += length;
            run.letters += length;
            let rest = &bytes[run.end..];
            // As it is, and as notebooks write it inside a text
            let breaks: [(&[u8], usize); 4] = [(b"\r\n", 1), (b"\n", 1), (b"\\r\\n", 0), (b"\\n", 0)];
            let next = breaks.iter().find(|(sign, _)| {
                rest.starts_with(sign) && rest.get(sign.len()).is_some_and(|b| is_letter(*b))
            });
            match next {
                Some((sign, lines)) if length >= Self::LINE => {
                    run.end += sign.len();
                    run.lines += lines;
                }
                _ => break,
            }
        }
        run.end += bytes[run.end..].iter().take(2).take_while(|b| **b == b'=').count();
        run
    }

    /// Long enough, and of every kind of sign: a gene or a row of zeros isn't a picture.
    fn is_embedded(&self, bytes: &[u8]) -> bool {
        let has = |kind: fn(&u8) -> bool| bytes.iter().any(kind);
        self.letters >= EMBEDDED
            && has(u8::is_ascii_uppercase)
            && has(u8::is_ascii_lowercase)
            && has(u8::is_ascii_digit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, content: &[u8]) -> Result<String, String> {
        to_text(kind_of(name).unwrap(), content.to_vec()).map(|text| String::from_utf8(text).unwrap())
    }

    /// The smallest PDF with these lines, one page each. PDFKit finds its way without a table of contents
    fn pdf(pages: &[&str]) -> Vec<u8> {
        let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 10 + 2 * i)).collect();
        let mut out = format!(
            "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[{}]/Count {}>>endobj\n3 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>endobj\n",
            kids.join(" "),
            pages.len()
        );
        for (i, line) in pages.iter().enumerate() {
            let draw = format!("BT /F1 12 Tf 50 700 Td ({line}) Tj ET");
            out += &format!(
                "{} 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>endobj\n{} 0 obj<</Length {}>>stream\n{draw}\nendstream endobj\n",
                10 + 2 * i,
                11 + 2 * i,
                11 + 2 * i,
                draw.len()
            );
        }
        (out + "trailer<</Root 1 0 R>>\n%%EOF\n").into_bytes()
    }

    #[test]
    fn a_pdf_is_read_page_by_page() {
        assert_eq!(read("a.PDF", &pdf(&["Total: 1,200.50 \\200"])).unwrap(), "Total: 1,200.50 €");
        let pages = read("a.pdf", &pdf(&["First", "", "Third"])).unwrap();
        assert_eq!(pages, "[Page 1]\nFirst\n\n[Page 2]\n(no text on this page)\n\n[Page 3]\nThird");
        assert!(read("a.pdf", &pdf(&["", ""])).unwrap_err().contains("scan"));
        assert!(read("a.pdf", b"no pdf at all").unwrap_err().contains("damaged"));
    }

    #[test]
    fn word_files_are_read() {
        let convert = |format: &str| {
            let html = "<meta charset=utf-8><p>Vertrag über 1.200 €</p><p>Zweite Zeile</p>";
            let made = Command::new("/usr/bin/textutil")
                .args(["-stdin", "-stdout", "-format", "html", "-convert", format])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .and_then(|mut child| {
                    child.stdin.take().unwrap().write_all(html.as_bytes())?;
                    child.wait_with_output()
                });
            made.unwrap().stdout
        };
        for format in ["docx", "doc", "rtf", "odt"] {
            let text = read(&format!("a.{format}"), &convert(format)).unwrap();
            assert!(text.contains("Vertrag über 1.200 €\n") && text.contains("Zweite Zeile"), "{format}: {text}");
        }
        for format in ["docx", "rtf"] {
            assert!(read("old.doc", &convert(format)).unwrap().contains("1.200 €"), "{format} named .doc");
        }
        assert!(read("a.docx", b"PK\x03\x04 damaged").is_err());
    }

    #[test]
    fn excel_files_are_read_as_tables() {
        let table = include_bytes!("../tests/fixtures/table.xlsx");
        let text = read("table.xlsx", table).unwrap();
        let rows: Vec<&str> = text.lines().collect();
        assert_eq!(rows[..5], [
            "[Sheet Kosten 2026]",
            "Posten\tDatum\tBetrag €",
            "Miete\t2026-03-01\t1200.5",
            "Strom und Gas\t2026-03-02 14:30:00\t0.3",
            "\tSumme\tTRUE",
        ]);
        // A value in the last cell a sheet can have, and a sheet without any
        assert!(rows[5].ends_with("far away") && rows[5].len() < 200, "{:?}", rows[5]);
        assert_eq!(rows[6..], ["", "[Sheet Zeiten]", "07:05:00\t30:05:00"]);
        for damaged in [&table[..], &table[..3000], &table[100..], b"PK"].into_iter().skip(1) {
            assert!(read("a.xlsx", damaged).is_err());
        }
        assert!(read("a.xls", table).is_err());
    }

    #[test]
    fn a_program_that_ends_early_or_says_much_is_no_problem() {
        assert_eq!(run("/usr/bin/true", &[], vec![b'x'; 5_000_000]).unwrap(), "");
        assert_eq!(run("/bin/cat", &[], vec![b'x'; 5_000_000]).unwrap().len(), 5_000_000);
        assert!(run("/nonexistent", &[], Vec::new()).is_err());
    }

    /// Letters as Base64 has them, always the same
    fn letters(count: usize) -> String {
        let signs = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        (0..count).map(|i| signs[(i * i / 7 + i * 31) % 64] as char).collect()
    }

    #[test]
    fn pictures_written_as_letters_are_left_out() {
        let note = "[150 KB of embedded data left out]";
        let picture = letters(200_000);
        let notebook = format!("{{\n \"image/png\": \"{picture}==\\n\",\n \"source\": \"plot(x)\"\n}}");
        assert_eq!(
            without_pictures(&notebook),
            format!("{{\n \"image/png\": \"{note}\\n\",\n \"source\": \"plot(x)\"\n}}")
        );
        let page = format!("<p>Über</p><img src=\"data:image/png;base64,{picture}\"><p>Ende</p>");
        assert_eq!(without_pictures(&page), format!("<p>Über</p><img src=\"data:image/png;base64,{note}\"><p>Ende</p>"));

        // Broken into lines, in an e-mail and inside a notebook's text. The lines after it keep their numbers
        let wrapped = |sign: &str| {
            let lines: Vec<&str> = picture.as_bytes().chunks(76).map(|l| std::str::from_utf8(l).unwrap()).collect();
            lines.join(sign)
        };
        for sign in ["\n", "\r\n"] {
            let mail = format!("Subject: Rechnung\n\n{}\n\n--end", wrapped(sign));
            let short = without_pictures(&mail);
            assert_eq!(short.lines().count(), mail.lines().count());
            assert!(short.starts_with(&format!("Subject: Rechnung\n\n{note}\n")) && short.ends_with("\n\n--end"));
        }
        assert_eq!(without_pictures(&format!("\"{}\"", wrapped("\\n"))), format!("\"{note}\""));

        // What someone may ask about stays: a key, a gene, a long path, words
        let key = letters(1_600);
        let gene = "GATTACA".repeat(1_000);
        let zeros = "0".repeat(9_000);
        let prose = "One line of a book without anything special in it\n".repeat(500);
        for text in [key, gene, zeros, prose, "a/b1/C".repeat(3) + ".txt"] {
            assert!(matches!(without_pictures(&text), Cow::Borrowed(_)), "{}", &text[..20]);
        }
    }

    #[test]
    fn a_word_table_comes_in_as_rows() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        let cell = |text: &str| format!("<w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>");
        let row = [cell("Backup"), cell(""), cell("800")].concat();
        write!(zip, "<w:document xmlns:w=\"w\"><w:tbl><w:tr>{row}</w:tr></w:tbl></w:document>").unwrap();
        let file = zip.finish().unwrap().into_inner();
        for name in ["a.docx", "a.doc"] {
            assert_eq!(read(name, &file).unwrap(), "Backup\t\t800\n", "{name}");
        }
    }

    #[test]
    fn a_form_is_read_with_what_was_filled_in() {
        let field = |more: &str| format!("<</Type/Annot/Rect[90 90 99 99]/P 10 0 R{more}>>");
        let on = "/Subtype/Widget/FT/Btn/AS/Yes/V/Yes/AP<</N<</Yes 11 0 R>>>>/T";
        let off = "/Subtype/Widget/FT/Btn/AS/Off/V/Off/AP<</N<</Yes 11 0 R>>>>/T";
        let fields = [
            field("/Subtype/Widget/FT/Tx/T(income)/V(48,200 EUR)"),
            field("/Subtype/Widget/FT/Tx/T(phone)"),
            field(&format!("{on}(married)")),
            field(&format!("{off}(retired)")),
            field("/Subtype/Text/Contents(Not proven)"),
            field("/Subtype/Link/Contents(x)"),
        ];
        let form = String::from_utf8(pdf(&["Income:"])).unwrap();
        let form = form.replace("/MediaBox", &format!("/Annots[{}]/MediaBox", fields.concat()));
        let text = read("form.pdf", form.as_bytes()).unwrap();
        assert_eq!(text, "Income:\n[Filled in] income: 48,200 EUR\n[Ticked] married\n[Comment] Not proven");
    }

    /// As Python writes it: a formula, and nothing about what comes out of it.
    #[test]
    fn a_formula_without_a_result_is_shown() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        for (name, xml) in [
            ("_rels/.rels", format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
            ("xl/_rels/workbook.xml.rels", format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"r1\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>")),
            ("xl/workbook.xml", format!("<workbook xmlns=\"{main}\" xmlns:r=\"{rel}\"><sheets><sheet name=\"A\" sheetId=\"1\" r:id=\"r1\"/></sheets></workbook>")),
            ("xl/worksheets/sheet1.xml", format!("<worksheet xmlns=\"{main}\"><sheetData><row r=\"1\"><c r=\"A1\"><f>SUM(B1:B9)</f><v></v></c><c r=\"B1\"><f>1+1</f><v>2</v></c><c r=\"C1\" t=\"str\"><f>IF(B1&gt;3,\"x\",\"\")</f><v></v></c><c r=\"D1\"><v>7</v></c></row></sheetData></worksheet>")),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        // C1 has a result: nothing
        assert_eq!(read("a.xlsx", &zip.finish().unwrap().into_inner()).unwrap(), "[Sheet A]\n=SUM(B1:B9)\t2\t\t7");
    }

    /// Many cells that all show the same long text, in a file of a few KB.
    #[test]
    fn a_small_file_can_not_become_an_endless_one() {
        let book = |text: usize, rows: usize| {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let ns = "http://schemas.openxmlformats.org";
            let link = |id: u32, kind: &str, to: &str| format!("<Relationship Id=\"r{id}\" Type=\"{ns}/officeDocument/2006/relationships/{kind}\" Target=\"{to}\"/>");
            let links = |all: String| format!("<Relationships xmlns=\"{ns}/package/2006/relationships\">{all}</Relationships>");
            let main = format!("xmlns=\"{ns}/spreadsheetml/2006/main\"");
            let cells: String = (1..=rows).map(|row| format!("<row r=\"{row}\"><c r=\"A{row}\" t=\"s\"><v>0</v></c></row>")).collect();
            for (name, xml) in [
                ("_rels/.rels", links(link(1, "officeDocument", "xl/workbook.xml"))),
                ("xl/workbook.xml", format!("<workbook {main} xmlns:r=\"{ns}/officeDocument/2006/relationships\"><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"r1\"/></sheets></workbook>")),
                ("xl/_rels/workbook.xml.rels", links(link(1, "worksheet", "worksheets/sheet1.xml") + &link(2, "sharedStrings", "sharedStrings.xml"))),
                ("xl/worksheets/sheet1.xml", format!("<worksheet {main}><sheetData>{cells}</sheetData></worksheet>")),
                ("xl/sharedStrings.xml", format!("<sst {main}><si><t>{}</t></si></sst>", "y".repeat(text))),
            ] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(xml.as_bytes()).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        assert_eq!(read("a.xlsx", &book(3, 2)).unwrap(), "[Sheet S]\nyyy\nyyy");
        let small = book(1_000, 400);
        assert!(small.len() < 50_000 && sheets(small.clone(), 500_000).unwrap().is_some());
        assert_eq!(sheets(small, 300_000).unwrap(), None);
        // One text that is too long by itself, which the package would read whole
        let fits = |text: usize| shared_texts_fit(&book(text, 1), 50_000);
        assert!(fits(1_000) && !fits(60_000));
    }

    /// Tables that somebody formatted, and texts shown by the code.
    #[test]
    fn a_result_without_plain_text_is_read_from_its_page() {
        let shown = |data: Value| {
            let book = serde_json::json!({"cells": [{"cell_type": "code", "source": "x", "outputs": [{"output_type": "display_data", "data": data}]}]});
            let text = read("a.ipynb", book.to_string().as_bytes()).unwrap();
            text.strip_prefix("[Cell 1, code]\nx\n\n[Result]\n").unwrap().to_string()
        };
        let page = "<style>#T td {color: red}</style>\n<table>\n <tr><th>Item</th>\n  <th>Net</th></tr>\n <tr><td>Rent &amp; heat</td> <td></td> <td class=\"x\">1,200 &lt; 2</td></tr>\n</table>";
        assert_eq!(shown(serde_json::json!({"text/plain": "<pandas.Styler at 0x1>", "text/html": page})), "Item\tNet\nRent & heat\t\t1,200 < 2");
        assert_eq!(shown(serde_json::json!({"text/plain": ["<Markdown object>"], "text/markdown": ["**Total: 5**"], "text/html": "<b>no</b>"})), "**Total: 5**");
        assert_eq!(shown(serde_json::json!({"text/plain": "a\n1", "text/html": page})), "a\n1");
    }

    #[test]
    fn a_notebook_is_its_cells_and_results() {
        let book = serde_json::json!({"cells": [
            {"cell_type": "markdown", "source": ["# Prices\n", "of 2026"]},
            {"cell_type": "code", "source": "df", "outputs": [
                {"output_type": "stream", "text": ["read\n"]},
                {"output_type": "execute_result", "data": {"text/html": ["<table>twice</table>"], "text/plain": ["   a\n", "0  1"]}},
                {"output_type": "display_data", "data": {"image/png": "iVBOR", "text/plain": "<Figure>"}},
                {"output_type": "error", "traceback": ["KeyError", "'b'"]},
            ]},
        ]});
        assert_eq!(
            read("a.ipynb", book.to_string().as_bytes()).unwrap(),
            "[Cell 1, markdown]\n# Prices\nof 2026\n\n[Cell 2, code]\ndf\n\n[Result]\nread\n\n[Result]\n   a\n0  1\n\n\
             [Result (with a picture that was left out)]\n<Figure>\n\n[Result]\nKeyError\n'b'"
        );
        assert_eq!(read("a.ipynb", b"{\"no\": \"cells\"}").unwrap(), "{\"no\": \"cells\"}");
    }
}
