//! Looks up the lines a model quotes in the files it was given, so an agent needn't open them to
//! check. Only the form may differ: shortened, bold, the place in front of it or behind it. A quote
//! that is merely similar is never called found. Nothing here says whether the quote supports the answer.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// What one job may cost the agent to read. The rest is only counted.
const MAX_FOUND: usize = 20;
const MAX_WRONG: usize = 10;
const MAX_SHOWN_CHARS: usize = 200;
/// Looking for the most similar line is slow, so not for every line of a long answer.
const MAX_SEARCHES: usize = 60;
const MAX_LINE_CHARS: usize = 1000;

/// A file as the model got it.
#[derive(Debug, Clone)]
pub struct Material {
    pub path: String,
    pub first_line: u32,
    pub text: String,
}

impl Material {
    /// Takes away the lines a newer copy of the file covers, so nothing counts as found that is
    /// gone from it.
    pub fn forget_lines(&mut self, from: u32, to: u32) {
        let gone = |number: u32| (from..=to).contains(&number);
        let kept = (self.first_line..).zip(self.text.lines());
        let kept: Vec<&str> = kept.map(|(number, line)| if gone(number) { "" } else { line }).collect();
        self.text = kept.join("\n");
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Quotes {
    /// File and line of each quote that is there word for word
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub in_file: Vec<String>,
    /// Quotes that are almost a line of a file, and values that have a dash for a slash or the
    /// other way round
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub differs: Vec<Differs>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_in_file: Vec<String>,
    /// More quotes than are listed here
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Differs {
    pub said: String,
    pub line: String,
    pub file_says: String,
}

pub(crate) fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

static LINE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:[Ll]ines?\s*)?\d{1,7}\s*(?:[:|)\t]|\.\s|-\s)\s*"));
static PATH_AND_LINE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^\S*[\w)]\.[A-Za-z]{1,5}:\d+(?::\d+)?:?\s*(?:\|\s*)?"));
/// A place in brackets or as `L10:`, or the start of a table row. A plain number is `LINE_NUMBER`.
static PLACE_BEFORE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^(?:\|\s*)?(?:[\[(]\s*(?:[Ll]ines?\s*|L)?\d{1,7}\s*[\])]\s*[:|]?|L\d{1,7}\s*[:|)-]|\|)\s*")
});
/// "(line 10)", "- line 10", "[build.log:10]" or the last column of a table. A number counts only
/// with a word or a file name, or in a column of its own: any other belongs to the quote.
static PLACE_BEHIND: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\s*(?:[-,|(\[]\s*(?:[Ll]ines?\s*|L|[^\s(\[]*\w\.[A-Za-z]{1,5}:)\d[\d\s,:-]*[)\]]?\s*\|?|\|\s*\d{1,7}\s*\||\|)$")
});
static BULLET: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*(?:[-*•+]|\d{1,3}[.)])\s+"));
static AROUND: LazyLock<Regex> = LazyLock::new(|| re(r#"^["'*]+|["'*]+$"#));
static LAST_SIGN: LazyLock<Regex> = LazyLock::new(|| re(r"[.,;:]$"));
static LEFT_OUT: LazyLock<Regex> = LazyLock::new(|| re(r"\s*(?:\[\s*)?(?:\.\.\.|…)(?:\s*\])?\s*"));
static PAGE: LazyLock<Regex> = LazyLock::new(|| re(r"^\[Page \d+\]$"));
static MARK: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:>\s*)+"));
static WORD: LazyLock<Regex> = LazyLock::new(|| re(r"\w{3,}"));
static VALUE: LazyLock<Regex> = LazyLock::new(|| re(r"[\w.]*[/-][\w./-]*"));

/// The dates, paths and invoice numbers in a text that went through `plain`, and where they start.
/// "12/14" and "120-150" are none: a share and a range of lines may well be different things.
fn values(text: &str) -> impl Iterator<Item = (usize, &str)> {
    VALUE.find_iter(text).filter_map(|found| {
        let edge = |c: char| matches!(c, '/' | '.' | '-' | '_');
        let value = found.as_str().trim_start_matches(edge);
        let at = found.end() - value.len();
        let value = value.trim_end_matches(edge);
        let is_value = value.len() >= 6
            && value.contains(|c: char| c.is_ascii_digit())
            && match value.matches(['/', '-']).count() {
                0 => false,
                1 => value.contains(char::is_alphabetic),
                _ => true,
            };
        is_value.then_some((at, value))
    })
}

/// Two or three letters as one sign, as many PDFs have them.
static LIGATURE: LazyLock<Regex> = LazyLock::new(|| re("[\u{fb00}-\u{fb04}]"));

/// The same text without differences of form: one kind of quotation mark, dash and space, and no
/// bold or code marks.
fn plain(text: &str) -> String {
    let text = LIGATURE.replace_all(text, |sign: &regex::Captures| match &sign[0] {
        "\u{fb00}" => "ff",
        "\u{fb01}" => "fi",
        "\u{fb02}" => "fl",
        "\u{fb03}" => "ffi",
        _ => "ffl",
    });
    let same: String = text
        .chars()
        .filter(|c| !matches!(c, '`' | '\u{200b}'))
        .map(|c| match c {
            '“' | '”' | '„' => '"',
            '‘' | '’' => '\'',
            '–' | '—' | '−' | '‑' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        })
        .collect();
    without_bold(&same).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Takes `**` away, but not from `2**10` and `f(x)**n`: there it is part of the code.
fn without_bold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split("**").peekable();
    while let Some(part) = parts.next() {
        out.push_str(part);
        let Some(next) = parts.peek() else { break };
        let before = out.chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == ')');
        let after = next.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '(');
        if before && after {
            out.push_str("**");
        }
    }
    out
}

/// One file as a single line of text, with the place where each of its lines starts.
struct FlatFile {
    name: String,
    text: String,
    starts: Vec<(usize, u32)>,
}

impl FlatFile {
    /// The same file with words joined again that were broken at the end of a line, as PDFs have
    /// them, and without the page numbers GLASSROOM put in. `dash` is what is left of the break:
    /// nothing in "purchase", but a dash in "well-known". None if there is nothing to join.
    fn joined(&self, dash: &str) -> Option<Self> {
        let mut flat = Self { name: self.name.clone(), text: String::new(), starts: Vec::new() };
        let mut is_other = false;
        for (at, (start, number)) in self.starts.iter().enumerate() {
            let end = self.starts.get(at + 1).map_or(self.text.len(), |(next, _)| next - 1);
            let line = &self.text[*start..end];
            if PAGE.is_match(line) {
                is_other = true;
                continue;
            }
            let mut behind = flat.text.chars().rev();
            let is_broken = behind.next() == Some('-')
                && behind.next().is_some_and(char::is_lowercase)
                && line.starts_with(char::is_lowercase);
            if is_broken {
                flat.text.pop();
                flat.text.push_str(dash);
                is_other = true;
            } else if !flat.text.is_empty() {
                flat.text.push(' ');
            }
            flat.starts.push((flat.text.len(), *number));
            flat.text.push_str(line);
        }
        is_other.then_some(flat)
    }

    fn place(&self, at: usize) -> String {
        let n = self.starts.partition_point(|(start, _)| *start <= at);
        format!("{}:{}", self.name, self.starts[n.saturating_sub(1)].1)
    }

    /// True if the line starts with another sign than the quote found at `at`: in a diff, `+` and `-`
    /// are the whole difference.
    fn has_other_sign(&self, form: &Form, at: usize) -> bool {
        let line = self.starts.partition_point(|(start, _)| *start <= at).saturating_sub(1);
        let before = self.text[self.starts[line].0..at].trim();
        form.sign.is_some_and(|sign| matches!(before, "+" | "-") && !before.starts_with(sign))
    }

    /// True if the line itself has a place where one was taken off the quote found at `at`.
    fn has_own_place(&self, form: &Form, at: usize) -> bool {
        let end = at + form.text.len();
        let next = self.starts.partition_point(|(start, _)| *start < end);
        let line_end = self.starts.get(next).map_or(self.text.len(), |(start, _)| *start);
        let behind = &self.text[end..line_end.max(end)];
        // A lone table line is no place
        let has_number = |text: &str| text.contains(|c: char| c.is_ascii_digit());
        form.cut_behind
            && has_number(behind)
            && PLACE_BEHIND.find(behind.trim_end()).is_some_and(|m| m.start() == 0)
    }

    /// True if the line has a place or number in front where the quote gave a different one, as in
    /// "404: not found" and "500: not found". The real place of the line in this file is none.
    fn has_other_place(&self, form: &Form, at: usize) -> bool {
        let line = self.starts.partition_point(|(start, _)| *start <= at).saturating_sub(1);
        let (start, number) = self.starts[line];
        let Some(own) = Place::read(&format!("{} ", self.text[start..at].trim())) else {
            return false;
        };
        form.places.iter().any(|said| match (said, &own) {
            (Place::InFile(file, _), Place::InFile(..)) => said != &own && !self.is_named(file),
            (Place::Number(n), Place::Number(m) | Place::Item(m)) => n != m && *n != number,
            (Place::Item(n), Place::Number(m) | Place::Item(m)) => n != m,
            _ => false,
        })
    }

    fn is_named(&self, file: &str) -> bool {
        let last = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
        last(file) == last(&self.name)
    }
}

/// What stands in front of a line to say where it is from, or which one it is.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// `src/main.rs:40:`
    InFile(String, u32),
    /// `40:`, `[40]` or `L40:`
    Number(u32),
    /// `4.` or `4)`, as in a list
    Item(u32),
}

impl Place {
    /// None if the text is anything else, or more than that.
    fn read(text: &str) -> Option<Self> {
        let whole = |pattern: &Regex| pattern.find(text).is_some_and(|m| m.end() == text.len());
        let numbers = || text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty());
        if whole(&PATH_AND_LINE) {
            let (file, line) = text.split_once(':')?;
            let line = line.split(|c: char| !c.is_ascii_digit()).next()?;
            return Some(Self::InFile(file.trim_start_matches(['(', '[']).to_string(), line.parse().ok()?));
        }
        let number = numbers().next()?.parse().ok()?;
        if whole(&BULLET) {
            Some(Self::Item(number))
        } else if whole(&PLACE_BEFORE) || whole(&LINE_NUMBER) {
            Some(Self::Number(number))
        } else {
            None
        }
    }
}

/// A quote in one of the forms it may have been meant in.
#[derive(Clone)]
struct Form {
    text: String,
    /// What was taken off in front. Where the file has such a thing itself, it is part of the text
    places: Vec<Place>,
    /// The same behind: if the file has a place there, the quote gave a different one
    cut_behind: bool,
    /// The plus or minus that was taken off in front, either of a diff or of a list
    sign: Option<char>,
}

/// Whether a number at the edge of a quote goes on beyond it. `beyond` starts at the quote: "1" is
/// not a quote of "1,204", nor "3.1" of "3.1.9".
fn number_goes_on(mut beyond: impl Iterator<Item = char>) -> bool {
    match beyond.next() {
        Some('.' | ',') => beyond.next().is_some_and(char::is_numeric),
        next => next.is_some_and(char::is_numeric),
    }
}

/// Whether the quote found at `at` begins or ends in the middle of a word or number: "successful"
/// is not a quote of "unsuccessful", nor "5 ms" of "15 ms". Scripts without capitals don't put
/// spaces between words, so there it can't be told. A word may be cut where the quote says that
/// something is left out.
fn is_cut(text: &str, quote: &str, at: usize, goes_on: bool) -> bool {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_lowercase() || c.is_uppercase());
    let digit = |c: Option<char>| c.is_some_and(char::is_numeric);
    let (first, last) = (quote.chars().next(), quote.chars().next_back());
    let before = || text[..at].chars().rev();
    let behind = || text[at + quote.len()..].chars();
    (letter(first) && letter(before().next()))
        || (letter(last) && letter(behind().next()) && !goes_on)
        || (digit(first) && (before().next().is_some_and(char::is_alphanumeric) || number_goes_on(before())))
        || (digit(last) && number_goes_on(behind()))
}

struct Line {
    place: String,
    chars: Vec<char>,
}

struct Library {
    files: Vec<FlatFile>,
    lines: Vec<Line>,
    /// The lines that have a word
    words: HashMap<String, Vec<usize>>,
}

impl Library {
    fn new(files: &[Material]) -> Self {
        let short = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
        let mut all = Self { files: Vec::new(), lines: Vec::new(), words: HashMap::new() };
        for file in files {
            let alone = !files.iter().any(|f| f.path != file.path && short(&f.path) == short(&file.path));
            let name = if alone { short(&file.path) } else { file.path.clone() };
            let mut flat = FlatFile { name, text: String::new(), starts: Vec::new() };
            for (number, line) in (file.first_line..).zip(file.text.lines()) {
                let line = plain(line);
                if line.is_empty() {
                    continue;
                }
                if !flat.text.is_empty() {
                    flat.text.push(' ');
                }
                flat.starts.push((flat.text.len(), number));
                flat.text.push_str(&line);
                let words: HashSet<&str> = WORD.find_iter(&line).map(|w| w.as_str()).collect();
                for word in words {
                    all.words.entry(word.to_string()).or_default().push(all.lines.len());
                }
                let place = format!("{}:{number}", flat.name);
                all.lines.push(Line { place, chars: line.chars().collect() });
            }
            all.files.push(flat);
        }
        // Behind the files as they are, which are looked through first
        let joined: Vec<FlatFile> = all.files.iter().flat_map(|file| ["", "-"].map(|dash| file.joined(dash))).flatten().collect();
        all.files.extend(joined);
        all
    }

    fn find(&self, form: &Form) -> Option<String> {
        let quote = form.text.as_str();
        let first = quote.chars().next();
        self.files.iter().find_map(|file| {
            let mut from = 0;
            while let Some(at) = file.text[from..].find(quote).map(|i| i + from) {
                let other = is_cut(&file.text, quote, at, false)
                    || file.has_other_sign(form, at)
                    || file.has_other_place(form, at)
                    || file.has_own_place(form, at);
                if !other {
                    return Some(file.place(at));
                }
                from = at + first.map_or(1, char::len_utf8);
            }
            None
        })
    }

    /// A quote with something left out: its parts, one soon after the other.
    fn find_parts(&self, form: &Form) -> Option<String> {
        let parts: Vec<&str> = LEFT_OUT.split(&form.text).filter(|part| !part.is_empty()).collect();
        // Short ones have to be there too, but alone they say nothing
        if !parts.iter().any(|part| part.chars().count() >= 6) {
            return None;
        }
        let goes_on = |n: usize| n + 1 < parts.len() || LEFT_OUT.find_iter(&form.text).any(|m| m.end() == form.text.len());
        let (first, rest) = parts.split_first()?;
        self.files.iter().find_map(|file| {
            file.text.match_indices(first).find_map(|(at, _)| {
                if is_cut(&file.text, first, at, goes_on(0))
                    || file.has_other_sign(form, at)
                    || file.has_other_place(form, at)
                {
                    return None;
                }
                let mut end = at + first.len();
                for (n, part) in (1..).zip(rest) {
                    let mut until = (end + 600).min(file.text.len());
                    while !file.text.is_char_boundary(until) {
                        until -= 1;
                    }
                    let mut there = file.text[end..until].match_indices(part).map(|(i, _)| end + i);
                    end = there.find(|at| !is_cut(&file.text, part, *at, goes_on(n)))? + part.len();
                }
                Some(file.place(at))
            })
        })
    }

    /// Values the answer has with a dash where the files have a slash, or the other way round. Qwen4
    /// makes `INV/2026-11-0147` of `INV/2026/11/0147`, which looks right and is another number.
    fn changed_slashes(&self, answer: &str, asked: &str) -> Vec<Differs> {
        let alike = |value: &str| value.replace('/', "-");
        let answer = plain(answer);
        let mut said: Vec<&str> = Vec::new();
        let mut in_files: HashMap<String, Vec<(&str, String)>> = HashMap::new();
        for (_, value) in values(&answer) {
            if !said.contains(&value) {
                said.push(value);
                in_files.entry(alike(value)).or_default();
            }
        }
        if said.is_empty() {
            return Vec::new();
        }
        for file in &self.files {
            for (at, value) in values(&file.text) {
                if let Some(known) = in_files.get_mut(&alike(value))
                    && !known.iter().any(|(other, _)| *other == value)
                {
                    known.push((value, file.place(at)));
                }
            }
        }
        let is_there = |value: &str| {
            asked.contains(value) || self.files.iter().any(|file| file.text.contains(value))
        };
        said.into_iter()
            .filter_map(|value| {
                let (file_says, line) = in_files[&alike(value)].first()?;
                (!is_there(value)).then(|| Differs {
                    said: shown(value),
                    line: line.clone(),
                    file_says: shown(file_says),
                })
            })
            .collect()
    }

    /// The line that shares most with the quote, if that is at least four fifths of it.
    fn nearest(&self, quote: &[char]) -> Option<&Line> {
        if quote.len() > MAX_LINE_CHARS {
            return None;
        }
        let text: String = quote.iter().collect();
        let mut words: Vec<&Vec<usize>> = WORD
            .find_iter(&text)
            .map(|w| w.as_str())
            .collect::<HashSet<_>>()
            .into_iter()
            .filter_map(|w| self.words.get(w))
            .collect();
        words.sort_by_key(|lines| lines.len());
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for lines in words.iter().take(12).filter(|lines| lines.len() <= 4000) {
            lines.iter().for_each(|line| *shared.entry(*line).or_default() += 1);
        }
        let mut likely: Vec<(usize, usize)> = shared.into_iter().collect();
        likely.sort_by_key(|(line, count)| (Reverse(*count), *line));
        let mut best: Option<(f64, &Line)> = None;
        for (line, _) in likely.into_iter().take(25) {
            let line = &self.lines[line];
            if line.chars.len() > MAX_LINE_CHARS {
                continue;
            }
            let shared: usize = common(&line.chars, quote).into_iter().filter(|n| *n > 1).sum();
            // A quote may be part of a longer line, but not the other way round
            let of = quote.len() as f64;
            let of = if line.chars.len() as f64 >= of { of } else { (line.chars.len() as f64 + of) / 2.0 };
            let ratio = shared as f64 / of.max(1.0);
            if best.as_ref().is_none_or(|(r, _)| ratio > *r) {
                best = Some((ratio, line));
            }
        }
        best.filter(|(ratio, _)| *ratio >= 0.8).map(|(_, line)| line)
    }
}

/// Lengths of the pieces two texts share, longest first and in the same order in both.
fn common(a: &[char], b: &[char]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut open = vec![(a, b)];
    while let Some((a, b)) = open.pop() {
        let mut row = vec![0; b.len() + 1];
        let (mut size, mut end_a, mut end_b) = (0, 0, 0);
        for (i, x) in a.iter().enumerate() {
            let mut diagonal = 0;
            for (j, y) in b.iter().enumerate() {
                let length = if x == y { diagonal + 1 } else { 0 };
                diagonal = std::mem::replace(&mut row[j + 1], length);
                if length > size {
                    (size, end_a, end_b) = (length, i + 1, j + 1);
                }
            }
        }
        if size > 0 {
            found.push(size);
            open.push((&a[..end_a - size], &b[..end_b - size]));
            open.push((&a[end_a..], &b[end_b..]));
        }
    }
    found
}

/// What a quote looks like without what models put around it.
fn forms(quote: &str) -> Vec<Form> {
    let mut forms = vec![Form { text: plain(quote), places: Vec::new(), cut_behind: false, sign: None }];
    let steps: [&Regex; 9] = [
        &BULLET,
        &AROUND,
        &PLACE_BEHIND,
        &AROUND,
        &PLACE_BEFORE,
        &PATH_AND_LINE,
        &LINE_NUMBER,
        &LAST_SIGN,
        &AROUND,
    ];
    for around in steps {
        for form in forms.clone() {
            let text = around.replace_all(&form.text, "").trim().to_string();
            let off = form.text.strip_suffix(text.as_str()).and_then(Place::read);
            if !forms.iter().any(|known| known.text == text) {
                forms.push(Form {
                    text,
                    places: form.places.iter().cloned().chain(off).collect(),
                    cut_behind: form.cut_behind || std::ptr::eq(around, &*PLACE_BEHIND),
                    sign: form.sign.or_else(|| {
                        let sign = form.text.chars().next().filter(|c| matches!(c, '+' | '-'));
                        sign.filter(|_| std::ptr::eq(around, &*BULLET))
                    }),
                });
            }
        }
    }
    // The rows of a sheet or a Word table have tabs, and models like to write them with bars
    for form in forms.clone().into_iter().filter(|form| form.text.contains(" | ")) {
        forms.push(Form { text: plain(&form.text.replace('|', " ")), ..form });
    }
    forms.retain(|form| form.text.chars().count() >= 8);
    forms
}

enum Looked<'a> {
    Found(String),
    Differs(&'a Line),
    Missing,
}

fn shown(text: &str) -> String {
    let mut short: String = text.chars().take(MAX_SHOWN_CHARS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    short
}

/// `asked` is what the agent wrote itself: a quote from there says nothing about the files. None if
/// the answer quotes nothing and has every value as the files have it.
pub fn check(answer: &str, files: &[Material], asked: &str) -> Option<Quotes> {
    let library = Library::new(files);
    let asked = plain(asked);
    let mut fenced = false;
    // Lines marked as quotes are promises. Any other line counts only if it is in a file, or
    // almost: most of what an answer says was never meant as a quote
    let (mut marked, mut others) = (Vec::new(), Vec::new());
    for line in answer.lines().map(str::trim) {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        let is_marked = line.starts_with('>');
        let quote = MARK.replace(line, "").to_string();
        if quote.chars().count() >= if is_marked { 12 } else { 25 } {
            if is_marked { &mut marked } else { &mut others }.push((quote, is_marked, fenced));
        }
    }

    let mut result = Quotes::default();
    let (mut more, mut searches) = (0, 0);
    let (mut seen, mut wrong) = (HashSet::new(), HashSet::new());
    for (quote, is_marked, fenced) in marked.into_iter().chain(others) {
        let forms = forms(&quote);
        let Some(barest) = forms.iter().min_by_key(|form| form.text.chars().count()) else {
            continue;
        };
        let shortest = &barest.text;
        // The same words with another sign, number or place are another quote
        if !seen.insert((shortest.clone(), barest.sign, format!("{:?}", barest.places))) {
            continue;
        }
        let whole = || forms.iter().find_map(|form| library.find(form));
        let in_parts = || {
            let mut cut = forms.iter().filter(|form| LEFT_OUT.is_match(&form.text));
            cut.find_map(|form| library.find_parts(form))
        };
        let looked = if let Some(place) = whole().or_else(in_parts) {
            Looked::Found(place)
        } else if forms.iter().any(|form| asked.contains(form.text.as_str())) {
            continue;
        } else if searches == MAX_SEARCHES {
            more += usize::from(is_marked);
            continue;
        } else {
            searches += 1;
            let quote: Vec<char> = shortest.chars().collect();
            match library.nearest(&quote) {
                Some(line) => {
                    let both = line.chars.len() + quote.len();
                    let alike = || {
                        2.0 * common(&line.chars, &quote).iter().sum::<usize>() as f64 / both as f64
                    };
                    if !is_marked && (fenced || alike() < 0.92) {
                        continue;
                    }
                    Looked::Differs(line)
                }
                None if is_marked => Looked::Missing,
                None => continue,
            }
        };
        if !matches!(looked, Looked::Found(_)) && !wrong.insert(shortest.clone()) && !is_marked {
            continue;
        }
        let full = match looked {
            Looked::Found(place) => {
                if result.in_file.contains(&place) {
                    continue;
                }
                add(&mut result.in_file, place, MAX_FOUND)
            }
            Looked::Differs(line) => {
                let file_says: String = line.chars.iter().collect();
                let differs = Differs {
                    said: shown(&quote),
                    line: line.place.clone(),
                    file_says: shown(&file_says),
                };
                add(&mut result.differs, differs, MAX_WRONG)
            }
            Looked::Missing => add(&mut result.not_in_file, shown(&quote), MAX_WRONG),
        };
        more += usize::from(full);
    }
    for changed in library.changed_slashes(answer, &asked) {
        // The line it stands in may already be there as a quote
        if !result.differs.iter().any(|known| plain(&known.said).contains(&changed.said)) {
            more += usize::from(add(&mut result.differs, changed, MAX_WRONG));
        }
    }
    result.more = (more > 0).then_some(more);
    (result != Quotes::default()).then_some(result)
}

/// True if there was no room for it.
fn add<T>(list: &mut Vec<T>, item: T, limit: usize) -> bool {
    if list.len() < limit {
        list.push(item);
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of a PDF has the line ends of the page. A reader doesn't write them.
    #[test]
    fn a_word_that_was_broken_at_the_end_of_a_line_is_one_word() {
        let text = "[Page 1]\nThe pur-\nchase of well-\nknown \u{fb01}rms is \u{fb01}nal and o\u{fb00}ers\n[Page 2]\nno way back. Terms - as\nagreed - hold.\nItem\tDate\t1200.5\n";
        let files = [Material { path: "/w/a.pdf".into(), first_line: 1, text: text.into() }];
        let look = |quote: &str| check(&format!("> {quote}"), &files, "").unwrap();
        for (quote, line) in [
            ("The purchase of", 2),
            ("chase of well-known firms is final", 3),
            ("The pur- chase of", 2),
            ("offers no way back.", 4),
            ("Terms - as agreed - hold.", 6),
            ("| Item | Date | 1200.5 |", 8),
            ("Item | Date | 1200.5", 8),
        ] {
            assert_eq!(look(quote).in_file, [format!("a.pdf:{line}")], "{quote}");
        }
        for quote in ["The purchases of well-known", "well-known firms is not final", "Item | Date | 1200.6", "Terms as agreed hold."] {
            assert!(look(quote).in_file.is_empty(), "{quote}");
        }
    }

    #[test]
    fn a_power_is_not_bold() {
        let file = |text: &str| Material { path: "/p/limits.py".into(), first_line: 1, text: text.into() };
        let found = |quote: &str, text: &str| !check(quote, &[file(text)], "").unwrap().in_file.is_empty();
        assert!(!found("> limit = 210 entries per page", "limit = 2**10 entries per page"));
        assert!(found("> limit = 2**10 entries per page", "limit = 2**10 entries per page"));
        assert!(found("> The limit is ten entries", "The **limit is** ten **entries**"));
        assert!(found("> **The limit** is ten entries", "The limit is ten entries"));
    }

    /// The examples of Qwen's discussions 166 and 208.
    #[test]
    fn a_dash_for_a_slash_is_noticed() {
        let text = "INV/2026/11/0147 paid\nREC/2026/0007 open\nsee https://example.com/2025/11/19/a.\n12/14 done, 120/150 left\n2026-11-02 and 2026/11/02\nv2/2026/11/30/b";
        let files = [Material { path: "/w/list.txt".into(), first_line: 1, text: text.into() }];
        let changed = |answer: &str| -> Vec<(String, String, String)> {
            let quotes = check(answer, &files, "Is 2026-11-19 in https://example.com-2025?").unwrap_or_default();
            quotes.differs.into_iter().map(|d| (d.said, d.line, d.file_says)).collect()
        };
        let one = |said: &str, line: &str, says: &str| vec![(said.to_string(), line.to_string(), says.to_string())];
        assert_eq!(
            changed("1. **INV/2026-11-0147**, paid"),
            one("INV/2026-11-0147", "list.txt:1", "INV/2026/11/0147")
        );
        assert_eq!(changed("{\"id\": \"REC/2026-0007\"}"), one("REC/2026-0007", "list.txt:2", "REC/2026/0007"));
        assert_eq!(
            changed("| https://example.com/2025-11-19/a |"),
            one("example.com/2025-11-19/a", "list.txt:3", "example.com/2025/11/19/a")
        );
        // Once, whether it is quoted or not
        assert_eq!(changed("> REC/2026-0007 open\n\nREC/2026-0007 is open").len(), 1);
        for right in [
            "INV/2026/11/0147, REC/2026/0007.",
            "lines 12-14 and 120-150",
            "2026-11-02 is there, and 2026/11/02 is too",
            "2026/11/30 is part of a longer one",
            "INV-2026-12-0001 is in no file, and nothing like it is",
        ] {
            assert_eq!(changed(right), [], "{right}");
        }
    }

    #[test]
    fn a_newer_copy_takes_the_place_of_the_lines_it_covers() {
        let text = "first line of the file\nsecond line of the file\nthird line of the file";
        let mut old = Material { path: "/w/a.txt".into(), first_line: 10, text: text.into() };
        old.forget_lines(11, 11);
        let found = |quote: &str| check(quote, &[old.clone()], "").unwrap_or_default().in_file;
        assert_eq!(found("> first line of the file"), ["a.txt:10"]);
        assert_eq!(found("> second line of the file"), Vec::<String>::new());
        assert_eq!(found("> third line of the file"), ["a.txt:12"]);
    }

    fn log() -> Vec<Material> {
        let text = "2026-08-01 INFO  main listening on port 22829\n\n\tError: request timed out after 60s\nshared state is `poisoned` — giving up\nwrote 115 ms late\nDone.";
        vec![Material { path: "/work/build.log".into(), first_line: 101, text: text.into() }]
    }

    fn checked(answer: &str) -> Quotes {
        check(answer, &log(), "Why did it fail? Quote \"the build broke on Monday\".").unwrap_or_default()
    }

    #[test]
    fn a_wrong_sign_or_half_a_number_is_not_a_quote() {
        let text = "-    let timeout = 30;\n+    let retries = 5;\nFailed tests: 1,204 of 9,000\nversion 3.1.9 is here. It took 60, then more";
        let files = [Material { path: "/w/a.diff".into(), first_line: 1, text: text.into() }];
        let found = |quote: &str| {
            let quotes = check(&format!("> {quote}"), &files, "").unwrap_or_default();
            quotes.in_file.first().cloned()
        };
        for wrong in [
            "+    let timeout = 30;",
            "+ let timeout … 30;",
            "-    let retries = 5;",
            "Failed tests: 1",
            "204 of 9,000",
            "here is version 3.1",
        ] {
            assert_eq!(found(wrong), None, "{wrong}");
        }
        for (right, place) in [
            ("-    let timeout = 30;", "a.diff:1"),
            ("* let timeout = 30;", "a.diff:1"),
            ("let timeout = 30;", "a.diff:1"),
            ("- let timeout … 30;", "a.diff:1"),
            ("+ let retries = 5;", "a.diff:2"),
            ("- Failed tests: 1,204 of 9,000", "a.diff:3"),
            ("version 3.1.9 is here.", "a.diff:4"),
            ("is here. It took 60", "a.diff:4"),
        ] {
            assert_eq!(found(right).as_deref(), Some(place), "{right}");
        }
        // The agent sees what the line really says
        let quotes = check("> +    let timeout = 30;", &files, "").unwrap();
        assert_eq!(quotes.differs[0].file_says, "- let timeout = 30;");
    }

    #[test]
    fn a_quote_that_says_something_else_is_not_found() {
        let text = "Failed tests: 1,204 of 9,000\nBuild finished with status: OK\n    let timeout = 30;\nsrc/main.rs:40: error: unused variable x\n404: page not found on server\n3. Delete the old database first\nerror: unsuccessful login for admin\nthe request took far too long to finish\nlet total = a + b; // sum of both sides\nwrote 115 ms late to disk\nзаписал старые данные\n服务器启动失败了请稍后再试一次吧";
        let files = [Material { path: "/w/a.txt".into(), first_line: 1, text: text.into() }];
        let found = |quote: &str| check(&format!("> {quote}"), &files, "").unwrap_or_default().in_file;
        for wrong in [
            "Failed tests: 1...",
            "Failed tests: 1 ... of 9,000",
            "15 ms late ... to disk",
            "Build finished with status: ... FAIL",
            "src/lib.rs:12: error: unused variable x",
            "src/lib.rs:40: error: unused variable x",
            "src/main.rs:41: error: unused variable x",
            "500: page not found on server",
            "[500] page not found on server",
            "500: page not ... on server",
            "7. Delete the old database first",
            "successful login for admin",
            "...successful login for admin",
            "error: unsuccessful login for ad",
        ] {
            assert_eq!(found(wrong), Vec::<String>::new(), "{wrong}");
        }
        for (right, line) in [
            ("Failed tests: 1,204...", 1),
            ("Failed tests: ... of 9,000", 1),
            ("Build finished ... OK", 2),
            ("src/main.rs:40: error: unused variable x", 4),
            ("a.txt:4: src/main.rs:40: error: unused variable x", 4),
            ("a.txt:4: error: unused variable x", 4),
            ("4: error: unused variable x", 4),
            ("1. error: unused variable x", 4),
            ("- error: unused variable x", 4),
            ("5: page not found on server", 5),
            ("5: 404: page not found on server", 5),
            ("404 | page not found on server", 5),
            ("page not found on server (line 5)", 5),
            ("- Delete the old database first", 6),
            ("6: Delete the old database first", 6),
            ("a.txt:6: Delete the old database first", 6),
            ("3) Delete the old database first", 6),
            ("the reques... too long to finish", 8),
            ("let total = ... b; ... sum of both sides", 9),
            ("服务器启动失败了请稍后再试", 12),
        ] {
            assert_eq!(found(right), [format!("a.txt:{line}")], "{right}");
        }
        // Each of two quotes with the same words has a result of its own, in any order
        let diff = [Material { path: "/w/a.diff".into(), first_line: 1, text: "-    let timeout = 30;".into() }];
        for answer in ["> -    let timeout = 30;\n> +    let timeout = 30;", "> +    let timeout = 30;\n> -    let timeout = 30;"] {
            let quotes = check(answer, &diff, "").unwrap();
            assert_eq!((quotes.in_file.len(), quotes.differs.len()), (1, 1), "{answer}");
            assert!(quotes.differs[0].said.starts_with('+'));
        }
    }

    #[test]
    fn a_quote_is_found_however_it_is_dressed() {
        for quote in [
            "> Error: request timed out after 60s",
            ">Error:  request timed out   after 60s.",
            "> **Error: request timed out after 60s**",
            "> 103: Error: request timed out after 60s",
            "> build.log:103: Error: request timed out after 60s",
            "> - \"Error: request timed out after 60s\"",
            "> Error: request … after 60s",
            "Error: request timed out after 60s",
        ] {
            assert_eq!(checked(quote).in_file, ["build.log:103"], "{quote}");
        }
        assert_eq!(checked("> shared state is poisoned - giving up").in_file, ["build.log:104"]);
        // Over two lines, as a model wraps it
        assert_eq!(checked("> after 60s shared state is poisoned").in_file, ["build.log:103"]);
    }

    #[test]
    fn a_quote_is_found_wherever_its_place_stands() {
        let line = "Error: request timed out after 60s";
        for quote in [
            format!("> {line} (line 103)"),
            format!("> {line} [line 103]"),
            format!("> {line} - line 103"),
            format!("> {line} — line 103"),
            format!("> {line}, line 103"),
            format!("> {line} (lines 103-104)"),
            format!("> {line} (L103)"),
            format!("> {line} (build.log:103)"),
            format!("> \"{line}\" (line 103)"),
            format!("> - `{line}` (line 103)"),
            format!("> request timed out after 60s (line 103)"),
            format!("> L103: {line}"),
            format!("> [103] {line}"),
            format!("> (line 103) {line}"),
            format!("> Line 103: {line}"),
            format!("| 103 | {line} |"),
            format!("| {line} | 103 |"),
            format!("| build.log:103 | {line} |"),
            format!("{line} (line 103)"),
        ] {
            let found = checked(&quote);
            assert_eq!(found.in_file, ["build.log:103"], "{quote}");
            assert!(found.differs.is_empty() && found.not_in_file.is_empty(), "{quote}");
        }
    }

    #[test]
    fn a_place_hides_no_change() {
        for quote in [
            "> Error: request timed out after 30s (line 103)",
            "> Error: request timed out after 60s FAILED",
            "> [103] Error: request timed out after 30s",
        ] {
            assert_eq!(checked(quote).in_file, Vec::<String>::new(), "{quote}");
        }
        // Places that the file itself has: with another number it is another text
        let text = "syntax error near end (line 12)\n[44] worker stopped early\n| latency p95 | 326 |";
        let files = [Material { path: "/a/out.txt".into(), first_line: 1, text: text.into() }];
        let found = |quote: &str| check(quote, &files, "").unwrap_or_default().in_file;
        assert_eq!(found("> syntax error near end (line 12)"), ["out.txt:1"]);
        assert_eq!(found("> [44] worker stopped early"), ["out.txt:2"]);
        assert_eq!(found("> | latency p95 | 326 |"), ["out.txt:3"]);
        for changed in [
            "> syntax error near end (line 21)",
            "> [45] worker stopped early",
            "> | latency p95 | 362 |",
        ] {
            assert_eq!(found(changed), Vec::<String>::new(), "{changed}");
        }
        // The real place may still stand behind the file's own
        assert_eq!(found("> syntax error near end (line 12) (line 1)"), ["out.txt:1"]);
    }

    #[test]
    fn a_changed_quote_is_not_called_found() {
        let wrong = checked("The cause:\n> Error: request timed out after 30s");
        assert_eq!(wrong.in_file, Vec::<String>::new());
        assert_eq!(wrong.differs[0].line, "build.log:103");
        assert_eq!(wrong.differs[0].file_says, "Error: request timed out after 60s");
        // A number that is only the end of another one
        assert_eq!(checked("> 15 ms late").in_file, Vec::<String>::new());
        assert_eq!(checked("> The disk was full at noon").not_in_file, ["The disk was full at noon"]);
    }

    #[test]
    fn what_was_never_a_quote_raises_no_alarm() {
        let prose = "The build failed because a request took too long, see port 22830.\n- Restart the service and try it again tomorrow\n> short one\n> the build broke on Monday\n```\n> \n```";
        assert_eq!(check(prose, &log(), "Quote \"the build broke on Monday\"."), None);
    }

    #[test]
    fn a_long_answer_stays_cheap_to_read() {
        let text: String = (0..400).map(|n| format!("entry number {n} of the list\n")).collect();
        let files = vec![Material { path: "/a/list".into(), first_line: 1, text: text.clone() }];
        let all = check(&text, &files, "").unwrap();
        assert_eq!((all.in_file.len(), all.more), (MAX_FOUND, Some(400 - MAX_FOUND)));
        let invented: String = (0..100).map(|n| format!("> nothing like it, {n} times\n")).collect();
        let none = check(&invented, &files, "").unwrap();
        assert_eq!((none.not_in_file.len(), none.more), (MAX_WRONG, Some(100 - MAX_WRONG)));
    }

    #[test]
    fn files_with_the_same_name_keep_their_paths() {
        let file = |path: &str, text: &str| Material { path: path.into(), first_line: 1, text: text.into() };
        let files = [file("/a/mod.rs", "fn first_function()"), file("/b/mod.rs", "fn second_function()")];
        let found = check("> fn second_function()", &files, "").unwrap();
        assert_eq!(found.in_file, ["/b/mod.rs:1"]);
    }
}
