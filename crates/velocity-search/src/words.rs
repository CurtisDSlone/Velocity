//! Text as the words that are scored. A question and a source file are taken apart the same way.
//!
//! An identifier counts as its parts and as itself, so `ContextFitter`, `context_fitter` and
//! "context fitter" meet. Only plurals are folded. "ing" and "ed" stay, because code is full of
//! words that end that way: a "string" is not a "str".
// file-kw: tokenizer stemming camelcase snake_case split

/// Calls `each` with every word of a text, in order.
pub(crate) fn each(text: &str, mut each: impl FnMut(&str)) {
    let (mut part, mut whole) = (String::new(), String::new());
    for run in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if run.is_empty() {
            continue;
        }
        whole.clear();
        let mut parts = 0;
        for piece in run.split('_').filter(|piece| !piece.is_empty()) {
            let mut start = 0;
            let mut before: Option<char> = None;
            let mut chars = piece.char_indices().peekable();
            while let Some((at, c)) = chars.next() {
                let next_is_lower = chars.peek().is_some_and(|(_, next)| next.is_lowercase());
                let turns = before.is_some_and(|before| {
                    c.is_uppercase() && (!before.is_uppercase() || next_is_lower)
                });
                if turns {
                    parts += usize::from(emit(&piece[start..at], &mut part, &mut each));
                    start = at;
                }
                before = Some(c);
            }
            parts += usize::from(emit(&piece[start..], &mut part, &mut each));
            whole.extend(piece.chars().flat_map(char::to_lowercase));
        }
        if parts > 1 {
            each(stem(&whole));
        }
    }
}

/// One part of an identifier, when it is long enough to mean something.
fn emit(text: &str, held: &mut String, each: &mut impl FnMut(&str)) -> bool {
    if text.chars().nth(1).is_none() {
        return false;
    }
    held.clear();
    held.extend(text.chars().flat_map(char::to_lowercase));
    each(stem(held));
    true
}

/// A word without the ending that makes it a plural. The final `e` of "case", "cache" and "size"
/// goes too, or "cases" and "case" would not meet.
fn stem(word: &str) -> &str {
    if !word.is_ascii() || word.len() < 4 {
        return word;
    }
    let ends = |with: &[&str]| with.iter().any(|ending| word.ends_with(ending));
    let one = match word.ends_with('s') && !ends(&["ss", "us", "is"]) {
        true => &word[..word.len() - 1],
        false => word,
    };
    // "policies" and "policy" meet at "polic".
    if one.len() > 4
        && let Some(short) = one.strip_suffix("ie").or_else(|| one.strip_suffix('y'))
    {
        return short;
    }
    let soft = ["se", "xe", "ze", "che", "she"];
    match one.len() > 3 && soft.iter().any(|ending| one.ends_with(ending)) {
        true => &one[..one.len() - 1],
        false => one,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        each(text, |word| found.push(word.to_string()));
        found
    }

    #[test]
    fn an_identifier_is_its_parts_and_itself() {
        assert_eq!(all("ContextFitter"), ["context", "fitter", "contextfitter"]);
        assert_eq!(
            all("context_fitter"),
            ["context", "fitter", "contextfitter"]
        );
        assert_eq!(all("HTTPServer x"), ["http", "server", "httpserver"]);
        assert_eq!(all("mail.send.v1"), ["mail", "send", "v1"]);
        assert_eq!(all("Größe"), ["größe"]);
    }

    #[test]
    fn a_plural_meets_its_singular_and_nothing_else_is_folded() {
        for (many, one) in [
            ("cases", "case"),
            ("caches", "cache"),
            ("policies", "policy"),
            ("classes", "class"),
            ("files", "file"),
            ("matches", "match"),
            ("boxes", "box"),
            ("uses", "use"),
        ] {
            assert_eq!(stem(many), stem(one), "{many}");
        }
        for (one, other) in [("string", "str"), ("status", "statu"), ("note", "not")] {
            assert_ne!(stem(one), stem(other));
        }
    }
}
