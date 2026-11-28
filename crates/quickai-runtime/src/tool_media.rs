//! What a tool gives besides its words (C229), made into what a model reads: pictures and sounds, which go to the model
//! as the tool gave them; a PDF file, whose text the model reads with the rest and whose first pages go as pictures; a
//! file the tool links to, read from the server that gave the link (`mcp_client`) and taken as any of these.
//!
//! Each picture and sound is a `ToolMedia`, and the text keeps a mark where it was (`mark`): what the model is told
//! there depends on the request it goes in (whether the model reads pictures or hears sounds, how recent the call is),
//! and is written with the request (`unmark`). What is past the limits a message of the person's has (12 MB a picture,
//! 10 pictures, 256 KB of text), or of a kind no engine takes, is not passed on: the text says why, where it was.

use crate::report::catch_expected;

/// The largest picture or sound passed on: as large as a picture a message of the person's takes.
pub const MOST_PICTURE_BYTES: u64 = 12 * 1024 * 1024;
/// The most pictures and sounds of one tool call: as many as a message of the person's takes.
pub const MOST_PICTURES: usize = 10;
/// The most text of one file passed on: as much as a message of the person's takes.
pub const MOST_TEXT_BYTES: usize = 256 * 1024;
/// The largest PDF file read.
pub const MOST_PDF_BYTES: u64 = 32 * 1024 * 1024;
/// The first pages of a PDF file that go as pictures.
pub const PDF_PAGES: usize = 3;
/// The longest side of a page drawn as a picture, in pixels.
const PAGE_SIDE: f32 = 1280.0;
/// The most files one tool call links to that are read.
pub const MOST_LINKS: usize = 5;
/// What stands round the number of a picture or sound in the text (the object replacement character).
const MARK: char = '\u{FFFC}';

/// What a piece of media is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Picture,
    Sound,
}

/// A picture or a sound a tool gave, to go to the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolMedia {
    pub kind: MediaKind,
    /// Its kind as the model is told it (`image/png`, `audio/wav`).
    pub mime: String,
    /// Its bytes, in base64: as the tool gave them, or as QuickAI made them (`made`).
    pub base64: String,
    /// What it is, when there is more to say than its kind: the name of its file, `page 2 of invoice.pdf`.
    pub name: String,
    /// QuickAI made it from what the tool gave (a page of a PDF file) and did not pass on the tool's own bytes.
    pub made: bool,
}

impl ToolMedia {
    /// Its size, in bytes.
    pub fn bytes(&self) -> u64 {
        base64_bytes(&self.base64)
    }

    /// `picture` or `sound`.
    pub fn word(&self) -> &'static str {
        match self.kind {
            MediaKind::Picture => "picture",
            MediaKind::Sound => "sound",
        }
    }

    /// The format of a sound as the OpenAI chat API names it (`wav`, `mp3`).
    pub fn sound_format(&self) -> Option<&'static str> {
        sound_format(&self.mime)
    }

    /// The picture as a data URL, as the chat sends the pictures of a message.
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.base64)
    }
}

/// What a tool gave back: its text, with a mark where each picture or sound was; those; and whether it says it failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
    pub media: Vec<ToolMedia>,
}

/// The mark of the picture or sound `i` in the text.
pub fn mark(i: usize) -> String {
    format!("{MARK}{i}{MARK}")
}

/// `text` with each mark said as `say` says the picture or sound it stands for.
pub fn unmark(text: &str, say: impl Fn(usize) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(MARK) {
        out.push_str(&rest[..start]);
        let after = &rest[start + MARK.len_utf8()..];
        let number = after
            .find(MARK)
            .filter(|&end| end > 0 && after[..end].bytes().all(|b| b.is_ascii_digit()));
        match number.and_then(|end| Some((end, after[..end].parse::<usize>().ok()?))) {
            Some((end, i)) => {
                out.push_str(&say(i));
                rest = &after[end + MARK.len_utf8()..];
            }
            None => {
                out.push(MARK);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The kind of a picture the chat sends (the kinds a message takes), from its MIME type.
pub fn picture_mime(mime: &str) -> Option<&'static str> {
    Some(match plain_mime(mime).as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "image/jpeg",
        "image/webp" => "image/webp",
        "image/gif" => "image/gif",
        _ => return None,
    })
}

/// The format the OpenAI chat API names a sound by, from its MIME type: the two that llama.cpp takes.
pub fn sound_format(mime: &str) -> Option<&'static str> {
    Some(match plain_mime(mime).as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/mpeg" | "audio/mp3" | "audio/mpeg3" | "audio/x-mpeg-3" | "audio/x-mp3" => "mp3",
        _ => return None,
    })
}

/// A MIME type in lower case, without its parameters.
fn plain_mime(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_pdf(mime: &str) -> bool {
    matches!(
        plain_mime(mime).as_str(),
        "application/pdf" | "application/x-pdf"
    )
}

fn is_text(mime: &str) -> bool {
    let mime = plain_mime(mime);
    mime.starts_with("text/")
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
        || matches!(
            mime.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/x-yaml"
                | "application/yaml"
                | "application/toml"
                | "application/x-sh"
                | "application/sql"
        )
}

/// The kind of a picture or sound from its first bytes, for one given with no MIME type.
fn sniffed(data: &str) -> Option<&'static str> {
    let head = base64_decoded(&data.chars().take(16).collect::<String>())?;
    let at = |i: usize, s: &[u8]| head.get(i..i + s.len()) == Some(s);
    Some(if at(0, b"\x89PNG") {
        "image/png"
    } else if at(0, b"\xFF\xD8\xFF") {
        "image/jpeg"
    } else if at(0, b"GIF8") {
        "image/gif"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "image/webp"
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        "audio/wav"
    } else if at(0, b"ID3") || at(0, b"\xFF\xFB") || at(0, b"\xFF\xF3") || at(0, b"\xFF\xF2") {
        "audio/mpeg"
    } else if at(0, b"%PDF") {
        "application/pdf"
    } else {
        return None;
    })
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Bytes as base64 (RFC 4648, with padding).
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Base64 (RFC 4648; white space is passed over) as the bytes it stands for; `None` when it is not base64.
pub fn base64_decoded(text: &str) -> Option<Vec<u8>> {
    let mut digits = Vec::with_capacity(text.len());
    for b in text.trim_end_matches(['=', ' ', '\n', '\r', '\t']).bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        digits.push(ALPHABET.iter().position(|a| *a == b)? as u32);
    }
    let mut out = Vec::with_capacity(digits.len() * 3 / 4);
    for chunk in digits.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, d)| n | d << (18 - 6 * i));
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    Some(out)
}

/// Whether `text` is base64, without decoding it.
fn is_base64(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| ALPHABET.contains(&b) || b == b'=' || b.is_ascii_whitespace())
}

/// How many bytes base64 of this length stands for.
fn base64_bytes(text: &str) -> u64 {
    let digits = text.trim_end_matches('=').len() as u64;
    digits * 3 / 4
}

/// A size in words: `840 KB`, `14.2 MB`, and a whole number of megabytes without a point (`12 MB`).
fn size_words(bytes: u64) -> String {
    const MB: u64 = 1024 * 1024;
    if bytes >= MB && bytes.is_multiple_of(MB) {
        format!("{} MB", bytes / MB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// The name of a file at `uri`: its last part, or the address itself.
pub fn name_of(uri: &str) -> String {
    uri.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty() && !n.contains(':'))
        .unwrap_or(uri)
        .to_string()
}

/// `text` cut to `most` bytes at a character's edge, and whether it was cut.
fn cut_to(text: &str, most: usize) -> (&str, bool) {
    if text.len() <= most {
        return (text, false);
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

/// What a tool gave, gathered in order: its text, with a mark for each picture or sound, and those.
#[derive(Debug, Default)]
pub struct Gathered {
    parts: Vec<String>,
    pub media: Vec<ToolMedia>,
}

impl Gathered {
    /// The text, its parts a line apart, with a mark where each picture or sound was.
    pub fn text_with_marks(&self) -> String {
        self.parts.join("\n")
    }

    /// Whether nothing was gathered.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Words of the tool's.
    pub fn text(&mut self, text: impl Into<String>) {
        self.parts.push(text.into());
    }

    /// A picture or sound, while one call has room for it.
    fn add(&mut self, media: ToolMedia, what: &str) {
        if self.media.len() >= MOST_PICTURES {
            self.text(format!(
                "[{what}, not passed on: QuickAI passes {MOST_PICTURES} pictures and sounds of one tool call at most]"
            ));
            return;
        }
        self.parts.push(mark(self.media.len()));
        self.media.push(media);
    }

    /// A picture (`data` in base64), passed on as it is when it is of a kind and a size a message takes.
    pub fn picture(&mut self, data: &str, mime: Option<&str>, name: &str) {
        let what = described(name, "a picture");
        let kind = match mime.filter(|m| !m.trim().is_empty()) {
            Some(mime) => match picture_mime(mime) {
                Some(kind) => kind,
                None => {
                    self.text(format!(
                        "[{what} of the kind {mime}, not passed on: QuickAI passes PNG, JPEG, WebP and GIF pictures]"
                    ));
                    return;
                }
            },
            None => match sniffed(data).and_then(picture_mime) {
                Some(kind) => kind,
                None => {
                    self.text(format!(
                        "[{what} of a kind it did not say, not passed on: QuickAI passes PNG, JPEG, WebP and GIF pictures]"
                    ));
                    return;
                }
            },
        };
        if !is_base64(data) {
            self.text(format!("[{what}, not passed on: its data is not base64]"));
            return;
        }
        let bytes = base64_bytes(data);
        if bytes > MOST_PICTURE_BYTES {
            self.text(format!(
                "[{what} of {}, not passed on: a picture may be {} at most]",
                size_words(bytes),
                size_words(MOST_PICTURE_BYTES)
            ));
            return;
        }
        self.add(
            ToolMedia {
                kind: MediaKind::Picture,
                mime: kind.to_string(),
                base64: data.to_string(),
                name: name.to_string(),
                made: false,
            },
            &what,
        );
    }

    /// A sound (`data` in base64), passed on as it is when it is WAV or MP3 and no larger than a picture may be.
    pub fn sound(&mut self, data: &str, mime: Option<&str>, name: &str) {
        let what = described(name, "a sound");
        let given = mime.filter(|m| !m.trim().is_empty());
        let kind = given
            .map(plain_mime)
            .filter(|m| sound_format(m).is_some())
            .or_else(|| {
                given
                    .is_none()
                    .then(|| sniffed(data))
                    .flatten()
                    .filter(|m| sound_format(m).is_some())
                    .map(str::to_string)
            });
        let Some(kind) = kind else {
            let of = given.map_or_else(
                || " of a kind it did not say".to_string(),
                |m| format!(" of the kind {m}"),
            );
            self.text(format!(
                "[{what}{of}, not passed on: QuickAI passes WAV and MP3 sounds]"
            ));
            return;
        };
        if !is_base64(data) {
            self.text(format!("[{what}, not passed on: its data is not base64]"));
            return;
        }
        let bytes = base64_bytes(data);
        if bytes > MOST_PICTURE_BYTES {
            self.text(format!(
                "[{what} of {}, not passed on: a sound may be {} at most]",
                size_words(bytes),
                size_words(MOST_PICTURE_BYTES)
            ));
            return;
        }
        self.add(
            ToolMedia {
                kind: MediaKind::Sound,
                mime: kind,
                base64: data.to_string(),
                name: name.to_string(),
                made: false,
            },
            &what,
        );
    }

    /// A file's bytes in base64 (an embedded resource's `blob`, or a file a link was read for), taken by its kind: a
    /// picture, a sound, a PDF file or text; anything else is named and not passed on. `linked`: the tool linked to it.
    pub fn blob(&mut self, data: &str, mime: Option<&str>, name: &str, linked: bool) {
        let mime = mime
            .filter(|m| !m.trim().is_empty())
            .map(str::to_string)
            .or_else(|| sniffed(data).map(str::to_string));
        let Some(mime) = mime else {
            let what = described(name, "a file");
            self.text(format!(
                "[{what} of a kind it did not say, not passed on: QuickAI passes text, pictures, PDF files and sounds]"
            ));
            return;
        };
        if picture_mime(&mime).is_some() {
            return self.picture(data, Some(&mime), name);
        }
        if plain_mime(&mime).starts_with("audio/") {
            return self.sound(data, Some(&mime), name);
        }
        if is_pdf(&mime) || is_text(&mime) {
            let Some(bytes) = base64_decoded(data) else {
                let what = described(name, "a file");
                self.text(format!("[{what}, not passed on: its data is not base64]"));
                return;
            };
            if is_pdf(&mime) {
                return self.pdf(&bytes, name);
            }
            return self.file_text(name, &String::from_utf8_lossy(&bytes), linked);
        }
        let what = described(name, "a file");
        self.text(format!(
            "[{what} ({mime}), not passed on: QuickAI passes text, pictures (PNG, JPEG, WebP, GIF), PDF files and \
             sounds (WAV, MP3)]"
        ));
    }

    /// The text of a file, under its name: 256 KB of it at most, as a message takes.
    pub fn file_text(&mut self, name: &str, text: &str, linked: bool) {
        let what = described(name, "a file");
        let (kept, cut) = cut_to(text, MOST_TEXT_BYTES);
        let head = if linked {
            format!("[{what}, a file the tool linked to. Its text follows.]")
        } else {
            format!("[{what}. Its text follows.]")
        };
        let mut said = format!("{head}\n{kept}");
        if cut {
            said.push_str(&format!(
                "\n[The rest of {what}, {}, is left out: QuickAI passes {} of the text of one file.]",
                size_words((text.len() - kept.len()) as u64),
                size_words(MOST_TEXT_BYTES as u64)
            ));
        }
        self.text(said);
    }

    /// A PDF file: its text (as much as a file's text may be), and its first pages drawn as pictures.
    pub fn pdf(&mut self, bytes: &[u8], name: &str) {
        let what = described(name, "a PDF file");
        if bytes.len() as u64 > MOST_PDF_BYTES {
            self.text(format!(
                "[{what}, a PDF file of {}, not read: QuickAI reads PDF files of {} at most]",
                size_words(bytes.len() as u64),
                size_words(MOST_PDF_BYTES)
            ));
            return;
        }
        let text = catch_expected(|| pdf_extract::extract_text_from_mem_by_pages(bytes))
            .and_then(|r| r.map_err(|e| e.to_string()));
        let drawn = catch_expected(|| draw_pages(bytes, PDF_PAGES)).and_then(|r| r);
        let pages = match (&text, &drawn) {
            (_, Ok((count, _))) => Some(*count),
            (Ok(pages), _) => Some(pages.len()),
            _ => None,
        };
        let of_pages = pages.map_or_else(String::new, |n| {
            format!(" of {n} page{}", if n == 1 { "" } else { "s" })
        });
        match &text {
            Ok(pages) if pages.iter().any(|p| !p.trim().is_empty()) => {
                let joined = pages
                    .iter()
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let (kept, cut) = cut_to(&joined, MOST_TEXT_BYTES);
                let mut said = format!("[{what}: a PDF file{of_pages}. Its text follows.]\n{kept}");
                if cut {
                    said.push_str(&format!(
                        "\n[The rest of the text of {what}, {}, is left out: QuickAI passes {} of the text of one \
                         file.]",
                        size_words((joined.len() - kept.len()) as u64),
                        size_words(MOST_TEXT_BYTES as u64)
                    ));
                } else {
                    said.push_str(&format!("\n[The end of the text of {what}.]"));
                }
                self.text(said);
            }
            Ok(_) => self.text(format!(
                "[{what}: a PDF file{of_pages} with no text QuickAI can read; its pages may be pictures of paper.]"
            )),
            Err(why) if drawn.is_ok() => self.text(format!(
                "[{what}: a PDF file{of_pages} whose text QuickAI could not read ({why}).]"
            )),
            Err(why) => {
                self.text(format!("[{what}: QuickAI could not read this PDF file ({why}).]"));
                return;
            }
        }
        if let Ok((_, pages)) = drawn {
            if !pages.is_empty() {
                self.text(format!(
                    "[The first {} of {what}, as pictures:]",
                    if pages.len() == 1 {
                        "page".to_string()
                    } else {
                        format!("{} pages", pages.len())
                    }
                ));
            }
            for (i, png) in pages.into_iter().enumerate() {
                let page = format!("page {} of {what}", i + 1);
                self.add(
                    ToolMedia {
                        kind: MediaKind::Picture,
                        mime: "image/png".into(),
                        base64: base64(&png),
                        name: page.clone(),
                        made: true,
                    },
                    &page,
                );
            }
        }
    }
}

/// `name`, or what a thing is when it has none.
fn described(name: &str, otherwise: &str) -> String {
    if name.trim().is_empty() {
        otherwise.to_string()
    } else {
        name.to_string()
    }
}

/// How many pages the PDF file has, and its first `most` pages drawn as PNG pictures, `PAGE_SIDE` on their longest side.
fn draw_pages(bytes: &[u8], most: usize) -> Result<(usize, Vec<Vec<u8>>), String> {
    let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec()).map_err(|e| format!("{e:?}"))?;
    let pages = pdf.pages();
    let cache = hayro::RenderCache::new();
    let settings = hayro::hayro_interpret::InterpreterSettings::default();
    let mut drawn = Vec::new();
    for page in pages.iter().take(most) {
        let (width, height) = page.render_dimensions();
        let scale = PAGE_SIDE / width.max(height).max(1.0);
        let pixmap = hayro::render(
            page,
            &cache,
            &settings,
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        );
        drawn.push(pixmap.into_png().map_err(|e| format!("{e:?}"))?);
    }
    Ok((pages.len(), drawn))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PDF file of one page that says `text` in Helvetica, its cross-reference table right.
    pub(crate) fn tiny_pdf(text: &str) -> Vec<u8> {
        let stream = format!("BT /F1 24 Tf 20 60 Td ({text}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 144] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_string(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn base64_is_what_the_standard_says_and_white_space_is_passed_over() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
            assert_eq!(base64_decoded(coded).unwrap(), plain.as_bytes());
        }
        assert_eq!(base64_decoded("Zm9v\nYmFy").unwrap(), b"foobar");
        assert_eq!(base64_decoded("Zm9v!"), None);
        assert_eq!(base64_bytes(&base64(&[0u8; 1000])), 1000);
    }

    #[test]
    fn a_mark_stands_for_its_picture_until_the_text_is_said() {
        let text = format!("before {} between {} after", mark(0), mark(12));
        assert_eq!(
            unmark(&text, |i| format!("[picture {}]", i + 1)),
            "before [picture 1] between [picture 13] after"
        );
        // what only looks like a mark is left as it is
        let odd = format!("a {MARK}x{MARK} b {MARK}");
        assert_eq!(unmark(&odd, |_| "!".into()), odd);
    }

    /// I67 (C229): a PDF file a tool gives is read: its text, under its name and how many pages it has, and its first
    /// pages drawn as pictures (PNG files QuickAI made). One with no text says so; one that is not a PDF file says that
    /// it could not be read; one past 32 MB is not read.
    #[test]
    fn p3_i67_a_pdf_file_a_tool_gives_is_read_as_text_and_its_first_pages_as_pictures() {
        let mut gathered = Gathered::default();
        gathered.blob(
            &base64(&tiny_pdf("Invoice 42")),
            Some("application/pdf"),
            "invoice.pdf",
            false,
        );
        let text = unmark(&gathered.text_with_marks(), |i| format!("<{i}>"));
        assert!(
            text.starts_with("[invoice.pdf: a PDF file of 1 page. Its text follows.]\nInvoice 42\n[The end of the text of invoice.pdf.]"),
            "{text}"
        );
        assert!(
            text.ends_with("[The first page of invoice.pdf, as pictures:]\n<0>"),
            "{text}"
        );
        assert_eq!(gathered.media.len(), 1);
        let page = &gathered.media[0];
        assert_eq!(
            (page.kind, page.mime.as_str(), page.made),
            (MediaKind::Picture, "image/png", true)
        );
        assert_eq!(page.name, "page 1 of invoice.pdf");
        let png = base64_decoded(&page.base64).unwrap();
        assert!(png.starts_with(b"\x89PNG"), "a PNG file");

        // a page with no text, a file that is not a PDF, one too large
        let mut gathered = Gathered::default();
        gathered.pdf(&tiny_pdf(""), "scan.pdf");
        assert!(gathered.text_with_marks().starts_with(
            "[scan.pdf: a PDF file of 1 page with no text QuickAI can read; its pages may be pictures of paper.]"
        ));
        let mut gathered = Gathered::default();
        gathered.pdf(b"this is not a PDF file", "broken.pdf");
        let said = gathered.text_with_marks();
        assert!(
            said.starts_with("[broken.pdf: QuickAI could not read this PDF file ("),
            "{said}"
        );
        assert!(gathered.media.is_empty());
        let mut gathered = Gathered::default();
        gathered.pdf(&vec![0u8; 33 * 1024 * 1024], "huge.pdf");
        assert_eq!(
            gathered.text_with_marks(),
            "[huge.pdf, a PDF file of 33 MB, not read: QuickAI reads PDF files of 32 MB at most]"
        );
    }
}
