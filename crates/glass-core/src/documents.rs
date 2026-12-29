//! The text of files that aren't text: PDF, Word and Excel, and the parts of notebooks, web pages
//! and e-mails that a model can read.
//!
//! PDF and Word go through macOS's own readers, as programs of their own: a damaged file can end
//! or stall them, but not GLASSROOM. They get the content, never a path, and write no files.
use calamine::{Data, DataRef, ExcelDateTime, Reader, Xls, Xlsx};
use std::borrow::Cow;
use std::io::{Cursor, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Of the file itself. Its text is far smaller and has a limit of its own.
pub const MAX_BYTES: usize = 50_000_000;
/// A book of 1,000 pages takes a few seconds.
const PATIENCE: Duration = Duration::from_secs(60);
/// Shorter runs of letters and digits can be a key or a checksum that someone asks about.
const EMBEDDED: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Pdf,
    /// With the name `textutil` has for it
    Word(&'static str),
    Excel,
    OldExcel,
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
        "ipynb" | "html" | "htm" | "eml" | "svg" => Kind::WithPictures,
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
            let options = ["-stdin", "-stdout", "-noload", "-convert", "txt", "-encoding", "UTF-8", "-format", format];
            let text = run("/usr/bin/textutil", &options, content)?;
            if text.trim().is_empty() {
                return Err(unreadable().replace("read. It", "read, or has no text. It"));
            }
            text.replace('\u{fffc}', "")
        }
        Kind::Excel | Kind::OldExcel => {
            // The reader is a package from outside, and a damaged file must not end a job with it
            let read = catch_unwind(AssertUnwindSafe(|| match kind {
                Kind::Excel => sheets(content).ok(),
                _ => old_sheets(content).ok(),
            }));
            let text = read.ok().flatten().ok_or_else(unreadable)?;
            if text.is_empty() {
                return Err("has no filled cells".to_string());
            }
            text
        }
        Kind::WithPictures => match String::from_utf8(content) {
            Ok(text) => match without_pictures(&text) {
                Cow::Borrowed(_) => text,
                Cow::Owned(short) => short,
            },
            // Whoever reads it as text says what is wrong with it
            Err(other) => return Ok(other.into_bytes()),
        },
    };
    Ok(text.into_bytes())
}

/// Reads the PDF from standard input. The first line of the answer says how it went. With several
/// pages each begins with its number, so that an answer can name the page.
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
    const text = (ObjC.unwrap(pdf.pageAtIndex(i).string) || "").trim();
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

/// One block per sheet, one line per row, tabs between the cells. Cell by cell: a sheet with one
/// value far below the others would otherwise take memory for all the empty ones.
fn sheets(content: Vec<u8>) -> Result<String, calamine::XlsxError> {
    let mut book = Xlsx::new(Cursor::new(content))?;
    let mut text = String::new();
    for name in book.sheet_names() {
        let mut table = Table::default();
        // A sheet that only holds a chart has no cells
        let Ok(mut cells) = book.worksheet_cells_reader(&name) else { continue };
        while let Some(cell) = cells.next_cell()? {
            let value = match cell.get_value() {
                DataRef::SharedString(text) => clean(text),
                other => shown(&other.clone().into()),
            };
            table.add(cell.get_position(), &value);
        }
        table.finish(&name, &mut text);
    }
    Ok(text)
}

fn old_sheets(content: Vec<u8>) -> Result<String, calamine::XlsError> {
    let mut book = Xls::new(Cursor::new(content))?;
    let mut text = String::new();
    for (name, range) in book.worksheets() {
        let mut table = Table::default();
        for (row, column, value) in range.used_cells() {
            table.add((row as u32, column as u32), &shown(value));
        }
        table.finish(&name, &mut text);
    }
    Ok(text)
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
}
