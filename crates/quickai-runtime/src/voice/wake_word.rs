//! The wake word as the spotter knows it (C231): the word the person typed, made into the tokens of the wake word's
//! model (`settings::WAKE_MODEL`) with its sentencepiece model (`bpe.model`, a unigram model: the split with the
//! highest score), and the lines of keywords quickai-voice `--wake` is given; how easily it wakes; and the check that
//! what was written down after a wake begins with the word, which keeps a false wake (a word merely like it) from
//! becoming a question.

use std::collections::HashMap;
use std::path::Path;

/// The bonus each token of the word gets in the spotter's search (sherpa-onnx's `:boost`); measured with 1.5.
pub const BOOST: f32 = 1.5;

/// The spotter's threshold for a sensitivity of 0 (seldom by mistake) to 1 (easily): 0.40 to 0.10, 0.25 in the middle
/// (the threshold the wake words were measured with). `strict` is while an answer is read aloud: its own voice is
/// heard too, so it wakes less easily then.
pub fn threshold(sensitivity: f32, strict: bool) -> f32 {
    let t = 0.40 - 0.30 * sensitivity.clamp(0.0, 1.0);
    if strict {
        (t + 0.10).min(0.6)
    } else {
        t
    }
}

/// The word as the model's text: capitals, the apostrophe kept, anything else between words a single space. `None`
/// when it has a letter the model cannot spell (it knows A to Z), or no letter at all.
pub fn normalized(word: &str) -> Option<String> {
    let mut out = String::new();
    let mut space = false;
    for c in word.chars() {
        if c.is_ascii_alphabetic() || c == '\'' {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c.to_ascii_uppercase());
        } else if c.is_whitespace() || c == '-' || c == ',' || c == '.' || c == '!' {
            space = true;
        } else {
            return None;
        }
    }
    out.chars().any(|c| c.is_ascii_alphabetic()).then_some(out)
}

/// Why `word` cannot be a wake word, in a sentence; `None` when it can. (It may still wake poorly: Settings' Try it
/// shows that.)
pub fn unusable(word: &str) -> Option<String> {
    let Some(n) = normalized(word) else {
        return Some(if word.trim().is_empty() {
            "Type a word.".into()
        } else {
            "Use the letters A to Z: the wake word's model is English.".into()
        });
    };
    let letters = n.chars().filter(char::is_ascii_alphabetic).count();
    if letters < 4 {
        return Some(
            "A word this short wakes it by mistake: use one of two or three syllables.".into(),
        );
    }
    if n.split(' ').count() > 4 {
        return Some("Use one to four words.".into());
    }
    None
}

/// The word is short enough that it may wake by mistake more often (said under the word in Settings).
pub fn short(word: &str) -> bool {
    normalized(word).is_some_and(|n| n.chars().filter(char::is_ascii_alphabetic).count() < 6)
}

/// A sentencepiece unigram model, enough to split a word: each piece and its score.
pub struct Tokenizer {
    pieces: HashMap<String, f32>,
    longest: usize,
}

/// What `bpe.model` says of a piece: a normal one, or one of control (`<blk>`, `<unk>`), which a word never uses.
const NORMAL: u64 = 1;

impl Tokenizer {
    pub fn load(path: &Path) -> Result<Tokenizer, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Tokenizer::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Reads a sentencepiece `ModelProto` (protocol buffers): its pieces are field 1, each a message of the piece
    /// (field 1), its score (field 2, a float) and its kind (field 3).
    pub fn from_bytes(bytes: &[u8]) -> Result<Tokenizer, String> {
        let mut pieces = HashMap::new();
        let mut longest = 0;
        let mut at = 0;
        while at < bytes.len() {
            let (key, next) = varint(bytes, at)?;
            at = next;
            let (field, wire) = (key >> 3, key & 7);
            if field == 1 && wire == 2 {
                let (len, next) = varint(bytes, at)?;
                let end = next
                    .checked_add(len as usize)
                    .filter(|&e| e <= bytes.len())
                    .ok_or("a piece runs past the end")?;
                if let Some((piece, score)) = piece_of(&bytes[next..end])? {
                    longest = longest.max(piece.chars().count());
                    pieces.insert(piece, score);
                }
                at = end;
            } else {
                at = skip(bytes, at, wire)?;
            }
        }
        if pieces.is_empty() {
            return Err("not a sentencepiece model: no pieces".into());
        }
        Ok(Tokenizer { pieces, longest })
    }

    /// The pieces of `text` (already `normalized`), as sentencepiece splits it: each word begins with `▁`, and the
    /// split is the one whose scores add up highest. An error names a letter no piece has.
    pub fn split(&self, text: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for word in text.split(' ').filter(|w| !w.is_empty()) {
            let chars: Vec<char> = std::iter::once('▁').chain(word.chars()).collect();
            let n = chars.len();
            // best[i]: the highest score of a split of the first i characters, and where its last piece began
            let mut best: Vec<Option<(f32, usize)>> = vec![None; n + 1];
            best[0] = Some((0.0, 0));
            for end in 1..=n {
                for start in end.saturating_sub(self.longest)..end {
                    let Some((before, _)) = best[start] else {
                        continue;
                    };
                    let piece: String = chars[start..end].iter().collect();
                    if let Some(score) = self.pieces.get(&piece) {
                        let total = before + score;
                        if best[end].is_none_or(|(b, _)| total > b) {
                            best[end] = Some((total, start));
                        }
                    }
                }
            }
            if best[n].is_none() {
                let missing = (1..=n).find(|&i| best[i].is_none()).unwrap_or(n);
                return Err(format!(
                    "the wake word's model cannot spell “{}”",
                    chars[missing - 1]
                ));
            }
            let mut split = Vec::new();
            let mut end = n;
            while end > 0 {
                let (_, start) = best[end].expect("a split reaches here");
                split.push(chars[start..end].iter().collect::<String>());
                end = start;
            }
            split.reverse();
            out.extend(split);
        }
        Ok(out)
    }

    /// The keyword lines of `word` for quickai-voice `--wake`: its tokens, the boost and a label.
    pub fn keyword_lines(&self, word: &str) -> Result<String, String> {
        if let Some(why) = unusable(word) {
            return Err(why);
        }
        let text = normalized(word).unwrap_or_default();
        let tokens = self.split(&text)?;
        Ok(format!(
            "{} :{BOOST} @{}\n",
            tokens.join(" "),
            text.replace(' ', "_")
        ))
    }
}

fn varint(bytes: &[u8], mut at: usize) -> Result<(u64, usize), String> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *bytes
            .get(at)
            .ok_or("the model ends in the middle of a number")?;
        at += 1;
        value |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok((value, at));
        }
    }
    Err("a number too long".into())
}

fn skip(bytes: &[u8], at: usize, wire: u64) -> Result<usize, String> {
    let end = match wire {
        0 => varint(bytes, at)?.1,
        1 => at + 8,
        2 => {
            let (len, next) = varint(bytes, at)?;
            next.checked_add(len as usize).ok_or("a length too long")?
        }
        5 => at + 4,
        _ => return Err(format!("a field of kind {wire}")),
    };
    if end > bytes.len() {
        return Err("a field runs past the end".into());
    }
    Ok(end)
}

/// A piece of a model: its text and score, or `None` for a piece of control.
fn piece_of(bytes: &[u8]) -> Result<Option<(String, f32)>, String> {
    let (mut piece, mut score, mut kind) = (None, 0.0f32, NORMAL);
    let mut at = 0;
    while at < bytes.len() {
        let (key, next) = varint(bytes, at)?;
        at = next;
        match (key >> 3, key & 7) {
            (1, 2) => {
                let (len, next) = varint(bytes, at)?;
                let end = next + len as usize;
                let text = bytes
                    .get(next..end)
                    .ok_or("a piece's text runs past its end")?;
                piece = Some(String::from_utf8_lossy(text).into_owned());
                at = end;
            }
            (2, 5) => {
                let raw = bytes.get(at..at + 4).ok_or("a score runs past its end")?;
                score = f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
                at += 4;
            }
            (3, 0) => {
                let (k, next) = varint(bytes, at)?;
                kind = k;
                at = next;
            }
            (_, wire) => at = skip(bytes, at, wire)?,
        }
    }
    Ok(piece
        .filter(|p| kind == NORMAL && !p.starts_with('<'))
        .map(|p| (p, score)))
}

/// Words people say before the wake word ("Hey Sebastian", "OK, Sebastian").
const LEAD_INS: [&str; 12] = [
    "hey", "hi", "hello", "ok", "okay", "oh", "so", "um", "uh", "yo", "a", "and",
];

/// The words of `text` in lower case, letters and digits only (an apostrophe kept).
pub fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Where each word of `text` begins and ends (letters and digits, an apostrophe kept), to give back what follows a word
/// as it was written.
fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        let part = c.is_alphanumeric() || c == '\'';
        match (part, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                spans.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

/// What was said after the wake word, when what was written down begins with it (after words like "hey" or "OK");
/// `None` when it does not: the spotter woke on something else. The words after it keep their writing.
pub fn after_wake_word(text: &str, word: &str) -> Option<String> {
    let wanted: String = words_of(word).concat();
    if wanted.is_empty() {
        return None;
    }
    let spans = word_spans(text);
    let lower: Vec<String> = spans
        .iter()
        .map(|&(s, e)| text[s..e].to_lowercase())
        .collect();
    // the word may be written as one word or several ("Sebastian", "Sebas Tian"), after a lead-in or two
    for first in 0..lower.len().min(3) {
        if lower[..first]
            .iter()
            .any(|w| !LEAD_INS.contains(&w.as_str()))
        {
            break;
        }
        let mut joined = String::new();
        for (k, w) in lower.iter().enumerate().skip(first).take(4) {
            joined.push_str(w);
            if close_enough(&joined, &wanted) {
                let rest = spans.get(k + 1).map_or("", |&(s, _)| &text[s..]);
                return Some(rest.trim().to_string());
            }
            if joined.chars().count() > wanted.chars().count() + 3 {
                break;
            }
        }
    }
    None
}

/// What was said after the wake word, when what was written down begins with it ([`after_wake_word`]) or with one of the
/// ways the speech model wrote the person's own recordings of it (`written`, as [`written_spellings`] keeps them: C237).
/// A spelling is matched as whole words, after a lead-in or two ("hey"), the longest first; the rest keeps its writing.
/// `None` when it begins with neither. Wherever what was written down is checked for the word, this is the check.
pub fn after_wake_word_or(text: &str, word: &str, written: &[String]) -> Option<String> {
    if let Some(rest) = after_wake_word(text, word) {
        return Some(rest);
    }
    let mut spellings: Vec<Vec<String>> = written
        .iter()
        .map(|w| words_of(w))
        .filter(|w| !w.is_empty())
        .collect();
    if spellings.is_empty() {
        return None;
    }
    let letters = |s: &Vec<String>| s.iter().map(|w| w.chars().count()).sum::<usize>();
    spellings.sort_by_key(|s| std::cmp::Reverse((letters(s), s.len())));
    let spans = word_spans(text);
    let lower: Vec<String> = spans
        .iter()
        .map(|&(s, e)| text[s..e].to_lowercase())
        .collect();
    for first in 0..lower.len().min(3) {
        if lower[..first]
            .iter()
            .any(|w| !LEAD_INS.contains(&w.as_str()))
        {
            break;
        }
        for spelling in &spellings {
            let end = first + spelling.len();
            if lower.get(first..end) == Some(spelling.as_slice()) {
                let rest = spans.get(end).map_or("", |&(s, _)| &text[s..]);
                return Some(rest.trim().to_string());
            }
        }
    }
    None
}

/// The words of `text` in lower case after a lead-in or two ("hey"), each with whether a mark (a comma, a full stop...)
/// or the end of `text` follows it.
fn led_words(text: &str) -> Vec<(String, bool)> {
    let spans = word_spans(text);
    let mut words: Vec<(String, bool)> = spans
        .iter()
        .enumerate()
        .map(|(k, &(s, e))| {
            let next = spans.get(k + 1).map_or(text.len(), |&(n, _)| n);
            let marked =
                k + 1 == spans.len() || text[e..next].contains([',', '.', '?', '!', ';', ':']);
            (text[s..e].to_lowercase(), marked)
        })
        .collect();
    let lead = words
        .iter()
        .take(2)
        .take_while(|(w, _)| LEAD_INS.contains(&w.as_str()))
        .count()
        .min(words.len().saturating_sub(1));
    words.drain(..lead);
    words
}

/// The way the speech model wrote the wake word when the person said it again because nothing happened (C237): `now`
/// begins as `before` (what a check rejected just before) did, word for word after a lead-in or two, up to a mark or
/// the end of either ("It's a bastion." and "It's a bastion, what time is it?" give "it's a bastion"). The spelling is
/// kept by the rules of [`written_spellings`]: 3 to 24 letters, and not only words said before the wake word. `None`
/// when the two begin differently, or share only a part of a phrase ("It's a bastion." and "It's a basket.").
pub fn said_again(before: &str, now: &str) -> Option<String> {
    let (a, b) = (led_words(before), led_words(now));
    let same = a.iter().zip(&b).take_while(|(x, y)| x.0 == y.0).count();
    let end = (0..same).find(|&k| a[k].1 || b[k].1)? + 1;
    let spelling: Vec<&str> = b[..end].iter().map(|(w, _)| w.as_str()).collect();
    let letters: usize = spelling.iter().map(|w| w.chars().count()).sum();
    (WRITTEN_LETTERS.contains(&letters) && !spelling.iter().all(|w| LEAD_INS.contains(w)))
        .then(|| spelling.join(" "))
}

/// The fewest and most letters a way the speech model wrote the word may have to be kept.
const WRITTEN_LETTERS: std::ops::RangeInclusive<usize> = 3..=24;
/// The most ways of writing it that are kept, the most written first.
pub const MOST_WRITTEN: usize = 16;

/// The ways the speech model wrote the person's recordings of `word` (`texts`, one for each) that the check after a wake
/// accepts besides the word itself (C237): each in lower case, its words as written, kept when it has 3 to 24 letters,
/// [`after_wake_word`] does not accept it already, and it is not only words said before the wake word ("okay", which
/// would accept nearly anything). The most written come first, and repeats are left out.
pub fn written_spellings(word: &str, texts: &[String]) -> Vec<String> {
    let mut counted: Vec<(String, usize)> = Vec::new();
    for text in texts {
        let words = words_of(text);
        let letters: usize = words.iter().map(|w| w.chars().count()).sum();
        if !WRITTEN_LETTERS.contains(&letters)
            || after_wake_word(text, word).is_some()
            || words.iter().all(|w| LEAD_INS.contains(&w.as_str()))
        {
            continue;
        }
        let spelling = words.join(" ");
        match counted.iter_mut().find(|(s, _)| *s == spelling) {
            Some((_, k)) => *k += 1,
            None => counted.push((spelling, 1)),
        }
    }
    counted.sort_by_key(|c| std::cmp::Reverse(c.1));
    counted
        .into_iter()
        .take(MOST_WRITTEN)
        .map(|(s, _)| s)
        .collect()
}

/// `heard` is `wanted` as a speech model might write it: at most one letter in four different.
fn close_enough(heard: &str, wanted: &str) -> bool {
    let n = wanted.chars().count();
    edit_distance(heard, wanted) <= (n / 4).max(1)
}

pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let here = row[j];
            row[j] = if a[i - 1] == b[j - 1] {
                prev
            } else {
                1 + prev.min(row[j]).min(row[j - 1])
            };
            prev = here;
        }
    }
    row[b.len()]
}

// ---- how a person says it (C234) ---------------------------------------------------------------------------------------

/// The most spellings learnt from a person's recordings that are listened for.
pub const MOST_LEARNT: usize = 8;

/// The letters of tokens, as the model spells them ("▁SA", "B" → "SAB").
fn letters_of(tokens: &[String]) -> String {
    tokens
        .iter()
        .flat_map(|t| t.chars())
        .filter(|c| c.is_ascii_alphabetic() || *c == '\'')
        .collect()
}

/// How many letters must change to make `a` into `b`.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}

/// The run of `tokens` (from the start of a word) closest to `target` (letters): the run, and how many letters are off.
fn closest_run(tokens: &[String], target: &str) -> Option<(Vec<String>, usize)> {
    let mut best: Option<(Vec<String>, usize)> = None;
    for start in 0..tokens.len() {
        if start > 0 && !tokens[start].starts_with('▁') {
            continue;
        }
        for end in start + 1..=tokens.len() {
            let run = &tokens[start..end];
            let off = edits(&letters_of(run), target);
            let better = match &best {
                None => true,
                Some((b, o)) => off < *o || (off == *o && run.len() > b.len()),
            };
            if better {
                best = Some((run.to_vec(), off));
            }
        }
    }
    best
}

/// The spellings the model heard in a person's recordings of `word` (`heard`, the tokens of each, from quickai-voice's
/// `spell`) that it may listen for too: in each, the run closest to the word's letters, kept when a few letters off at
/// most (a third of them) and nearly as long, so that a common phrase ("THE BEST" for "Sebastian") is not one. The
/// spelling it listens for already (`stock`, its tokens) and repeats are left out; the most heard come first. Each is a
/// keyword line as `Tokenizer::keyword_lines` makes them.
pub fn learnt_lines(word: &str, heard: &[Vec<String>], stock: &[String]) -> Vec<String> {
    let Some(text) = normalized(word) else {
        return Vec::new();
    };
    let target: String = text.chars().filter(|c| *c != ' ').collect();
    let n = target.chars().count();
    let most_off = (n / 3).max(1);
    let least_long = (n * 7).div_ceil(10);
    let mut counted: Vec<(Vec<String>, usize)> = Vec::new();
    for tokens in heard {
        let Some((run, off)) = closest_run(tokens, &target) else {
            continue;
        };
        if off > most_off
            || letters_of(&run).chars().count() < least_long
            || run.len() < 2
            || run == stock
        {
            continue;
        }
        match counted.iter_mut().find(|(r, _)| *r == run) {
            Some((_, k)) => *k += 1,
            None => counted.push((run, 1)),
        }
    }
    // the most heard first, then in the order heard
    counted.sort_by_key(|c| std::cmp::Reverse(c.1));
    counted
        .into_iter()
        .take(MOST_LEARNT)
        .map(|(run, _)| format!("{} :{BOOST} @{}\n", run.join(" "), text.replace(' ', "_")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    /// From what the model heard in recordings of "Sebastian" (2026-12-06, ten voices): spellings close to the word are
    /// learnt, the most heard first; a common phrase, a part of the word, and the spelling it has are not.
    #[test]
    fn spellings_close_to_the_word_are_learnt_and_common_phrases_are_not() {
        let stock = toks("▁SE B AS T IAN");
        let heard = [
            "▁SA B AS T IAN ▁WHAT ▁IS ▁THE ▁WE A THER",
            "▁SO ▁BA S TION",
            "▁THE ▁BE S T",
            "▁SA B AS",
            "▁SE B AS T IAN",
            "▁SA B AS T IAN",
            "▁AND",
        ]
        .map(toks);
        let lines = learnt_lines("Sebastian", &heard, &stock);
        assert_eq!(
            lines,
            vec![
                "▁SA B AS T IAN :1.5 @SEBASTIAN\n".to_string(),
                "▁SO ▁BA S TION :1.5 @SEBASTIAN\n".to_string(),
            ]
        );
        assert!(learnt_lines("Sebastian", &[], &stock).is_empty());
        assert_eq!(edits("SABASTIAN", "SEBASTIAN"), 1);
        assert_eq!(edits("THEBEST", "SEBASTIAN"), 6);
    }

    /// A model of a few pieces, as protocol buffers: what `bpe.model` holds, small.
    fn model(pieces: &[(&str, f32, u64)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (text, score, kind) in pieces {
            let mut p = vec![0x0a, text.len() as u8];
            p.extend(text.as_bytes());
            p.push(0x15);
            p.extend(score.to_le_bytes());
            p.extend([0x18, *kind as u8]);
            out.push(0x0a);
            out.push(p.len() as u8);
            out.extend(p);
        }
        // a field it does not read (the trainer's), which it skips
        out.extend([0x12, 0x02, 0x08, 0x01]);
        out
    }

    #[test]
    fn p3_i76_it_splits_a_word_as_sentencepiece_does_the_highest_scores_winning() {
        let t = Tokenizer::from_bytes(&model(&[
            ("<blk>", 0.0, 4),
            ("▁SE", -5.0, 1),
            ("B", -4.0, 1),
            ("AS", -6.0, 1),
            ("A", -3.0, 1),
            ("S", -3.0, 1),
            ("T", -3.5, 1),
            ("IAN", -7.0, 1),
            ("I", -3.0, 1),
            ("N", -3.0, 1),
            ("▁", -2.0, 1),
            ("E", -3.0, 1),
        ]))
        .unwrap();
        // AS (-6) beats A + S (-6.0): equal, the first found is kept; IAN (-7) beats I + A + N (-9)
        let split = t.split("SEBASTIAN").unwrap();
        assert_eq!(split.concat(), "▁SEBASTIAN");
        assert!(split.contains(&"IAN".to_string()), "{split:?}");
        assert_eq!(split[0], "▁SE");
        let lines = t.keyword_lines("Sebastian").unwrap();
        assert!(lines.starts_with("▁SE B "), "{lines}");
        assert!(lines.ends_with(" :1.5 @SEBASTIAN\n"), "{lines}");
        // a letter no piece has is said
        assert!(t.split("SEBASTIANZ").unwrap_err().contains('Z'));
    }

    /// With the real model (`QUICKAI_TEST_WAKE_MODEL`: the folder of `WAKE_MODEL`), the splits sentencepiece itself
    /// makes (sentencepiece 0.2.1 in Python, 2026-12-04). Without it, nothing is checked.
    #[test]
    fn it_splits_as_sentencepiece_does_with_the_real_model() {
        let Some(dir) = std::env::var_os("QUICKAI_TEST_WAKE_MODEL") else {
            return;
        };
        let t = Tokenizer::load(&std::path::Path::new(&dir).join("bpe.model")).unwrap();
        for (word, pieces) in [
            ("SEBASTIAN", "▁SE B AS T IAN"),
            ("OCTAVIA", "▁O C TA VI A"),
            ("MAXIMILIAN", "▁MA X IM IL IAN"),
            ("ALEXA", "▁A LE X A"),
            ("BARTHOLOMEW", "▁B AR T HO LO ME W"),
            ("HEY DREO", "▁HE Y ▁DR E O"),
            ("HEY ZEPHYR", "▁ Z E PH Y R"),
        ] {
            let got = t.split(word).unwrap().join(" ");
            let want = if word == "HEY ZEPHYR" {
                format!("▁HE Y {pieces}")
            } else {
                pieces.to_string()
            };
            assert_eq!(got, want, "{word}");
        }
    }

    #[test]
    fn a_wake_word_is_letters_of_some_length() {
        assert_eq!(
            normalized("  hey,  Sebastian!"),
            Some("HEY SEBASTIAN".into())
        );
        assert_eq!(normalized("O'Brien"), Some("O'BRIEN".into()));
        assert_eq!(normalized("Zoë"), None);
        assert!(unusable("Hi").is_some());
        assert!(unusable("").is_some());
        assert!(unusable("Sebastian").is_none());
        assert!(short("Kiko"));
        assert!(!short("Sebastian"));
        assert!(threshold(0.5, false) > threshold(1.0, false));
        assert!(threshold(0.5, true) > threshold(0.5, false));
    }

    /// C237: the ways the speech model wrote a person's recordings of the word are kept when they are not the word as
    /// it is accepted already, nor too short or long, nor only a lead-in; the most written first, each once.
    #[test]
    fn p3_i90_the_ways_whisper_wrote_the_word_are_kept_or_refused() {
        let texts: Vec<String> = [
            "Bastion.",
            "Sebastian.",
            "Sebastien!",
            "The best one.",
            "Bastion",
            "Okay.",
            "Hi.",
            "",
            "Sa",
            "This is far too long a sentence to be the word",
            "Sebastián.",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            written_spellings("Sebastian", &texts),
            vec!["bastion".to_string(), "the best one".into()],
            "“Sebastien” and “Sebastián” are accepted as the word already"
        );
        assert!(written_spellings("Sebastian", &[]).is_empty());
        let many: Vec<String> = (0..40).map(|k| format!("word{k:02}")).collect();
        assert_eq!(written_spellings("Sebastian", &many).len(), MOST_WRITTEN);
    }

    /// C237: what was written down begins with the word, or with a way the speech model wrote the person's recordings:
    /// whole words only, after a lead-in, the longest spelling first, and the rest of the sentence as it was written.
    #[test]
    fn what_was_written_may_begin_with_a_learnt_spelling() {
        let w = "Sebastian";
        let learnt = vec![
            "bastion".to_string(),
            "the best".into(),
            "the best one".into(),
        ];
        assert_eq!(
            after_wake_word_or("Bastion, what time is it?", w, &learnt).as_deref(),
            Some("what time is it?")
        );
        assert_eq!(
            after_wake_word_or("Hey Bastion. Set a timer, please.", w, &learnt).as_deref(),
            Some("Set a timer, please.")
        );
        // the longest first: "the best one", not "the best"
        assert_eq!(
            after_wake_word_or("The best one, what's the weather?", w, &learnt).as_deref(),
            Some("what's the weather?")
        );
        assert_eq!(
            after_wake_word_or("The best, what's the weather?", w, &learnt).as_deref(),
            Some("what's the weather?")
        );
        assert_eq!(
            after_wake_word_or("Bastion.", w, &learnt).as_deref(),
            Some("")
        );
        // whole words only
        assert_eq!(after_wake_word_or("Bastions are here", w, &learnt), None);
        assert_eq!(after_wake_word_or("The bestseller list", w, &learnt), None);
        // not in the middle of something said to someone else
        assert_eq!(
            after_wake_word_or("and then Bastion said hello", w, &learnt),
            None
        );
        // the word itself is still accepted, with nothing learnt or with spellings
        assert_eq!(
            after_wake_word_or("Sebastian, what time is it?", w, &[]).as_deref(),
            Some("what time is it?")
        );
        assert_eq!(
            after_wake_word_or("Sebastien. Set a timer.", w, &learnt).as_deref(),
            Some("Set a timer.")
        );
        assert_eq!(after_wake_word_or("Bastion, hi", w, &[]), None);
    }

    /// C237: the word said again because nothing happened, written as the time before (as the speech model wrote it on
    /// synthetic voices, 2026-12-12): its spelling is where the two begin alike, up to a mark or the end of either.
    #[test]
    fn the_word_said_again_is_written_as_before() {
        let s = |a: &str, b: &str| said_again(a, b);
        assert_eq!(
            s("It's a bastion.", "It's a bastion.").as_deref(),
            Some("it's a bastion")
        );
        // with the question the first time or the second, and with no comma before it
        assert_eq!(
            s("It's a bastion, what time is it?", "It's a bastion.").as_deref(),
            Some("it's a bastion")
        );
        assert_eq!(
            s("It's a bastion.", "It's a bastion what time is it").as_deref(),
            Some("it's a bastion")
        );
        // after a lead-in, on either side
        assert_eq!(
            s("Hey, it's a basket.", "It's a basket").as_deref(),
            Some("it's a basket")
        );
        // the spelling is accepted as the word's, and what follows it is the question
        let spelling = s("It's a bastion.", "It's a bastion, what time is it?").unwrap();
        assert_eq!(
            after_wake_word_or("It's a bastion, what time is it?", "Sebastian", &[spelling])
                .as_deref(),
            Some("what time is it?")
        );
        // written differently: a part of a phrase alike is not a spelling
        assert_eq!(s("It's a bastion.", "It's a basket."), None);
        assert_eq!(s("It's a bastion.", "Ita Batschen"), None);
        assert_eq!(s("The best one I think.", "The best is yet to come."), None);
        // only words said before the wake word, too few letters or too many, or nothing written
        assert_eq!(s("Okay.", "Okay."), None);
        assert_eq!(s("Oh, a.", "Oh, a."), None);
        assert_eq!(s("Hm.", "Hm."), None);
        assert_eq!(
            s(
                "Is there anybody out there listening?",
                "Is there anybody out there listening?"
            ),
            None
        );
        assert_eq!(s("", ""), None);
        assert_eq!(s("It's a bastion.", ""), None);
    }

    #[test]
    fn p3_i77_what_was_written_must_begin_with_the_wake_word() {
        let w = "Sebastian";
        assert_eq!(
            after_wake_word("Sebastian, what time is it?", w).as_deref(),
            Some("what time is it?")
        );
        assert_eq!(
            after_wake_word("Hey Sebastian what's the weather", w).as_deref(),
            Some("what's the weather")
        );
        // as a speech model writes a name it does not know well
        assert_eq!(
            after_wake_word("Sebastien. Set a timer.", w).as_deref(),
            Some("Set a timer.")
        );
        assert_eq!(after_wake_word("Sebastian.", w).as_deref(), Some(""));
        // the word in the middle of something said to someone else
        assert_eq!(after_wake_word("and then Sebastian said hello", w), None);
        assert_eq!(after_wake_word("Okay, so the keys are where?", w), None);
        // a word of two words, written with a comma between them
        assert_eq!(
            after_wake_word("Good, Morning. What is the time?", "Good Morning").as_deref(),
            Some("What is the time?")
        );
    }
}
