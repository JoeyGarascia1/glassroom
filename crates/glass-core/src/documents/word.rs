//! The text of a Word file (.docx) with what macOS's own reader drops: clause numbers, tables as
//! rows, comments, footnotes, page headers and what was struck out.
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use super::MAX_TEXT;

type Zip = zip::ZipArchive<Cursor<Vec<u8>>>;

/// Of one part, unpacked. A small file can hold an endless one.
const MAX_PART: u64 = 200_000_000;
const LEVELS: usize = 9;

/// None if it isn't one, or is built in a way this doesn't know.
pub fn text(content: Vec<u8>) -> Option<String> {
    let mut zip = Zip::new(Cursor::new(content)).ok()?;
    let mut lists = Lists::read(&mut zip)?;
    let mut notes = Notes::new();
    for part in ["comments", "footnotes", "endnotes"] {
        if let Some(xml) = unpack(&mut zip, &format!("word/{part}.xml")) {
            Page::read(&xml, &mut Lists::default(), &mut notes)?;
        }
    }
    let main = unpack(&mut zip, "word/document.xml")?;
    let body = Page::read(&main, &mut lists, &mut notes)?;

    // A document has up to three of each, often with the same words
    let mut names: Vec<String> = zip.file_names().flatten().map(|name| name.to_string()).collect();
    names.sort();
    let mut around = Vec::new();
    for (begin, called) in [("word/header", "Page header"), ("word/footer", "Page footer")] {
        for name in names.iter().filter(|name| name.starts_with(begin) && name.ends_with(".xml")) {
            let xml = unpack(&mut zip, name)?;
            let words = one_line(&Page::read(&xml, &mut Lists::default(), &mut notes)?);
            let line = format!("[{called}: {words}]\n");
            if words.contains(char::is_alphabetic) && !around.contains(&line) {
                around.push(line);
            }
        }
    }
    Some(around.concat() + &body)
}

fn unpack(zip: &mut Zip, name: &str) -> Option<String> {
    let mut text = String::new();
    zip.by_name(name).ok()?.take(MAX_PART).read_to_string(&mut text).ok()?;
    Some(text)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn attr(tag: &BytesStart, name: &str) -> Option<String> {
    let found = tag.attributes().flatten().find(|a| a.key.local_name().as_ref() == name)?;
    Some(quick_xml::escape::unescape(&found.value).ok()?.into_owned())
}

fn number(tag: &BytesStart, name: &str) -> Option<usize> {
    attr(tag, name)?.parse().ok()
}

/// Calls `see` for every tag that opens. None if the text isn't sound.
fn each_tag(xml: &str, mut see: impl FnMut(&str, &BytesStart)) -> Option<()> {
    let mut xml = Reader::from_str(xml);
    loop {
        match xml.read_event().ok()? {
            Event::Start(tag) | Event::Empty(tag) => see(tag.local_name().as_ref(), &tag),
            Event::Eof => return Some(()),
            _ => {}
        }
    }
}

/// How one level of a list is numbered.
#[derive(Clone)]
struct Level {
    kind: String,
    /// "%1.%2" for "2.1"
    shape: String,
    start: usize,
    /// Contracts have "1.1" below "Article I"
    is_legal: bool,
}

impl Default for Level {
    fn default() -> Self {
        Self { kind: String::new(), shape: String::new(), start: 1, is_legal: false }
    }
}

#[derive(Default)]
struct Style {
    list: Option<String>,
    level: Option<usize>,
    based_on: Option<String>,
}

/// Word saves how a list is numbered, never the number itself.
#[derive(Default)]
struct Lists {
    /// The kind of list that each list of the document is
    kinds: HashMap<String, String>,
    levels: HashMap<(String, usize), Level>,
    /// Lists that begin anew on a level, although their kind has been counted before
    anew: HashMap<String, Vec<(usize, usize)>>,
    styles: HashMap<String, Style>,
    counts: HashMap<String, [Option<usize>; LEVELS]>,
}

impl Lists {
    fn read(zip: &mut Zip) -> Option<Self> {
        let mut all = Self::default();
        let (mut kind, mut list, mut level) = (String::new(), String::new(), 0);
        let xml = unpack(zip, "word/numbering.xml").unwrap_or_default();
        each_tag(&xml, |name, tag| {
            let value = || attr(tag, "val").unwrap_or_default();
            let mut set = |change: &dyn Fn(&mut Level)| {
                change(all.levels.entry((kind.clone(), level)).or_default());
            };
            match name {
                "abstractNum" => {
                    kind = attr(tag, "abstractNumId").unwrap_or_default();
                    list.clear();
                }
                "num" => list = attr(tag, "numId").unwrap_or_default(),
                "lvl" | "lvlOverride" => level = number(tag, "ilvl").unwrap_or(0),
                "abstractNumId" => drop(all.kinds.insert(list.clone(), value())),
                "startOverride" => {
                    let from = number(tag, "val").unwrap_or(1);
                    all.anew.entry(list.clone()).or_default().push((level, from));
                }
                // Inside "num" they change one list only, which is rare
                _ if !list.is_empty() => {}
                "start" => set(&|l| l.start = value().parse().unwrap_or(1)),
                "numFmt" => set(&|l| l.kind = value()),
                "isLgl" => set(&|l| l.is_legal = !matches!(value().as_str(), "0" | "false" | "off")),
                "lvlText" => set(&|l| l.shape = value()),
                _ => {}
            }
        })?;
        let xml = unpack(zip, "word/styles.xml").unwrap_or_default();
        let mut style = String::new();
        each_tag(&xml, |name, tag| {
            if name == "style" {
                style = attr(tag, "styleId").unwrap_or_default();
            }
            let known = all.styles.entry(style.clone()).or_default();
            match name {
                "numId" => known.list = attr(tag, "val"),
                "ilvl" => known.level = number(tag, "val"),
                "basedOn" => known.based_on = attr(tag, "val"),
                _ => {}
            }
        })?;
        Some(all)
    }

    /// The list and level that a paragraph gets from its style.
    fn of_style(&self, name: &str) -> (Option<String>, Option<usize>) {
        let (mut list, mut level, mut next) = (None, None, Some(name));
        // A damaged file could base two styles on each other
        for _ in 0..20 {
            let Some(style) = next.and_then(|name| self.styles.get(name)) else { break };
            list = list.or_else(|| style.list.clone());
            level = level.or(style.level);
            next = style.based_on.as_deref();
        }
        (list, level)
    }

    /// What stands before the next paragraph on this level, such as "2.1. ".
    fn next(&mut self, list: &str, level: usize) -> String {
        let Some(kind) = self.kinds.get(list) else { return String::new() };
        let known = |level: usize| self.levels.get(&(kind.clone(), level)).cloned().unwrap_or_default();
        let own = known(level);
        if level >= LEVELS || own.kind == "none" {
            return String::new();
        }
        let counts = self.counts.entry(kind.clone()).or_default();
        for (level, from) in self.anew.remove(list).unwrap_or_default() {
            if let Some(count) = counts.get_mut(level) {
                *count = from.checked_sub(1);
            }
        }
        counts[level] = Some(counts[level].map_or(own.start, |n| n + 1));
        counts[level + 1..].fill(None);
        if own.kind == "bullet" {
            return "- ".to_string();
        }
        let mut text = own.shape;
        for (at, count) in counts.iter().enumerate().take(level + 1) {
            let one = known(at);
            text = text.replace(&format!("%{}", at + 1), &written(count.unwrap_or(one.start), if own.is_legal { "decimal" } else { &one.kind }));
        }
        if text.is_empty() { text } else { text + " " }
    }
}

fn written(n: usize, kind: &str) -> String {
    let letter = |first: u8| {
        // After z comes aa, then bb
        let at = n.saturating_sub(1);
        char::from(first + (at % 26) as u8).to_string().repeat((at / 26 + 1).min(5))
    };
    match kind {
        "lowerLetter" => letter(b'a'),
        "upperLetter" => letter(b'A'),
        "lowerRoman" => roman(n).to_lowercase(),
        "upperRoman" => roman(n),
        "decimalZero" => format!("{n:02}"),
        _ => n.to_string(),
    }
}

fn roman(n: usize) -> String {
    const SIGNS: [(usize, &str); 13] = [
        (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"),
        (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I"),
    ];
    let (mut left, mut text) = (n.min(10_000), String::new());
    for (value, sign) in SIGNS {
        text.push_str(&sign.repeat(left / value));
        left %= value;
    }
    text
}

/// Comments and notes by what refers to them and their number.
type Notes = HashMap<(&'static str, String), String>;

const NOTES: [&str; 3] = ["comment", "footnote", "endnote"];

/// What this doesn't read: the same text box again, for old programs, and how a paragraph looked
/// before somebody changed its style.
fn is_skipped(name: &str) -> bool {
    name == "Fallback" || name.ends_with("PrChange")
}

/// A paragraph that isn't finished. A text box has its own inside another one.
#[derive(Default)]
struct Paragraph {
    text: String,
    list: Option<String>,
    level: Option<usize>,
    /// The last thing somebody added or deleted, and where the text about it ends
    change: Option<(&'static str, usize)>,
}

impl Paragraph {
    fn change_begins(&mut self, kind: &'static str) {
        // Word splits a change wherever the letters change their look
        if self.change == Some((kind, self.text.len())) {
            self.text.pop();
        } else {
            self.text.push_str(&format!("[{kind}: "));
        }
    }

    fn change_ends(&mut self, kind: &'static str) {
        let nothing = format!("[{kind}: ");
        if self.text.ends_with(&nothing) {
            self.text.truncate(self.text.len() - nothing.len());
        } else {
            self.text.push(']');
            self.change = Some((kind, self.text.len()));
        }
    }
}

fn change(name: &str) -> Option<&'static str> {
    match name {
        "del" | "moveFrom" => Some("deleted"),
        "ins" | "moveTo" => Some("inserted"),
        _ => None,
    }
}

#[derive(Default)]
struct Page {
    out: String,
    /// How much was written in all
    length: usize,
    open: Vec<Paragraph>,
    /// How many cells of tables we are in
    cells: usize,
    /// Columns that the cell takes beyond its first
    wide: usize,
}

impl Page {
    /// The text of one part of the file. What it says about comments and notes goes to `notes`.
    fn read(xml: &str, lists: &mut Lists, notes: &mut Notes) -> Option<String> {
        let mut xml = Reader::from_str(xml);
        let mut page = Self::default();
        let (mut in_text, mut skipped) = (false, 0_usize);
        let mut note = None;
        loop {
            // The same long note a million times
            if page.length > MAX_TEXT {
                return None;
            }
            let event = xml.read_event().ok()?;
            let stays_open = matches!(event, Event::Start(_));
            match event {
                Event::Start(tag) | Event::Empty(tag) => match tag.local_name().as_ref() {
                    name if is_skipped(name) => skipped += usize::from(stays_open),
                    _ if skipped > 0 => {}
                    "t" | "delText" => in_text = stays_open,
                    name => {
                        if stays_open && let Some(kind) = NOTES.iter().find(|kind| **kind == name) {
                            let by = attr(&tag, "author").filter(|by| !by.is_empty());
                            note = Some(((*kind, attr(&tag, "id")?), by));
                            page = Self::default();
                        }
                        page.opens(name, &tag, stays_open, lists, notes);
                    }
                },
                Event::End(tag) => match tag.local_name().as_ref() {
                    name if is_skipped(name) => skipped = skipped.saturating_sub(1),
                    _ if skipped > 0 => {}
                    "t" | "delText" => in_text = false,
                    name if NOTES.contains(&name) => {
                        if let Some((key, by)) = note.take() {
                            let by = by.map(|by| format!(" by {by}")).unwrap_or_default();
                            notes.insert(key, format!("{by}: {}", one_line(&page.out)));
                        }
                    }
                    name => page.closes(name, lists),
                },
                Event::Text(text) if in_text && skipped == 0 => page.write(&text),
                Event::GeneralRef(sign) if in_text && skipped == 0 => {
                    page.write(&quick_xml::escape::unescape(&format!("&{};", &*sign)).ok()?);
                }
                Event::Eof => return Some(page.out),
                _ => {}
            }
        }
    }

    fn write(&mut self, text: &str) {
        if let Some(paragraph) = self.open.last_mut() {
            paragraph.text.push_str(text);
            self.length += text.len();
        }
    }

    fn opens(&mut self, name: &str, tag: &BytesStart, stays_open: bool, lists: &Lists, notes: &Notes) {
        let in_cell = self.cells > 0;
        if let Some(kind) = change(name) {
            // Without a text in it, it only says that the paragraph itself was added or deleted
            if stays_open && let Some(paragraph) = self.open.last_mut() {
                paragraph.change_begins(kind);
            }
            return;
        }
        match name {
            "p" if stays_open => self.open.push(Paragraph::default()),
            "tc" if stays_open => self.cells += 1,
            "gridSpan" => self.wide = number(tag, "val").unwrap_or(1).clamp(1, 60) - 1,
            // Where the tabs of a paragraph are, not one of them
            "tab" if attr(tag, "pos").is_some() => {}
            // In a cell they would look like the next one or the next row
            "tab" | "br" | "cr" if in_cell => self.write(" "),
            "br" | "cr" => self.write("\n"),
            "tab" => self.write("\t"),
            "noBreakHyphen" => self.write("-"),
            "pStyle" | "numId" | "ilvl" => {
                let Some(paragraph) = self.open.last_mut() else { return };
                match name {
                    "pStyle" => {
                        (paragraph.list, paragraph.level) = lists.of_style(&attr(tag, "val").unwrap_or_default());
                    }
                    "numId" => paragraph.list = attr(tag, "val"),
                    _ => paragraph.level = number(tag, "val"),
                }
            }
            _ => {
                let kind = name.strip_suffix("Reference").and_then(|name| NOTES.iter().find(|kind| **kind == name));
                let Some(kind) = kind else { return };
                if let Some(said) = attr(tag, "id").and_then(|id| notes.get(&(*kind, id))) {
                    self.write(&format!("[{kind}{said}]"));
                }
            }
        }
    }

    fn closes(&mut self, name: &str, lists: &mut Lists) {
        if let (Some(kind), Some(paragraph)) = (change(name), self.open.last_mut()) {
            return paragraph.change_ends(kind);
        }
        match name {
            "p" => {
                let Some(paragraph) = self.open.pop() else { return };
                // List 0 takes a paragraph out of the list of its style, and is of no kind
                let mark = paragraph.list.map(|list| lists.next(&list, paragraph.level.unwrap_or(0))).unwrap_or_default();
                let text = paragraph.text.trim_end();
                // A line with nothing but its number counts, and tables have whole columns of them
                if !text.is_empty() || mark != "- " {
                    self.out.push_str(if text.is_empty() { mark.trim_end() } else { &mark });
                }
                self.out.push_str(text);
                self.out.push(if self.cells > 0 { ' ' } else { '\n' });
            }
            "tc" => {
                self.cells = self.cells.saturating_sub(1);
                self.trim_end(&[' ']);
                // A table in a cell stays in the line of that cell
                let gap = if self.cells > 0 { " " } else { "\t" };
                self.out.push_str(&gap.repeat(1 + std::mem::take(&mut self.wide)));
            }
            "tr" => {
                self.trim_end(&['\t', ' ']);
                self.out.push_str(if self.cells > 0 { "; " } else { "\n" });
            }
            _ => {}
        }
    }

    fn trim_end(&mut self, signs: &[char]) {
        self.out.truncate(self.out.trim_end_matches(signs).len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A Word file of these parts. "<w:" and the head of each part are added.
    fn word(parts: &[(&str, &str)]) -> Option<String> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            zip.start_file(format!("word/{name}.xml"), zip::write::SimpleFileOptions::default()).unwrap();
            write!(zip, "<?xml version=\"1.0\"?><w:all xmlns:w=\"w\">{xml}</w:all>").unwrap();
        }
        text(zip.finish().unwrap().into_inner())
    }

    fn p(settings: &str, text: &str) -> String {
        format!("<w:p><w:pPr>{settings}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    fn item(list: u32, level: u32, text: &str) -> String {
        p(&format!("<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{list}\"/></w:numPr>"), text)
    }

    /// Word saves how to number and not the numbers, so "clause 2.1" is nowhere in the file.
    #[test]
    fn clauses_have_their_numbers() {
        let level = |at: u32, kind: &str, shape: &str| {
            format!("<w:lvl w:ilvl=\"{at}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{kind}\"/><w:lvlText w:val=\"{shape}\"/></w:lvl>")
        };
        let numbering = format!(
            "<w:abstractNum w:abstractNumId=\"7\">{}{}{}</w:abstractNum><w:abstractNum w:abstractNumId=\"8\">{}</w:abstractNum>\
             <w:num w:numId=\"1\"><w:abstractNumId w:val=\"7\"/></w:num><w:num w:numId=\"2\"><w:abstractNumId w:val=\"8\"/></w:num>\
             <w:num w:numId=\"3\"><w:abstractNumId w:val=\"7\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"1\"/></w:lvlOverride></w:num>\
             <w:num w:numId=\"4\"><w:abstractNumId w:val=\"7\"/></w:num>",
            level(0, "decimal", "%1."), level(1, "decimal", "%1.%2."), level(2, "lowerLetter", "(%3)"), level(0, "bullet", "x")
        );
        let styles = "<w:style w:styleId=\"H1\"><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr></w:style>\
                      <w:style w:styleId=\"H2\"><w:basedOn w:val=\"H1\"/><w:pPr><w:numPr><w:ilvl w:val=\"1\"/></w:numPr></w:pPr></w:style>";
        let body = [
            p("<w:pStyle w:val=\"H1\"/>", "Rent"),
            p("<w:pStyle w:val=\"H1\"/>", "Notice"),
            p("<w:pStyle w:val=\"H2\"/>", "By letter"),
            p("<w:pStyle w:val=\"H2\"/>", "By mail"),
            item(1, 2, "signed"),
            item(1, 2, "dated"),
            item(1, 0, "End"),
            item(1, 1, "Keys"),
            item(2, 0, "a point"),
            p("<w:pStyle w:val=\"H1\"/><w:numPr><w:numId w:val=\"0\"/></w:numPr>", "No number"),
            item(3, 0, "Anew"),
            item(4, 0, "And on"),
            // What it was before somebody changed its style
            p("<w:pPrChange><w:pPr><w:pStyle w:val=\"H1\"/></w:pPr></w:pPrChange>", "Plain"),
        ];
        let read = word(&[("numbering", &numbering), ("styles", styles), ("document", &body.concat())]).unwrap();
        assert_eq!(read, "1. Rent\n2. Notice\n2.1. By letter\n2.2. By mail\n(a) signed\n(b) dated\n3. End\n3.1. Keys\n- a point\nNo number\n1. Anew\n2. And on\nPlain\n");
        // "Article I" and "1.1", with an empty clause in between, and a table whose first column counts
        let legal = level(1, "decimal", "%1.%2").replace("<w:lvlText", "<w:isLgl/><w:lvlText");
        let numbering = format!(
            "<w:abstractNum w:abstractNumId=\"7\">{}{legal}</w:abstractNum><w:abstractNum w:abstractNumId=\"8\">{}</w:abstractNum>\
             <w:num w:numId=\"1\"><w:abstractNumId w:val=\"7\"/></w:num><w:num w:numId=\"2\"><w:abstractNumId w:val=\"8\"/></w:num>",
            level(0, "upperRoman", "Article %1"), level(0, "decimal", "%1.")
        );
        let row = |text: &str| format!("<w:tr><w:tc>{}</w:tc><w:tc>{}</w:tc></w:tr>", item(2, 0, ""), p("", text));
        let body = [item(1, 0, "Terms"), item(1, 1, "Rent"), item(1, 1, ""), item(1, 1, "Notice"), format!("<w:tbl>{}{}</w:tbl>", row("Keys"), row("Lamp"))];
        assert_eq!(
            word(&[("numbering", &numbering), ("document", &body.concat())]).unwrap(),
            "Article I Terms\n1.1 Rent\n1.2\n1.3 Notice\n1.\tKeys\n2.\tLamp\n"
        );
        assert_eq!((written(28, "lowerLetter"), written(1994, "upperRoman"), written(4, "decimalZero")), ("bb".into(), "MCMXCIV".into(), "04".into()));
    }

    /// An empty cell in between must not move a price below another heading.
    #[test]
    fn tables_are_rows() {
        let row = |cells: &[&str]| {
            let cells: Vec<String> = cells.iter().map(|text| format!("<w:tc>{}</w:tc>", p("", text))).collect();
            format!("<w:tr>{}</w:tr>", cells.concat())
        };
        let wide = format!("<w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr>{}</w:tc><w:tc>{}</w:tc></w:tr>", p("", "Total"), p("", "2,000"));
        let two_lines = format!("<w:tr><w:tc>{}{}<w:tbl>{}</w:tbl></w:tc><w:tc>{}</w:tc></w:tr>", p("", "One"), p("", "two"), row(&["in", "side"]), p("", "x"));
        let body = format!("{}<w:tbl>{}{}{wide}{two_lines}</w:tbl>{}", p("", "Prices"), row(&["Item", "Hours", "Price"]), row(&["Backup", "", "800"]), p("", "End &amp; <w:tab/>"));
        let body = body.replace("<w:tab/></w:t>", "</w:t><w:tab/><w:t>x</w:t>");
        assert_eq!(
            word(&[("document", &body)]).unwrap(),
            "Prices\nItem\tHours\tPrice\nBackup\t\t800\nTotal\t\t2,000\nOne two in side;\tx\nEnd & \tx\n"
        );
    }

    #[test]
    fn comments_notes_and_changes_are_told() {
        let run = |inner: &str| format!("<w:r>{inner}</w:r>");
        let t = |text: &str| run(&format!("<w:t>{text}</w:t>"));
        let deleted = |text: &str| format!("<w:del>{}</w:del>", run(&format!("<w:delText>{text}</w:delText>")));
        let body = format!(
            "<w:p><w:pPr><w:tabs><w:tab w:val=\"left\" w:pos=\"720\"/></w:tabs><w:rPr><w:ins w:id=\"9\"/></w:rPr></w:pPr>{}{}{}<w:ins>{}</w:ins><w:ins>{}</w:ins>{}{}{}</w:p>",
            t("Pay "), deleted("4,"), deleted("500"), t("5,"), t("200"), t(" soon"),
            run("<w:commentReference w:id=\"3\"/>"), run("<w:footnoteReference w:id=\"2\"/>")
        );
        let comments = format!("<w:comment w:id=\"3\" w:author=\"Eva &amp; Max\">{}{}</w:comment>", p("", "Too"), p("", "late!"));
        let notes = format!("<w:footnote w:id=\"2\">{}</w:footnote>", p("", "By law."));
        // A text box stands in the file twice, and in the middle of another paragraph
        let boxed = format!("<w:p>{}<w:r><w:Choice>{}</w:Choice><w:Fallback>{}</w:Fallback></w:r>{}</w:p>", t("Around "), p("", "In the box"), p("", "In the box"), t("it"));
        let read = word(&[
            ("comments", &comments),
            ("footnotes", &notes),
            ("header1", &p("", "Draft")),
            ("header2", &p("", "Draft")),
            ("footer1", &p("", "12")),
            ("document", &format!("{body}{boxed}")),
        ]);
        assert_eq!(
            read.unwrap(),
            "[Page header: Draft]\nPay [deleted: 4,500][inserted: 5,200] soon[comment by Eva & Max: Too late!][footnote: By law.]\nIn the box\nAround it\n"
        );
    }

    /// Then macOS's own reader gets its turn.
    #[test]
    fn what_is_no_word_file_is_left_to_others() {
        assert_eq!(text(b"PK nothing".to_vec()), None);
        assert_eq!(word(&[("styles", "")]), None);
        assert_eq!(word(&[("document", "<w:p><w:r></w:p>")]), None);
        // The same long note again and again
        let note = format!("<w:footnote w:id=\"2\">{}</w:footnote>", p("", &"y".repeat(MAX_TEXT / 40)));
        let with = |times: usize| word(&[("footnotes", &note), ("document", &format!("<w:p>{}</w:p>", "<w:footnoteReference w:id=\"2\"/>".repeat(times)))]);
        assert!(with(2).is_some() && with(50).is_none());
        // Styles based on each other
        let styles = "<w:style w:styleId=\"A\"><w:basedOn w:val=\"B\"/></w:style><w:style w:styleId=\"B\"><w:basedOn w:val=\"A\"/></w:style>";
        assert_eq!(word(&[("styles", styles), ("document", &p("<w:pStyle w:val=\"A\"/>", "x"))]).unwrap(), "x\n");
    }
}
