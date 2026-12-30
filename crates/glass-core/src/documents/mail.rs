//! The text of a saved e-mail (.eml). It travels in a form that only programs read: "f=C3=BCr" for
//! "für", or the whole text as letters that look like a picture.
use base64::Engine;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode::Indifferent;
use regex::Regex;
use std::sync::LazyLock;

/// Mails in mails in mails. Nobody writes more, but a damaged one might.
const MAX_DEPTH: usize = 10;

static BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(Indifferent).with_decode_allow_trailing_bits(true),
);

/// "=?utf-8?q?M=C3=BCller?=" in a name or subject.
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"=\?([^?\s]+)\?([bBqQ])\?([^?\s]*)\?=").expect("a fixed pattern"));

/// Between two of them, a space isn't one.
static BETWEEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\?=\s+=\?").expect("a fixed pattern"));

/// None if it isn't a mail. `from_html` turns the text of a web page into plain text.
pub fn text(mail: &[u8], from_html: &dyn Fn(String) -> Option<String>) -> Option<String> {
    let part = Part::read(mail);
    part.header("from").or_else(|| part.header("subject"))?;
    let mut lines = Vec::new();
    for (name, shown) in [("from", "From"), ("to", "To"), ("cc", "Cc"), ("date", "Date"), ("subject", "Subject")] {
        lines.extend(part.header(name).map(|value| format!("{shown}: {}", decoded_words(value))));
    }
    lines.push(String::new());
    part.write(&mut lines, from_html, MAX_DEPTH);
    Some(lines.join("\n").trim_end().to_string())
}

struct Part<'a> {
    headers: Vec<(String, String)>,
    body: &'a [u8],
}

impl<'a> Part<'a> {
    fn read(raw: &'a [u8]) -> Self {
        let (mut headers, mut rest) = (Vec::<(String, String)>::new(), raw);
        while !rest.is_empty() {
            let end = rest.iter().position(|b| *b == b'\n').map_or(rest.len(), |at| at + 1);
            let line = String::from_utf8_lossy(&rest[..end]);
            rest = &rest[end..];
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if line.starts_with([' ', '\t']) {
                // A long one goes on in the next line
                if let Some((_, value)) = headers.last_mut() {
                    value.push(' ');
                    value.push_str(line.trim());
                }
            } else if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_lowercase(), value.trim().to_string()));
            }
        }
        Self { headers, body: rest }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    /// `boundary="abc"` in a header, without the quotation marks.
    fn setting(&self, header: &str, name: &str) -> Option<String> {
        let mut settings = self.header(header)?.split(';').skip(1).filter_map(|one| one.split_once('='));
        let (_, value) = settings.find(|(known, _)| known.trim().eq_ignore_ascii_case(name))?;
        Some(decoded_words(value.trim().trim_matches('"')))
    }

    fn kind(&self) -> String {
        let kind = self.header("content-type").and_then(|kind| kind.split(';').next());
        kind.unwrap_or("text/plain").trim().to_lowercase()
    }

    fn parts(&self) -> Vec<Part<'a>> {
        let Some(boundary) = self.setting("content-type", "boundary") else { return Vec::new() };
        let sign = format!("--{boundary}");
        let (mut parts, mut begun, mut at) = (Vec::new(), None, 0);
        for line in self.body.split_inclusive(|b| *b == b'\n') {
            let ends = line.starts_with(sign.as_bytes())
                && matches!(line[sign.len()..].trim_ascii(), b"" | b"--");
            if ends {
                parts.extend(begun.map(|from| Part::read(&self.body[from..at])));
                begun = Some(at + line.len());
            }
            at += line.len();
        }
        // What stands after the last sign is no part, unless the mail was cut off
        let rest = begun.map_or(&[][..], |from| &self.body[from..]);
        if rest.iter().any(|b| !b.is_ascii_whitespace()) && !self.is_closed(&sign) {
            parts.push(Part::read(rest));
        }
        parts
    }

    fn is_closed(&self, sign: &str) -> bool {
        let last = format!("{sign}--");
        self.body.windows(last.len()).any(|found| found == last.as_bytes())
    }

    fn content(&self) -> Vec<u8> {
        match self.header("content-transfer-encoding").unwrap_or_default().to_lowercase().as_str() {
            "base64" => from_base64(self.body),
            "quoted-printable" => from_quoted(self.body, false),
            _ => self.body.to_vec(),
        }
    }

    /// What to say about a part that isn't the text of the mail.
    fn attachment(&self) -> Option<String> {
        let kind = self.kind();
        let name = self.setting("content-disposition", "filename").or_else(|| self.setting("content-type", "name"));
        let attached = self.header("content-disposition").is_some_and(|how| how.to_lowercase().starts_with("attachment"));
        (attached || name.is_some() || !kind.starts_with("text/"))
            .then(|| format!("[Attachment {}, {} KB, not read]", name.unwrap_or(kind), self.content().len().div_ceil(1000)))
    }

    /// Without what belongs to the look of a formatted text, which is "related" to it.
    fn write_attachments(&self, lines: &mut Vec<String>, depth: usize) {
        let kind = self.kind();
        if !kind.starts_with("multipart/") {
            lines.extend(self.attachment());
        } else if kind != "multipart/related" && depth > 0 {
            self.parts().iter().for_each(|part| part.write_attachments(lines, depth - 1));
        }
    }

    fn write(&self, lines: &mut Vec<String>, from_html: &dyn Fn(String) -> Option<String>, depth: usize) {
        let kind = self.kind();
        let parts = if kind.starts_with("multipart/") && depth > 0 { self.parts() } else { Vec::new() };
        if !parts.is_empty() {
            // The same text twice: the plain one says all a model needs
            let plain = parts.iter().find(|part| kind == "multipart/alternative" && part.kind() == "text/plain");
            match plain.filter(|part| !part.content().trim_ascii().is_empty()) {
                Some(plain) => {
                    plain.write(lines, from_html, depth - 1);
                    // Apple Mail puts attachments beside the formatted text
                    parts.iter().for_each(|part| part.write_attachments(lines, depth - 1));
                }
                None if kind == "multipart/alternative" => {
                    // The last one is the best
                    parts.iter().rev().take(1).for_each(|part| part.write(lines, from_html, depth - 1));
                }
                None => parts.iter().for_each(|part| part.write(lines, from_html, depth - 1)),
            }
            return;
        }
        if let Some(attachment) = self.attachment() {
            lines.push(attachment);
            return;
        }
        let content = self.content();
        let charset = self.setting("content-type", "charset").unwrap_or_default();
        let text = in_charset(&content, &charset);
        let text = if kind == "text/html" { from_html(text.clone()).unwrap_or(text) } else { text };
        lines.push(text.replace("\r\n", "\n").trim_end().to_string());
    }
}

fn in_charset(bytes: &[u8], charset: &str) -> String {
    let known = encoding_rs::Encoding::for_label(charset.as_bytes());
    // Without a name, or with a wrong one, it is mostly UTF-8, and otherwise what Windows wrote
    match (known, std::str::from_utf8(bytes)) {
        (Some(known), _) if known != encoding_rs::UTF_8 => known.decode(bytes).0.into_owned(),
        (_, Ok(text)) => text.to_string(),
        _ => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

fn from_base64(text: &[u8]) -> Vec<u8> {
    let letters: Vec<u8> = text.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    BASE64.decode(&letters).unwrap_or_else(|_| text.to_vec())
}

/// "=FC" for a sign, and "=" at the end of a line that goes on. In a header "_" is a space.
fn from_quoted(text: &[u8], in_header: bool) -> Vec<u8> {
    let (mut out, mut at) = (Vec::with_capacity(text.len()), 0);
    while at < text.len() {
        let rest = &text[at..];
        let sign = rest.get(1..3).and_then(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok());
        let (byte, length) = match (rest[0], sign) {
            (b'=', _) if rest.starts_with(b"=\r\n") => (None, 3),
            (b'=', _) if rest.starts_with(b"=\n") => (None, 2),
            (b'=', Some(sign)) => (Some(sign), 3),
            (b'_', _) if in_header => (Some(b' '), 1),
            (other, _) => (Some(other), 1),
        };
        out.extend(byte);
        at += length;
    }
    out
}

fn decoded_words(value: &str) -> String {
    WORD.replace_all(&BETWEEN.replace_all(value, "?==?"), |found: &regex::Captures| {
        let text = found[3].as_bytes();
        let bytes = if found[2].eq_ignore_ascii_case("b") { from_base64(text) } else { from_quoted(text, true) };
        in_charset(&bytes, &found[1])
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(mail: &str) -> String {
        text(mail.as_bytes(), &|page| Some(format!("<{page}>"))).unwrap()
    }

    #[test]
    fn a_mail_is_read_as_people_see_it() {
        let long = BASE64.encode("Der Preis gilt für die Küche. ".repeat(100));
        let mail = format!(
            "Received: x\r\nSubject: Angebot =?utf-8?b?ZsO8ciBkaWU=?=\r\n =?utf-8?q?_K=C3=BCche?=\r\nFrom: Eva =?iso-8859-1?Q?M=FCller?= <e@example.com>\r\n\
             Content-Type: multipart/mixed;\r\n boundary=\"==a\"\r\n\r\nold programs see this\r\n--==a\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n\
             --b\r\nContent-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{long}\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>twice</p>\r\n--b--\r\n\
             --==a\r\nContent-Type: application/pdf; name=\"offer.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--==a--\r\n",
            BASE64.encode([7; 2500])
        );
        let said = read(&mail);
        assert!(said.starts_with("From: Eva Müller <e@example.com>\nSubject: Angebot für die Küche\n\nDer Preis gilt für die Küche. Der"), "{said}");
        assert!(said.ends_with("Küche.\n[Attachment offer.pdf, 3 KB, not read]") && !said.contains("twice") && !said.contains("old programs"), "{said}");
    }

    #[test]
    fn an_attachment_beside_the_formatted_text_is_named() {
        let part = |sign: &str, kind: &str, rest: &str| format!("--{sign}\nContent-Type: {kind}\n\n{rest}\n");
        let inner = [
            part("m", "multipart/related; boundary=r", &(part("r", "text/html", "<b>Here</b>") + &part("r", "image/png; name=logo.png", "x") + "--r--")),
            part("m", "application/pdf; name=\"contract.pdf\"", "x"),
            part("m", "text/html", "<p>Bye</p>"),
        ]
        .concat();
        let mail = format!(
            "From: a\nContent-Type: multipart/alternative; boundary=b\n\n{}{}--b--",
            part("b", "text/plain", "Here it is"),
            part("b", "multipart/mixed; boundary=m", &(inner + "--m--"))
        );
        assert_eq!(read(&mail), "From: a\n\nHere it is\n[Attachment contract.pdf, 1 KB, not read]");
    }

    #[test]
    fn signs_and_lines_are_put_together_again() {
        let mail = |charset: &str, text: &str| format!("From: a\nContent-Type: text/plain; charset={charset}\nContent-Transfer-Encoding: quoted-printable\n\n{text}");
        assert_eq!(read(&mail("utf-8", "12.450,00 =E2=82=AC bis zu=\nm 15. =3D x=20")), "From: a\n\n12.450,00 € bis zum 15. = x");
        assert_eq!(read(&mail("windows-1252", "80 =80 f=FCr =ZZ")), "From: a\n\n80 € für =ZZ");
        assert_eq!(read("From: a\nContent-Type: text/html\n\n<b>x</b>"), "From: a\n\n<<b>x</b>>");
        // Cut off in the middle, and a sign without any end
        assert_eq!(read("From: a\nContent-Type: multipart/mixed; boundary=b\n\n--b\n\nfirst\n--b\n\nsecon"), "From: a\n\nfirst\nsecon");
        assert_eq!(text(b"Just a text: no mail", &|_| None), None);
    }

    #[test]
    fn mails_in_mails_have_an_end() {
        let mut mail = "Content-Type: text/plain\n\nx".to_string();
        for n in 0..100 {
            mail = format!("From: a\nContent-Type: multipart/mixed; boundary=b{n}\n\n--b{n}\n{mail}\n--b{n}--");
        }
        assert!(read(&mail).contains("[Attachment multipart/mixed"));
    }
}
