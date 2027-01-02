//! The names a file mentions, outside its comments and strings, in any language.
// file-kw: references identifiers lexer call sites imports

use crate::pieces::CONTROL;
use std::collections::HashSet;
use std::sync::Arc;

/// How a name is written where it is mentioned.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Shape {
    /// Parentheses follow it: `name(`.
    Called,
    /// It stands by itself.
    Named,
}

/// A name where it is used.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Mention {
    /// Shared with the other uses of it: a project names the same few things over and over.
    pub name: Arc<str>,
    /// What is before it and joined to it: `Store` in `Store::open`, `store` in `store.open()`. A
    /// `?` when something is joined to it that is no name, as in `open().get()`.
    pub on: Arc<str>,
    /// Whether it is joined with a dot or an arrow, so that what is before it may be a value.
    pub dotted: bool,
    pub shape: Shape,
    /// Counted from 1.
    pub line: u32,
}

/// Texts that are each held once.
#[derive(Default)]
pub struct Names(HashSet<Arc<str>>);

impl Names {
    pub fn one(&mut self, text: &str) -> Arc<str> {
        if let Some(held) = self.0.get(text) {
            return held.clone();
        }
        let held: Arc<str> = text.into();
        self.0.insert(held.clone());
        held
    }
}

/// The ending of a path, in small letters.
pub(crate) fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    ending.to_lowercase()
}

/// The text with every comment and string blanked, so that only code is left. Lines keep their
/// numbers.
pub(crate) fn bare(text: &str, extension: &str) -> String {
    let is = |known: &[&str]| known.contains(&extension);
    let hash = is(&[
        "py", "rb", "sh", "bash", "zsh", "fish", "pl", "r", "ex", "exs", "nix", "yaml", "yml",
        "toml", "tf", "jl", "ps1", "cr", "nim", "mk", "cmake", "",
    ]);
    let dashes = is(&["sql", "lua", "hs", "elm", "ada", "vhd"]);
    let slashes = !hash && !dashes || is(&["tf", "nix"]);
    let rust = extension == "rs";
    // A quote starts a string here, and elsewhere a letter, a lifetime or a type variable.
    let quotes = is(&[
        "py", "rb", "sh", "bash", "zsh", "js", "jsx", "ts", "tsx", "mjs", "cjs", "php", "lua",
        "sql", "pl", "ps1", "dart", "groovy", "vue", "svelte", "r", "ex", "exs",
    ]);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // What was read last, to tell `r"` from `for"`.
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let line = || rest.find('\n').unwrap_or(rest.len());
        let until = |from: usize, close: &str| {
            rest[from..]
                .find(close)
                .map_or(rest.len(), |at| from + at + close.len())
        };
        let word = before.is_alphanumeric() || before == '_';
        let skip = match c {
            '/' if slashes && rest.starts_with("//") => line(),
            '/' if slashes && rest.starts_with("/*") => until(2, "*/"),
            '#' if hash && !word && before != '$' && before != '{' => line(),
            '-' if dashes && rest.starts_with("--") => line(),
            '"' if rest.starts_with("\"\"\"") => until(3, "\"\"\""),
            '\'' if quotes && rest.starts_with("'''") => until(3, "'''"),
            'r' if rust && !word && raw(rest).is_some() => {
                let (from, close) = raw(rest).unwrap_or_default();
                until(from, &close)
            }
            '"' => string(rest, '"', rust),
            '`' if extension == "go" => until(1, "`"),
            '\'' if quotes => string(rest, '\'', false),
            '\'' => letter(rest),
            _ => 0,
        };
        let taken = if skip == 0 { c.len_utf8() } else { skip };
        if skip == 0 {
            out.push(c);
            before = c;
        } else {
            // Something was here, so what is on each side of it is not joined.
            out.push(if matches!(c, '/' | '#' | '-') {
                ' '
            } else {
                '"'
            });
            out.extend(rest[..skip].chars().filter(|c| *c == '\n'));
            before = ' ';
        }
        rest = &rest[taken..];
    }
    out
}

/// Where the text of Rust's `r#"` starts, and what ends it.
fn raw(text: &str) -> Option<(usize, String)> {
    let after = text[1..].trim_start_matches('#');
    let marks = text.len() - 1 - after.len();
    let close = || format!("\"{}", "#".repeat(marks));
    after.starts_with('"').then(|| (marks + 2, close()))
}

/// How long the string a text starts with is. One that is not closed ends with its line, unless
/// the language lets it go on.
fn string(text: &str, close: char, goes_on: bool) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '\n' if !goes_on => return at,
            _ if c == close => return at + c.len_utf8(),
            _ => (),
        }
    }
    text.len()
}

/// How long the quoted letter a text starts with is: none when it is a lifetime.
fn letter(text: &str) -> usize {
    let mut chars = text.char_indices().skip(1);
    match chars.next() {
        Some((_, '\\')) => text[2..]
            .char_indices()
            .skip(1)
            .take(10)
            .find(|(_, c)| *c == '\'')
            .map_or(0, |(at, _)| at + 3),
        Some(_) => match chars.next() {
            Some((at, '\'')) => at + 1,
            _ => 0,
        },
        None => 0,
    }
}

/// Words that are the language's and never a name somebody declared.
const LANGUAGE: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "loop",
    "match",
    "switch",
    "case",
    "return",
    "break",
    "continue",
    "let",
    "var",
    "val",
    "const",
    "static",
    "mut",
    "fn",
    "func",
    "function",
    "def",
    "fun",
    "class",
    "struct",
    "enum",
    "trait",
    "impl",
    "interface",
    "type",
    "pub",
    "public",
    "private",
    "protected",
    "internal",
    "async",
    "await",
    "move",
    "where",
    "as",
    "in",
    "is",
    "not",
    "and",
    "or",
    "new",
    "delete",
    "try",
    "catch",
    "finally",
    "throw",
    "throws",
    "raise",
    "except",
    "with",
    "yield",
    "import",
    "from",
    "export",
    "use",
    "using",
    "mod",
    "package",
    "namespace",
    "true",
    "false",
    "null",
    "nil",
    "none",
    "None",
    "True",
    "False",
    "void",
    "int",
    "bool",
    "string",
    "str",
    "float",
    "double",
    "char",
    "u8",
    "u16",
    "u32",
    "u64",
    "usize",
    "i32",
    "i64",
    "f64",
    "self",
    "this",
    "Self",
    "super",
    "cls",
    "base",
    "do",
    "end",
    "then",
    "elif",
    "unless",
    "until",
    "defer",
    "go",
    "chan",
    "map",
    "range",
    "select",
    "default",
    "goto",
    "ref",
    "dyn",
    "unsafe",
    "extern",
    "crate",
    "override",
    "abstract",
    "final",
    "virtual",
    "readonly",
    "get",
    "set",
    "typeof",
    "sizeof",
    "instanceof",
    "pass",
    "lambda",
    "global",
    "assert",
    "print",
];

/// Whether a name has more than one word in it, so that two things rarely have it by chance.
pub(crate) fn telling(name: &str) -> bool {
    let inner = name.trim_matches('_');
    let mut before = None;
    inner.contains('_')
        || inner.chars().any(|c| {
            let turns = c.is_uppercase() && before.is_some_and(char::is_lowercase);
            before = Some(c);
            turns
        })
}

fn capital(name: &str) -> bool {
    name.starts_with(char::is_uppercase)
}

/// What a file's code mentions, in order, and what its imports name.
pub(crate) fn mentions(bare: &str, names: &mut Names) -> (Vec<Mention>, Vec<String>) {
    let (mut found, mut imported) = (Vec::new(), Vec::new());
    let mut importing = false;
    for (at, line) in bare.lines().enumerate() {
        let start = line.trim_start();
        let start = start.strip_prefix("pub ").unwrap_or(start);
        let imports = [
            "use ", "import ", "from ", "using ", "#include", "require", "import(",
        ];
        let begins = imports.iter().any(|word| start.starts_with(word));
        let inside = importing || begins;
        if inside {
            let opened = |open, close| {
                let count = |mark: char| line.matches(mark).count();
                count(open) > count(close)
            };
            let closes = start.contains(';') || start.starts_with([')', '}']);
            importing = !closes && (importing || opened('{', '}') || opened('(', ')'));
        }
        line_of(line, at + 1, inside, names, &mut found, &mut imported);
    }
    imported.sort();
    imported.dedup();
    (found, imported)
}

fn line_of(
    line: &str,
    number: usize,
    importing: bool,
    names: &mut Names,
    found: &mut Vec<Mention>,
    imported: &mut Vec<String>,
) {
    let of_name = |c: char| c.is_alphanumeric() || c == '_';
    let mut at = 0;
    let mut last: (usize, &str) = (usize::MAX, "");
    while let Some(start) = line[at..].find(of_name).map(|start| at + start) {
        let end = line[start..]
            .find(|c| !of_name(c))
            .map_or(line.len(), |end| start + end);
        at = end;
        let name = &line[start..end];
        if name.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        if importing {
            imported.push(name.to_string());
            continue;
        }
        let before = line[..start].trim_end();
        let joined = ["::", "->", "?.", "."]
            .into_iter()
            .find(|mark| before.ends_with(mark) && !before.ends_with(".."));
        let on = match joined {
            Some(mark) if last.0 == before.len() - mark.len() => last.1,
            Some(_) => "?",
            None => "",
        };
        last = (end, name);
        if name.len() < 2 {
            continue;
        }
        let mut after = line[end..].trim_start();
        // `name::<T>(`, `name!(` and `name<T>(`.
        after = match after.strip_prefix("::") {
            Some(next) if next.starts_with('<') => next,
            _ => after,
        };
        after = after.strip_prefix('!').unwrap_or(after);
        if after.starts_with('<')
            && let Some(close) = after.find(">(")
            && !after[..close].contains([';', '=', '&', '|', ')'])
        {
            after = &after[close + 1..];
        }
        let shape = match after.starts_with('(') {
            true => Shape::Called,
            false => Shape::Named,
        };
        // `str(` and `print(` may be somebody's own; `if (` is not, and neither is a bare `str`.
        let taken = LANGUAGE.contains(&name) && (shape == Shape::Named || CONTROL.contains(&name));
        if taken && joined.is_none() {
            continue;
        }
        // `Name: value` names a field, unless it is a case.
        let field = after.starts_with(':') && !after.starts_with("::") && !line.contains("case ");
        if field && shape == Shape::Named && joined.is_none() {
            continue;
        }
        // A short name in small letters that is not called is nearly always a local one.
        if shape == Shape::Named && !telling(name) && !capital(name) && joined != Some("::") {
            continue;
        }
        found.push(Mention {
            name: names.one(name),
            on: names.one(on),
            dotted: joined.is_some_and(|mark| mark != "::"),
            shape,
            line: number as u32,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str, text: &str) -> Vec<String> {
        let (found, _) = mentions(&bare(text, &extension(path)), &mut Names::default());
        let called = |one: &Mention| if one.shape == Shape::Called { "()" } else { "" };
        found
            .iter()
            .map(|one| format!("{} {}.{}{}", one.line, one.on, one.name, called(one)))
            .collect()
    }

    #[test]
    fn what_is_in_a_comment_or_a_string_is_not_mentioned() {
        let rust = "// open_door()\nlet a = \"open_door()\n open_door()\"; /* open_door() */ shut();\nlet b = r#\"a \" open_door()\"#; let c = '\"'; lock::<'a, T>();\n";
        assert_eq!(read("a.rs", rust), ["3 .shut()", "4 .lock()"]);
        let python = "x = 'send()' # send()\n\"\"\"\nsend()\n\"\"\"\nmail.send(x)\n";
        assert_eq!(read("a.py", python), ["5 mail.send()"]);
        assert_eq!(
            read("a.go", "s := `\nsend()\n`\nmail.Send()\n"),
            ["4 mail.Send()"]
        );
        assert_eq!(
            read("a.sql", "select send_mail(1) -- send()\n"),
            ["1 .send_mail()"]
        );
    }

    #[test]
    fn what_a_name_is_joined_to_is_kept() {
        let text =
            "Store::open(a).read_ref(b); self.head; self.state_now; x?.go_on(); Kind::Code;\n";
        assert_eq!(
            read("a.rs", text),
            [
                "1 .Store",
                "1 Store.open()",
                "1 ?.read_ref()",
                "1 self.state_now",
                "1 x.go_on()",
                "1 .Kind",
                "1 Kind.Code"
            ]
        );
    }

    #[test]
    fn imports_are_kept_apart() {
        let text = "use crate::store::{\n    Store,\n    open_now,\n};\nfn a() {}\n";
        let (found, imported) = mentions(text, &mut Names::default());
        assert!(found.iter().all(|one| one.line == 5), "{found:?}");
        assert_eq!(imported, ["Store", "crate", "open_now", "store", "use"]);
    }
}
