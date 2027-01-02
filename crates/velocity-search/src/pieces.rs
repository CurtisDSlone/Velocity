//! Takes a file apart into the pieces a search can answer with: the file itself, each thing it
//! declares, and the stretches between that declare nothing.
//!
//! No language is parsed. What is read is what languages share: a declaration starts with a word
//! such as `fn`, `def` or `class`, or is a name with parentheses and a body; its comment is above
//! it; and it ends where its brace closes or the indentation returns. A language that has none of
//! this is cut at its blank lines, so every line of every file is in some piece.
// file-kw: parser chunking symbols functions language detection outline

/// What a file holds, by its name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Code,
    /// Prose: Markdown, HTML and their like.
    Docs,
    /// Made by a program or read by one: JSON, lock files, drawings, and files of very long lines.
    Data,
}

const DOCS: &[&str] = &[
    "md", "markdown", "mdx", "rst", "adoc", "txt", "org", "tex", "html", "htm",
];
const DATA: &[&str] = &[
    "json", "jsonl", "ndjson", "lock", "svg", "csv", "tsv", "map", "sum", "log", "ipynb", "snap",
    "patch", "diff", "xml", "plist",
];
/// A file whose lines are longer than this on average was not written by hand.
const LONG: usize = 200;

pub(crate) fn kind(path: &str, text: &str) -> Kind {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let is = |known: &[&str]| known.iter().any(|one| extension.eq_ignore_ascii_case(one));
    if is(DATA) || text.len() / (text.lines().count().max(1)) > LONG && !is(DOCS) {
        Kind::Data
    } else if is(DOCS) {
        Kind::Docs
    } else {
        Kind::Code
    }
}

/// One answer a search can give.
#[derive(Debug, Default)]
pub(crate) struct Piece<'a> {
    /// Its first and last line, counted from 1. For a file, the lines that introduce it.
    pub first: usize,
    pub last: usize,
    /// The word that declares it, such as `fn`. Empty for a stretch of lines.
    pub what: String,
    pub name: String,
    /// The words an author put after `kw:` or `file-kw:`.
    pub marked: Vec<&'a str>,
    /// Its comment, a line at a time.
    pub said: Vec<&'a str>,
    /// The line that declares it, and any attribute or decorator.
    pub head: Vec<&'a str>,
    /// The lines that are its own: a class leaves out its methods.
    pub body: Vec<&'a str>,
    /// What it is declared in, such as the class of a method.
    pub within: String,
    pub test: bool,
}

/// Words that may stand before the one that declares.
const BEFORE: &[&str] = &[
    "pub",
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "final",
    "abstract",
    "async",
    "export",
    "default",
    "const",
    "unsafe",
    "extern",
    "override",
    "virtual",
    "sealed",
    "partial",
    "readonly",
    "inline",
    "local",
    "declare",
    "open",
    "data",
    "suspend",
    "fileprivate",
    "mutating",
    "create",
    "or",
    "replace",
    "temporary",
    "case",
    "native",
    "synchronized",
    "constexpr",
    "ref",
    "required",
    "noncopyable",
    "indirect",
    "friend",
    "explicit",
];
/// Words that declare something with more declarations inside.
const HOLDS: &[&str] = &[
    "class",
    "struct",
    "interface",
    "trait",
    "enum",
    "union",
    "record",
    "impl",
    "extension",
    "protocol",
    "object",
    "module",
    "mod",
    "namespace",
    "defmodule",
    "instance",
    "contract",
    "actor",
    "service",
];
/// Words that declare something with a body of its own.
const DOES: &[&str] = &[
    "fn",
    "func",
    "function",
    "fun",
    "def",
    "defp",
    "defn",
    "defun",
    "define",
    "defmacro",
    "sub",
    "proc",
    "procedure",
    "method",
    "macro_rules!",
    "macro",
    "type",
    "typedef",
    "typealias",
    "table",
    "view",
    "trigger",
    "resource",
    "variable",
    "provider",
    "message",
    "rpc",
    "theorem",
    "lemma",
];
/// Words that declare a value. They count only where nothing encloses them.
const VALUE: &[&str] = &["const", "static", "let", "var", "val", "#define"];
/// Words that take parentheses and a brace and declare nothing.
pub(crate) const CONTROL: &[&str] = &[
    "func", "function", "fn", "defer", "go", "select", "range", "where", "if", "for", "while",
    "switch", "catch", "else", "return", "do", "try", "match", "when", "loop", "with", "using",
    "lock", "foreach", "elif", "elseif", "until", "unless", "case", "new", "throw", "await",
    "yield", "assert", "in", "not", "and", "or", "print", "echo", "use", "import", "super",
];

fn indent(line: &str) -> usize {
    let blank = line.chars().take_while(|c| c.is_whitespace());
    blank.map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// What a line says when all of it is a comment.
fn comment(line: &str) -> Option<&str> {
    let line = line.trim();
    for mark in [
        "///", "//!", "//", "/**", "/*", "<!--", "{-", "(*", ";;", "--[[",
    ] {
        if let Some(said) = line.strip_prefix(mark) {
            let said = said.trim_start_matches(['/', '*', ';']);
            let ends = ["*/", "-->", "-}", "*)"];
            let said = ends
                .iter()
                .fold(said, |said, end| said.trim_end().trim_end_matches(end));
            return Some(said.trim());
        }
    }
    // These marks mean other things when something follows them at once: `#[test]`, `*pointer`.
    for mark in ["#", "*", "--", ";", "%", "'"] {
        if let Some(said) = line.strip_prefix(mark) {
            let said = said.trim_start_matches(['#', '*', '%']);
            if said.is_empty() || said.starts_with([' ', '\t', '!']) {
                return Some(said.trim_start_matches('!').trim());
            }
            if mark == "*" && said.starts_with('/') {
                return Some("");
            }
        }
    }
    None
}

/// The words after a marker, when the comment is one.
fn marker<'a>(said: &'a str, mark: &str) -> Option<&'a str> {
    said.strip_prefix(mark).map(str::trim)
}

/// Whether a line is an attribute or decorator and nothing else.
fn attribute(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("#[") || line.starts_with('@') || line.starts_with('[') && line.ends_with(']')
}

/// The name at the start of a text, with the marks around it taken off.
fn name(text: &str) -> &str {
    let text = text.trim_start_matches([' ', '\t', '"', '\'', '`', '(', '*', '&', '$']);
    let ends = |c: char| !(c.is_alphanumeric() || "_-.:!?'$".contains(c));
    let end = text.find(ends).unwrap_or(text.len());
    text[..end].trim_end_matches([':', '.', '-', '\''])
}

/// What a line declares and under which word, if it declares something.
fn declared(lines: &[&str], at: usize, outermost: bool) -> Option<(String, String)> {
    let line = lines[at].trim();
    let mut rest = line.trim_start_matches('(');
    loop {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || "_!#".contains(c)));
        let end = end.unwrap_or(rest.len());
        let word = rest[..end].to_lowercase();
        if word.is_empty() {
            return None;
        }
        let after = rest[end..].trim_start();
        // A word that only starts like one, such as `type:` or `class=`, declares nothing.
        let stands =
            rest[end..].starts_with([' ', '\t', '<', '(']) && !after.starts_with(['=', ':']);
        let is = |known: &[&str]| known.contains(&word.as_str());
        if stands && (is(HOLDS) || is(DOES)) {
            // `impl<T> Trait for Type {` and `func (b *Buffer) Add(` put something first.
            let mut named = after;
            if word == "impl" || word == "instance" || word == "extension" {
                let named = past(after, '<', '>')
                    .split(['{', '\n'])
                    .next()
                    .unwrap_or(after);
                let named = named.split(" where ").next().unwrap_or(named).trim();
                return (!named.is_empty()).then(|| (word, named.to_string()));
            }
            if word == "func" {
                named = past(named, '(', ')');
            }
            if ["enum", "namespace", "type"].contains(&word.as_str()) {
                let inner = named
                    .strip_prefix("class ")
                    .or_else(|| named.strip_prefix("struct "));
                named = inner.unwrap_or(named);
            }
            // `mod files;` and `namespace Mail;` only say where things are.
            if ["mod", "namespace"].contains(&word.as_str()) && line.ends_with(';') {
                return None;
            }
            let named = name(named);
            return (!named.is_empty()).then(|| (word, named.to_string()));
        }
        if is(BEFORE) && (word != "const" || continues(after)) {
            // `pub(crate)` and `extern "C"`.
            let mut next = past(after, '(', ')');
            if word == "extern" {
                next = past_quoted(next);
            }
            if next.len() < rest.len() && !next.is_empty() {
                rest = next;
                continue;
            }
            return None;
        }
        if stands && is(VALUE) {
            let named = name(after.strip_prefix("mut ").unwrap_or(after));
            return (outermost && !named.is_empty()).then(|| (word, named.to_string()));
        }
        return called(lines, at, rest);
    }
}

/// Whether what follows `const` is the rest of a longer declaration and not a value's name.
fn continues(after: &str) -> bool {
    let word = after.split_whitespace().next().unwrap_or("");
    [BEFORE, HOLDS, DOES]
        .iter()
        .any(|known| known.contains(&word))
}

/// The type in `func (b *Buffer) Add(`, which a Go method has before its name.
fn receiver(line: &str) -> Option<String> {
    let (inside, _) = line.strip_prefix("func (")?.split_once(')')?;
    let kind = inside.split_whitespace().last()?.trim_start_matches('*');
    let kind = kind.split('[').next().unwrap_or(kind);
    (!kind.is_empty()).then(|| kind.to_string())
}

/// A text without the bracketed part it starts with.
fn past(text: &str, open: char, close: char) -> &str {
    if !text.starts_with(open) {
        return text;
    }
    let mut depth = 0;
    for (at, c) in text.char_indices() {
        depth += i32::from(c == open) - i32::from(c == close);
        if depth == 0 {
            return text[at + c.len_utf8()..].trim_start();
        }
    }
    text
}

fn past_quoted(text: &str) -> &str {
    let quoted = text.strip_prefix('"').and_then(|text| text.split_once('"'));
    quoted.map_or(text, |(_, after)| after.trim_start())
}

/// A name, parentheses and a body, with no word that declares: C, Java, a method in JavaScript, a
/// function in a shell script.
fn called(lines: &[&str], at: usize, rest: &str) -> Option<(String, String)> {
    let open = rest.find('(')?;
    let before = rest[..open].trim_end();
    if before.contains(['=', '"', '\'', '{', '}', ';', ',', '|', '!'])
        || before.ends_with(['.', '>'])
    {
        return None;
    }
    let first = before.split_whitespace().next()?;
    if CONTROL.contains(&first) {
        return None;
    }
    let named = before.rsplit([' ', '*', '&', '\t']).next()?;
    let good = |c: char| c.is_alphanumeric() || "_:~$#?.-".contains(c);
    if named.is_empty()
        || named.contains("->")
        || !named.chars().all(good)
        || CONTROL.contains(&named)
    {
        return None;
    }
    // The body has to follow the parentheses, on that line or soon after.
    let mut depth = 0;
    let mut closed = false;
    for (line, text) in lines[at..].iter().take(14).enumerate() {
        let text = if line == 0 {
            &rest[open..]
        } else {
            text.trim()
        };
        if text.contains("=>") || text.contains("function") {
            return None;
        }
        for c in text.chars() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    closed = depth == 0;
                }
                '{' if closed => return Some((String::new(), named.to_string())),
                ';' | '}' | '=' | ',' | '?' | '.' if closed => return None,
                _ => (),
            }
        }
        if closed
            && line > 0
            && !text.ends_with([')', '{'])
            && !text.is_empty()
            && indent(lines[at]) > 0
        {
            return None;
        }
    }
    None
}

/// The last line of what is declared at `at`.
fn end(lines: &[&str], at: usize) -> usize {
    let edge = indent(lines[at]);
    let closes = |line: &str| line.trim_start().starts_with(['}', ')', ']', '>']);
    let ends = |line: &str| {
        let word = line.trim().trim_end_matches([';', ',', ')']);
        ["end", "done", "fi", "esac"].contains(&word)
    };
    let mut braced = false;
    let mut last = at;
    for (line, text) in lines.iter().enumerate().skip(at).take(40) {
        let text = text.trim_end();
        if text.is_empty() {
            continue;
        }
        if line > at && indent(text) <= edge && ends(text) {
            return line;
        }
        if line > at && indent(text) <= edge && !closes(text) {
            let goes_on = ["{", "where", "->", ":"]
                .iter()
                .any(|start| text.trim_start().starts_with(start));
            if !goes_on {
                return last;
            }
        }
        last = line;
        let opened = text.matches('{').count();
        if opened > 0 && opened == text.matches('}').count() && text.ends_with(['}', ';', ','])
            || text.ends_with(';')
        {
            return line;
        }
        if text.ends_with('{') || text.trim_start().starts_with('{') {
            braced = true;
            break;
        }
        if text.ends_with(':') {
            break;
        }
    }
    if braced {
        // By the brace and not the indentation: a string may hold lines that start at the edge.
        let closing = |line: &&str| indent(line) == edge && line.trim_start().starts_with('}');
        if let Some(found) = lines[at + 1..].iter().position(closing) {
            return at + 1 + found;
        }
    }
    let mut last = at;
    for (line, text) in lines.iter().enumerate().skip(at + 1) {
        if text.trim().is_empty() {
            continue;
        }
        if indent(text) <= edge {
            return if closes(text) || ends(text) {
                line
            } else {
                last
            };
        }
        last = line;
    }
    last
}

/// The first line of the comment and the attributes above a declaration.
fn above(lines: &[&str], at: usize, floor: usize) -> usize {
    let mut first = at;
    while first > floor {
        let line = lines[first - 1];
        if comment(line).is_some() || attribute(line) {
            first -= 1;
            continue;
        }
        // The end of something that started higher up: an attribute or a block comment.
        let text = line.trim();
        let start = match () {
            () if text.ends_with("*/") => "/*",
            () if text.ends_with(")]") => "#[",
            () if text == ")" || text == "})" => "@",
            () => break,
        };
        let from = first.saturating_sub(40).max(floor);
        match (from..first - 1)
            .rev()
            .find(|line| lines[*line].trim().starts_with(start))
        {
            Some(found) => first = found,
            None => break,
        }
    }
    first
}

/// The text between triple quotes that starts at a line, which Python puts inside what it is about.
fn quoted<'a>(lines: &[&'a str], at: usize) -> Option<(Vec<&'a str>, usize)> {
    let line = lines.get(at)?.trim();
    let mark = ["\"\"\"", "'''"]
        .into_iter()
        .find(|mark| line.starts_with(mark))?;
    let first = &line[3..];
    if let Some((said, _)) = first.split_once(mark) {
        return Some((vec![said.trim()], at));
    }
    let mut said = vec![first.trim()];
    for (line, text) in lines.iter().enumerate().skip(at + 1) {
        if let Some((text, _)) = text.split_once(mark) {
            said.push(text.trim());
            return Some((said, line));
        }
        said.push(text.trim());
    }
    None
}

fn is_test(path: &str) -> bool {
    let path = path.to_lowercase();
    let mut parts = path.split('/').rev();
    let file = parts.next().unwrap_or("");
    let stem = file.split('.').next().unwrap_or("");
    let folders = [
        "test",
        "tests",
        "spec",
        "specs",
        "__tests__",
        "testing",
        "testdata",
        "fixtures",
    ];
    ["test", "tests", "testing", "conftest"].contains(&stem)
        || stem.starts_with("test_")
        || ["_test", "_tests", "_spec"]
            .iter()
            .any(|end| stem.ends_with(end))
        || file.contains(".test.")
        || file.contains(".spec.")
        || parts.any(|part| folders.contains(&part))
}

/// Puts a comment into a piece: what it says, and the words it marks.
fn say<'a>(piece: &mut Piece<'a>, said: &'a str, mark: &str) {
    match marker(said, mark) {
        Some(words) => piece.marked.push(words),
        None if marker(said, "file-kw:").is_some() || marker(said, "kw:").is_some() => (),
        None => piece.said.push(said),
    }
}

/// Every piece of a file, the file itself first.
pub(crate) fn pieces<'a>(path: &str, text: &'a str, kind: Kind) -> Vec<Piece<'a>> {
    let lines: Vec<&str> = text.lines().collect();
    let test = is_test(path);
    let mut file = Piece {
        first: 1,
        last: 1,
        what: "file".into(),
        name: path.rsplit('/').next().unwrap_or(path).to_string(),
        test,
        ..Piece::default()
    };
    for line in lines.iter().take(60) {
        if let Some(words) = comment(line).and_then(|said| marker(said, "file-kw:")) {
            file.marked.push(words);
        }
    }
    let mut found = match kind {
        Kind::Docs => headings(&lines),
        Kind::Code => declarations(&lines, &mut file, test),
        Kind::Data => Vec::new(),
    };
    let owned: Vec<(usize, usize)> = found
        .iter()
        .map(|piece| (piece.first, piece.last))
        .collect();
    stretches(&lines, file.last, &owned, test, &mut found);
    found.insert(0, file);
    found
}

/// A piece for each heading of a text, with what is below it.
fn headings<'a>(lines: &[&'a str]) -> Vec<Piece<'a>> {
    let mut found: Vec<Piece> = Vec::new();
    let mut fenced = false;
    for (at, line) in lines.iter().enumerate() {
        let text = line.trim_start();
        fenced ^= text.starts_with("```") || text.starts_with("~~~");
        let title = line.trim_start_matches(['#', '=']);
        let depth = line.len() - title.len();
        if !fenced && (1..=6).contains(&depth) && title.starts_with(' ') {
            found.push(Piece {
                first: at + 1,
                last: at + 1,
                what: "section".into(),
                name: title.trim().to_string(),
                ..Piece::default()
            });
        } else if let Some(piece) = found.last_mut()
            && !text.is_empty()
        {
            piece.last = at + 1;
            piece.body.push(line);
        }
    }
    found
}

/// A piece for each declaration. Reads what introduces the file into `file` on the way.
fn declarations<'a>(lines: &[&'a str], file: &mut Piece<'a>, test: bool) -> Vec<Piece<'a>> {
    let mut found: Vec<Piece> = Vec::new();
    // What encloses the line being read: where it ends, and which piece it is.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut at = introduction(lines, file);
    let mut floor = at;
    while at < lines.len() {
        let line = lines[at];
        while open.last().is_some_and(|(last, _)| at > *last) {
            open.pop();
        }
        if line.trim().is_empty()
            || comment(line).is_some()
            || attribute(line) && !line.contains(' ')
        {
            at += 1;
            continue;
        }
        let Some((what, name)) = declared(lines, at, open.is_empty() && indent(line) == 0) else {
            if let Some((_, holder)) = open.last() {
                found[*holder].body.push(line);
            }
            at += 1;
            continue;
        };
        let last = end(lines, at);
        let first = above(lines, at, floor);
        let holder = open.last().map(|(_, holder)| &found[*holder]);
        let named_test = |name: &str| ["test", "tests"].contains(&name.to_lowercase().as_str());
        let mut piece = Piece {
            first: first + 1,
            last: last + 1,
            test: test
                || named_test(&name)
                || holder.is_some_and(|holder| holder.test)
                || lines[first..at]
                    .iter()
                    .any(|line| attribute(line) && line.to_lowercase().contains("test")),
            within: holder
                .map(|holder| holder.name.clone())
                .or_else(|| receiver(line))
                .unwrap_or_default(),
            what,
            name,
            ..Piece::default()
        };
        for line in &lines[first..at] {
            match comment(line) {
                Some(said) => say(&mut piece, said, "kw:"),
                None => piece.head.push(line),
            }
        }
        piece.head.push(line);
        let holds = HOLDS.contains(&piece.what.as_str()) && last > at;
        let mut next = at + 1;
        // Below the line that ends the signature, which may be a few lines down.
        let signed = (at..=last.min(at + 15)).find(|line| lines[*line].trim_end().ends_with(':'));
        if let Some((said, after)) = quoted(lines, signed.unwrap_or(at) + 1) {
            said.into_iter()
                .for_each(|said| say(&mut piece, said, "kw:"));
            next = after + 1;
        }
        if !holds {
            piece
                .body
                .extend(lines.get(next..=last).unwrap_or_default());
            next = last + 1;
        }
        found.push(piece);
        if holds {
            open.push((last, found.len() - 1));
        }
        floor = next;
        at = next;
    }
    found
}

/// Reads the comment at the top of a file that is about the file. Returns the line after it.
fn introduction<'a>(lines: &[&'a str], file: &mut Piece<'a>) -> usize {
    let mut at = 0;
    loop {
        while lines
            .get(at)
            .is_some_and(|line| line.trim().is_empty() || line.starts_with("#!/"))
        {
            at += 1;
        }
        let first = at;
        let (said, after) = match quoted(lines, at) {
            Some((said, last)) => (said, last + 1),
            None => {
                let mut said = Vec::new();
                let mut block = false;
                while let Some(line) = lines.get(at) {
                    let text = line.trim();
                    block |= text.starts_with("/*");
                    match comment(line) {
                        Some(text) => said.push(text),
                        None if block => said.push(text),
                        None => break,
                    }
                    block &= !text.ends_with("*/");
                    at += 1;
                }
                (said, at)
            }
        };
        if said.is_empty() {
            return first;
        }
        // A comment that touches a declaration is about that, unless it says it is the file's.
        let inner = lines[first].trim().starts_with("//!")
            || said.iter().any(|said| marker(said, "file-kw:").is_some());
        let next = lines.get(after).copied().unwrap_or("");
        if !inner
            && (attribute(next)
                || !next.trim().is_empty() && declared(lines, after, true).is_some())
        {
            return first;
        }
        let legal = ["copyright", "licen", "spdx"];
        let start = said.iter().take(3).any(|said| {
            let said = said.to_lowercase();
            legal.iter().any(|word| said.contains(word))
        });
        at = after;
        if start {
            continue;
        }
        file.first = first + 1;
        file.last = after.max(1);
        said.into_iter()
            .for_each(|said| say(file, said, "file-kw:"));
        return after;
    }
}

/// How long a stretch is before it is cut at a blank line, and where it is cut anyway.
const ENOUGH: usize = 25;
const TOO_LONG: usize = 60;

/// A piece for each stretch of lines no other piece has.
fn stretches<'a>(
    lines: &[&'a str],
    from: usize,
    owned: &[(usize, usize)],
    test: bool,
    found: &mut Vec<Piece<'a>>,
) {
    let mut free = vec![true; lines.len()];
    for (first, last) in owned {
        free[first - 1..*last].fill(false);
    }
    let mut piece = Piece::default();
    let mut close = |piece: &mut Piece<'a>| {
        let piece = std::mem::take(piece);
        // A few lines between declarations are imports and brackets.
        if piece.body.len() >= 3 || owned.is_empty() && !piece.body.is_empty() {
            found.push(Piece { test, ..piece });
        }
    };
    let skip = if from > 1 { from } else { 0 };
    for (at, line) in lines.iter().enumerate().skip(skip) {
        let long = piece.body.len();
        let blank = line.trim().is_empty();
        if !free[at] || long >= TOO_LONG || blank && long >= ENOUGH {
            close(&mut piece);
        }
        if free[at] && !blank {
            if piece.body.is_empty() {
                piece.first = at + 1;
            }
            piece.last = at + 1;
            if let Some(said) = comment(line) {
                say(&mut piece, said, "kw:");
            }
            piece.body.push(line);
        }
    }
    close(&mut piece);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each piece as `first-last what name < within`, without the file and the stretches.
    fn outline(path: &str, text: &str) -> Vec<String> {
        let all = pieces(path, text, kind(path, text));
        let named = all.iter().skip(1).filter(|piece| !piece.name.is_empty());
        named
            .map(|piece| {
                let within = match piece.within.is_empty() {
                    true => String::new(),
                    false => format!(" < {}", piece.within),
                };
                format!(
                    "{}-{} {} {}{within}",
                    piece.first, piece.last, piece.what, piece.name
                )
            })
            .collect()
    }

    #[test]
    fn rust() {
        let text = "//! About the file.\n\nuse std::fs;\n\n/// A store.\n/// kw: ledger\n#[derive(Debug)]\npub struct Store<T> {\n    at: T,\n}\n\nimpl<T: Copy> Store<T> {\n    /// Opens it.\n    pub(crate) async fn open(\n        &self,\n    ) -> u8 {\n        let text = \"\nfn not_this() {}\n\";\n        0\n    }\n}\n\nconst MOST: usize = 3;\nmod other;\n#[cfg(test)]\nmod tests {\n    fn one() {}\n}\n";
        assert_eq!(
            outline("a.rs", text),
            [
                "5-10 struct Store",
                "12-22 impl Store<T>",
                "13-21 fn open < Store<T>",
                "24-24 const MOST",
                "26-29 mod tests",
                "28-28 fn one < tests"
            ]
        );
        let all = pieces("a.rs", text, Kind::Code);
        assert_eq!(all[0].said, ["About the file."]);
        assert_eq!(
            (&all[1].said[..], &all[1].marked[..]),
            (&["A store."][..], &["ledger"][..])
        );
        assert!(!all[3].test && all[6].test);
    }

    #[test]
    fn python() {
        let text = "\"\"\"Reads mail.\"\"\"\nimport os\n\n@cached(\n    size=3,\n)\ndef fetch(a,\n          b):\n    \"\"\"Gets one letter.\n\n    More.\n    \"\"\"\n    return a\n\n\nclass Box(Base):\n    # Empties it.\n    def clear(self):\n        pass\n\n    x = 1\n";
        assert_eq!(
            outline("mail.py", text),
            ["4-13 def fetch", "16-21 class Box", "17-19 def clear < Box"]
        );
        let all = pieces("mail.py", text, Kind::Code);
        assert_eq!(all[0].said, ["Reads mail."]);
        assert_eq!(all[1].said[0], "Gets one letter.");
    }

    #[test]
    fn go_and_typescript() {
        let go = "// Package a holds things.\npackage a\n\n// Add puts one in.\nfunc (b *Buffer) Add(s string) error {\n\treturn nil\n}\n\ntype Buffer struct {\n\ttext string\n}\n";
        assert_eq!(
            outline("a.go", go),
            ["4-7 func Add < Buffer", "9-11 type Buffer"]
        );
        assert_eq!(
            pieces("a.go", go, Kind::Code)[0].said,
            ["Package a holds things."]
        );
        let ts = "export default class Cart {\n  /** Adds it. */\n  add(item: Item): void {\n    if (item) {\n      this.go(item);\n    }\n  }\n}\n\nexport const total = (c: Cart) => {\n  return 1;\n};\n\nexport interface Item {\n  id: string;\n}\n\ndescribe('cart', () => {\n  run();\n});\n";
        assert_eq!(
            outline("cart.ts", ts),
            [
                "1-8 class Cart",
                "2-7  add < Cart",
                "10-12 const total",
                "14-16 interface Item"
            ]
        );
    }

    #[test]
    fn c_java_shell_ruby_and_sql() {
        let c = "/* Opens the port. */\nstatic int\nopen_port(const char *name,\n          int flags)\n{\n    if (flags) {\n        return 1;\n    }\n    return call(name);\n}\n";
        assert_eq!(outline("port.c", c), ["3-10  open_port"]);
        let java = "public class Mailer {\n    private final Port port;\n\n    @Override\n    public String send(String to) throws IOException {\n        return port.send(to);\n    }\n}\n";
        assert_eq!(
            outline("Mailer.java", java),
            ["1-8 class Mailer", "4-7  send < Mailer"]
        );
        let shell = "#!/bin/sh\n# Builds it.\n\n# Cleans up.\nclean() {\n  rm -f out\n}\nclean\n";
        assert_eq!(outline("build.sh", shell), ["4-7  clean"]);
        let ruby = "module Mail\n  # Sends.\n  def send(to)\n    to\n  end\nend\n";
        assert_eq!(
            outline("mail.rb", ruby),
            ["1-6 module Mail", "2-5 def send < Mail"]
        );
        let sql = "-- Who pays.\nCREATE TABLE payers (\n  id int\n);\n";
        assert_eq!(outline("a.sql", sql), ["1-4 table payers"]);
    }

    /// A language nothing here knows is still in the pieces, line for line.
    #[test]
    fn a_language_that_is_not_known_is_cut_at_its_blank_lines() {
        let text: String = (0..40)
            .map(|n| format!("+ move disc {n}\n{}", if n == 29 { "\n" } else { "" }))
            .collect();
        let all = pieces("tower.zzz", &text, Kind::Code);
        let places: Vec<_> = all[1..]
            .iter()
            .map(|piece| (piece.first, piece.last))
            .collect();
        assert_eq!(places, [(1, 30), (32, 41)]);
    }

    #[test]
    fn prose_is_cut_at_its_headings() {
        let text = "# One\ntext\n\n```sh\n# not this\n```\n## Two\nmore\n";
        assert_eq!(
            outline("a.md", text),
            ["1-6 section One", "7-8 section Two"]
        );
    }

    #[test]
    fn nothing_makes_it_panic() {
        for text in [
            "",
            "\n",
            "{",
            "}",
            "fn",
            "fn (",
            "impl",
            "\"\"\"",
            "/*",
            "é(é) {",
            "#",
            "func (",
            "class\tX",
            "const",
            "pub(",
            "@",
            "extern \"C",
        ] {
            for path in ["a.rs", "a.md", "a", "", "a.json"] {
                for kind in [Kind::Code, Kind::Docs, Kind::Data] {
                    pieces(path, text, kind);
                }
            }
        }
    }
}
