//! LanguageTool's base word tokenizer, ported from `WordTokenizer` (v6.8,
//! `languagetool-core/src/main/java/org/languagetool/tokenizers/WordTokenizer.java`), which German
//! (`GermanWordTokenizer`) extends only by two more splitting characters.
//!
//! - The sentence is cut at every character of `TOKENIZING_CHARACTERS` (lines 75-87), each of which
//!   is a token of its own (`StringTokenizer(text, chars, true)`, lines 115-121). Everything between
//!   two of them is one token, so hyphens, digits, `°` and `%` stay inside words ("E-Mail",
//!   "YouTube-Chanel", "-25"), while apostrophes split ("gibt's" is "gibt" + `'` + "s").
//! - E-mail addresses are joined back into one token (`joinEMails`, lines 140-167), then URLs
//!   (`joinUrls` and its helpers, lines 170-249).
//!
//! Whitespace tokens take part in URL joining (a URL ends before whitespace) and are dropped
//! afterwards, as everywhere in this engine.

use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use rlt_core::Token;

/// `WordTokenizer.TOKENIZING_CHARACTERS` (lines 75-87).
const TOKENIZING_CHARACTERS: &str = concat!(
    "\u{0020}\u{00A0}\u{115f}\u{1160}\u{1680}",
    "\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}",
    "\u{2008}\u{2009}\u{200A}\u{200B}\u{200c}\u{200d}\u{200e}\u{200f}",
    "\u{2028}\u{2029}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{202f}",
    "\u{205F}\u{2060}\u{2061}\u{2062}\u{2063}\u{206A}\u{206b}\u{206c}\u{206d}",
    "\u{206E}\u{206F}\u{3000}\u{3164}\u{feff}\u{ffa0}\u{fff9}\u{fffa}\u{fffb}",
    "¦‖∣|,.;()[]{}=*#∗+×·÷<>!?:~/\\\"'«»„”“‘’`´‛′›‹…¿¡‼⁇⁈⁉™®\u{203d}\u{00B6}\u{FFEB}\u{2E2E}",
    "\u{2012}\u{2013}\u{2014}\u{2015}",
    "\u{2500}\u{3161}\u{2713}",
    "\u{25CF}\u{25CB}\u{25C6}\u{27A2}\u{25A0}\u{25A1}\u{2605}\u{274F}\u{2794}\u{21B5}\u{2756}\u{25AA}\u{2751}\u{2022}",
    "\u{2B9A}\u{2265}\u{2192}\u{21FE}\u{21C9}\u{21D2}\u{21E8}\u{21DB}",
    "\u{00b9}\u{00b2}\u{00b3}\u{2070}\u{2071}\u{2074}\u{2075}\u{2076}\u{2077}\u{2078}\u{2079}",
    "\t\n\r\u{000B}",
);

/// `PROTOCOLS` (line 44).
const PROTOCOLS: [&str; 3] = ["http", "https", "ftp"];

/// `URL_CHARS` (line 45). `$-_` is a range in the Java pattern, `$` (U+0024) to `_` (U+005F), and
/// is kept as one.
static URL_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-ZÄÖÜäöü0-9/%$-_.+!*'(),?#~]+$").expect("valid regex"));

/// `DOMAIN_CHARS` (line 46).
static DOMAIN_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9-]+$").expect("valid regex"));

/// `E_MAIL` (line 48); its look-behind needs a backtracking engine.
static E_MAIL: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"(?<!:)@?\b[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@((\[[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}\])|(([a-zA-Z\-0-9]+\.)+[a-zA-Z]{2,}))\b",
    )
    .expect("valid regex")
});

/// `NO_PROTOCOL_URL` (line 46), matched against a whole token.
static NO_PROTOCOL_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([a-zA-Z0-9][a-zA-Z0-9-]+\.)?([a-zA-Z0-9][a-zA-Z0-9-]+)\.([a-zA-Z0-9][a-zA-Z0-9-]+)/[^\n\r\x{85}\x{2028}\x{2029}]*$")
        .expect("valid regex")
});

/// `E_MAIL` against a whole token.
static WHOLE_E_MAIL: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(&format!("^(?:{})$", E_MAIL.as_str())).expect("valid regex"));

/// `WordTokenizer.isUrl` (lines 100-107).
pub(crate) fn is_url(token: &str) -> bool {
    let protocol = |p: &&str| token.strip_prefix(*p).is_some_and(|r| r.starts_with("://"));
    PROTOCOLS.iter().any(protocol) || token.starts_with("www.") || NO_PROTOCOL_URL.is_match(token)
}

/// `WordTokenizer.isEMail` (lines 112-114).
pub(crate) fn is_email(token: &str) -> bool {
    WHOLE_E_MAIL.is_match(token).unwrap_or(false)
}

/// A token as a byte range of the sentence.
pub(crate) type Piece = (usize, usize);

/// Tokenize one sentence as LT's `WordTokenizer.tokenize` does, with `extra` added to the splitting
/// characters (`"_‚"` for German), appending non-whitespace tokens with spans offset by `base`.
pub fn tokenize(sentence: &str, base: usize, extra: &str, out: &mut Vec<Token>) {
    let pieces = join_emails_and_urls(sentence, split(sentence, extra));
    out.extend(pieces.map(|(s, e)| super::make_token(sentence, s, e, base)));
}

/// `joinEMailsAndUrls` (lines 129-131), then without the whitespace.
pub(crate) fn join_emails_and_urls(
    sentence: &str,
    pieces: Vec<Piece>,
) -> impl Iterator<Item = Piece> {
    let pieces = join_urls(sentence, &join_emails(sentence, pieces));
    let is_word = |&(s, e): &Piece| !sentence[s..e].chars().all(char::is_whitespace);
    pieces.into_iter().filter(is_word)
}

/// `StringTokenizer(text, chars, true)`: maximal runs of non-splitting characters, and each
/// splitting character on its own.
fn split(sentence: &str, extra: &str) -> Vec<Piece> {
    let is_split = |c: char| TOKENIZING_CHARACTERS.contains(c) || extra.contains(c);
    let mut pieces = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in sentence.char_indices() {
        if is_split(c) {
            if let Some(s) = start.take() {
                pieces.push((s, i));
            }
            pieces.push((i, i + c.len_utf8()));
        } else {
            start.get_or_insert(i);
        }
    }
    if let Some(s) = start {
        pieces.push((s, sentence.len()));
    }
    pieces
}

/// `joinEMails` (lines 140-167): each e-mail match in the sentence replaces the pieces it covers by
/// one, starting at the piece where the match starts. Pieces are contiguous here, as in the Java,
/// where the joined list's text is the sentence itself.
fn join_emails(sentence: &str, pieces: Vec<Piece>) -> Vec<Piece> {
    if !sentence.contains('@') {
        return pieces;
    }
    let matches: Vec<Piece> = E_MAIL
        .find_iter(sentence)
        .map_while(Result::ok)
        .map(|m| (m.start(), m.end()))
        .collect();
    if matches.is_empty() {
        return pieces;
    }
    let mut out = Vec::with_capacity(pieces.len());
    let mut idx = 0;
    let mut pos = 0;
    for &(start, end) in &matches {
        while pos < end && idx < pieces.len() {
            if pos < start {
                out.push(pieces[idx]);
            } else if pos == start {
                out.push((start, end));
            }
            pos += pieces[idx].1 - pieces[idx].0;
            idx += 1;
        }
    }
    if pos < sentence.len() {
        out.extend_from_slice(&pieces[idx..]);
    }
    out
}

/// `joinUrls` (lines 170-196).
fn join_urls(sentence: &str, pieces: &[Piece]) -> Vec<Piece> {
    let text: Vec<&str> = pieces.iter().map(|&(s, e)| &sentence[s..e]).collect();
    let mut out = Vec::with_capacity(pieces.len());
    let mut url: Option<Piece> = None;
    let mut url_quote: Option<&str> = None;
    for (i, &piece) in pieces.iter().enumerate() {
        if url.is_none() && url_starts_at(i, &text) {
            url_quote = i.checked_sub(1).map(|p| text[p]);
            url = Some(piece);
        } else if let Some(u) = url {
            if url_ends_at(i, &text, url_quote) {
                out.push(u);
                out.push(piece);
                url = None;
                url_quote = None;
            } else {
                url = Some((u.0, piece.1));
            }
        } else {
            out.push(piece);
        }
    }
    out.extend(url);
    out
}

/// `urlStartsAt` (lines 198-229).
fn url_starts_at(i: usize, l: &[&str]) -> bool {
    let token = l[i];
    let domain = |t: &str| DOMAIN_CHARS.is_match(t);
    if PROTOCOLS.contains(&token)
        && l.len() > i + 3
        && l[i + 1] == ":"
        && l[i + 2] == "/"
        && l[i + 3] == "/"
    {
        return true;
    }
    if l.len() > i + 1 && token == "www" && l[i + 1] == "." {
        return true;
    }
    if l.len() > i + 3 && l[i + 1] == "." && l[i + 3] == "/" && domain(token) && domain(l[i + 2]) {
        return true;
    }
    l.len() > i + 5
        && l[i + 1] == "."
        && l[i + 3] == "."
        && l[i + 5] == "/"
        && domain(token)
        && domain(l[i + 2])
        && domain(l[i + 4])
}

/// `urlEndsAt` (lines 235-251).
fn url_ends_at(i: usize, l: &[&str], url_quote: Option<&str>) -> bool {
    let token = l[i];
    let is_ws = |t: &str| t.chars().all(char::is_whitespace);
    if is_ws(token) || token == ")" || token == "]" {
        return true;
    }
    let url_chars = URL_CHARS.is_match(token);
    if let Some(&next) = l.get(i + 1) {
        let next_closes =
            is_ws(next) || ["\"", "»", "«", "‘", "’", "“", "”", "'", "."].contains(&next);
        let token_closes =
            [".", ",", ";", ":", "!", "?"].contains(&token) || Some(token) == url_quote;
        (next_closes && token_closes) || !url_chars
    } else {
        !url_chars || token == "." || Some(token) == url_quote
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str, extra: &str) -> Vec<String> {
        let mut out = Vec::new();
        tokenize(s, 0, extra, &mut out);
        out.into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn hyphens_stay_inside_words_and_listed_characters_split() {
        assert_eq!(
            toks("Die E-Mail kostet -25 US-Doller, gibt's 30°C?", "_‚"),
            [
                "Die",
                "E-Mail",
                "kostet",
                "-25",
                "US-Doller",
                ",",
                "gibt",
                "'",
                "s",
                "30°C",
                "?"
            ]
        );
    }

    #[test]
    fn german_extra_characters_split() {
        assert_eq!(toks("a_b ‚c", "_‚"), ["a", "_", "b", "‚", "c"]);
        assert_eq!(toks("a_b", ""), ["a_b"]);
    }

    #[test]
    fn emails_and_urls_are_joined() {
        assert_eq!(
            toks(
                "Schreib an foo.bar@example.com oder https://example.org/a?b=1 jetzt.",
                ""
            ),
            [
                "Schreib",
                "an",
                "foo.bar@example.com",
                "oder",
                "https://example.org/a?b=1",
                "jetzt",
                "."
            ]
        );
        assert_eq!(
            toks("Siehe www.example.org.", ""),
            ["Siehe", "www.example.org", "."]
        );
        // No protocol, no www: a domain followed by a slash.
        assert_eq!(
            toks("Auf example.org/x steht es", ""),
            ["Auf", "example.org/x", "steht", "es"]
        );
        // A domain without a slash is not a URL.
        assert_eq!(
            toks("example.org steht", ""),
            ["example", ".", "org", "steht"]
        );
    }

    #[test]
    fn spans_point_at_the_source() {
        let mut out = Vec::new();
        tokenize("ab ‚c", 10, "_‚", &mut out);
        let spans: Vec<(usize, usize)> = out.iter().map(|t| (t.span.start, t.span.end)).collect();
        assert_eq!(spans, [(10, 12), (13, 16), (16, 17)]);
    }
}
