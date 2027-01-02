//! Finds strings that look like credentials, in source text and in recorded traces.
//!
//! The rules are data. Those in [`RULES`] are taken from the default configuration of
//! gitleaks (MIT), `config/gitleaks.toml`, read on 2026-12-31: each is one of its rules whose
//! pattern is a fixed prefix followed by runs of a character class, which is matched here by
//! hand, so no pattern engine is needed. Its `openai-api-key` and `generic-api-key` rules are
//! not of that shape and are not taken. [`keyed`] is this tool's own rule: a long, random
//! looking value under a name such as `token` or `password`.
//!
//! A match is never returned or printed whole. A [`Hit`] says which rule, where, and how long
//! the match was, and shows at most the prefix every such token starts with.
// file-kw: credential leak api key token password detection entropy

/// One place a rule matched.
#[derive(Debug, Eq, PartialEq)]
pub struct Hit {
    pub rule: &'static str,
    pub title: &'static str,
    /// Where in the text it starts, in bytes.
    pub start: usize,
    /// What may be shown of it: never the value.
    pub shown: String,
    /// For the keyed rule, the name it was found under.
    pub key: Option<String>,
}

enum Part {
    Text(&'static str),
    /// Between this many and this many characters of a class.
    Run(fn(u8) -> bool, usize, usize),
}

struct Rule {
    id: &'static str,
    title: &'static str,
    prefixes: &'static [&'static str],
    parts: &'static [Part],
    /// The token must start at a word boundary.
    starts_word: bool,
    /// The token must end where a word does.
    ends_word: bool,
}

fn alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}
fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}
fn word_dash(c: u8) -> bool {
    word(c) || c == b'-'
}
fn alnum_dash(c: u8) -> bool {
    alnum(c) || c == b'-'
}
fn digit(c: u8) -> bool {
    c.is_ascii_digit()
}
fn base32_upper(c: u8) -> bool {
    c.is_ascii_uppercase() || (b'2'..=b'7').contains(&c)
}
fn sendgrid(c: u8) -> bool {
    alnum(c) || matches!(c, b'=' | b'_' | b'-' | b'.')
}
fn jwt_body(c: u8) -> bool {
    alnum(c) || matches!(c, b'/' | b'\\' | b'_' | b'-')
}

const GITHUB: &[Part] = &[Part::Run(alnum, 36, 36)];

/// The vendored rules. `id` is the id gitleaks gives the rule.
const RULES: &[Rule] = &[
    Rule {
        id: "aws-access-token",
        title: "An AWS access key id",
        prefixes: &["AKIA", "ASIA", "ABIA", "ACCA"],
        parts: &[Part::Run(base32_upper, 16, 16)],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "github-pat",
        title: "A GitHub personal access token",
        prefixes: &["ghp_"],
        parts: GITHUB,
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "github-oauth",
        title: "A GitHub OAuth token",
        prefixes: &["gho_"],
        parts: GITHUB,
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "github-app-token",
        title: "A GitHub app token",
        prefixes: &["ghu_", "ghs_"],
        parts: GITHUB,
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "github-refresh-token",
        title: "A GitHub refresh token",
        prefixes: &["ghr_"],
        parts: GITHUB,
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "github-fine-grained-pat",
        title: "A GitHub fine-grained personal access token",
        prefixes: &["github_pat_"],
        parts: &[Part::Run(word, 82, 82)],
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "gitlab-pat",
        title: "A GitLab personal access token",
        prefixes: &["glpat-"],
        parts: &[Part::Run(word_dash, 20, 20)],
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "slack-bot-token",
        title: "A Slack bot token",
        prefixes: &["xoxb-"],
        parts: &[
            Part::Run(digit, 10, 13),
            Part::Text("-"),
            Part::Run(digit, 10, 13),
            Part::Run(alnum_dash, 0, 200),
        ],
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "slack-user-token",
        title: "A Slack user token",
        prefixes: &["xoxp", "xoxe"],
        parts: &[
            Part::Text("-"),
            Part::Run(digit, 10, 13),
            Part::Text("-"),
            Part::Run(digit, 10, 13),
            Part::Text("-"),
            Part::Run(digit, 10, 13),
            Part::Text("-"),
            Part::Run(alnum_dash, 28, 34),
        ],
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "stripe-access-token",
        title: "A Stripe key",
        prefixes: &[
            "sk_test_", "sk_live_", "sk_prod_", "rk_test_", "rk_live_", "rk_prod_",
        ],
        parts: &[Part::Run(alnum, 10, 99)],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "anthropic-api-key",
        title: "An Anthropic API key",
        prefixes: &["sk-ant-api03-"],
        parts: &[Part::Run(word_dash, 93, 93), Part::Text("AA")],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "anthropic-admin-api-key",
        title: "An Anthropic admin API key",
        prefixes: &["sk-ant-admin01-"],
        parts: &[Part::Run(word_dash, 93, 93), Part::Text("AA")],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "gcp-api-key",
        title: "A Google API key",
        prefixes: &["AIza"],
        parts: &[Part::Run(word_dash, 35, 35)],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "npm-access-token",
        title: "An npm access token",
        prefixes: &["npm_"],
        parts: &[Part::Run(alnum, 36, 36)],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "pypi-upload-token",
        title: "A PyPI upload token",
        prefixes: &["pypi-AgEIcHlwaS5vcmc"],
        parts: &[Part::Run(word_dash, 50, 1000)],
        starts_word: false,
        ends_word: false,
    },
    Rule {
        id: "sendgrid-api-token",
        title: "A SendGrid API token",
        prefixes: &["SG."],
        parts: &[Part::Run(sendgrid, 66, 66)],
        starts_word: true,
        ends_word: true,
    },
    Rule {
        id: "jwt",
        title: "A JSON web token",
        prefixes: &["ey"],
        parts: &[
            Part::Run(alnum, 17, 4000),
            Part::Text(".ey"),
            Part::Run(jwt_body, 17, 4000),
            Part::Text("."),
            Part::Run(jwt_body, 0, 4000),
        ],
        starts_word: true,
        ends_word: false,
    },
];

/// How many bytes of `text` from `at` the parts take, or nothing when they do not fit. Each
/// run takes all it can: no rule here has a run followed by something the run could also
/// take, apart from a run of a fixed length.
fn fits(text: &[u8], mut at: usize, parts: &[Part]) -> Option<usize> {
    for part in parts {
        match part {
            Part::Text(literal) => {
                if !text[at..].starts_with(literal.as_bytes()) {
                    return None;
                }
                at += literal.len();
            }
            Part::Run(class, least, most) => {
                let taken = text[at..]
                    .iter()
                    .take(*most)
                    .take_while(|c| class(**c))
                    .count();
                if taken < *least {
                    return None;
                }
                at += taken;
            }
        }
    }
    Some(at)
}

/// A private key in PEM form: the header, then at least 64 characters of its body. The
/// header alone is how a parser names the format and is not a key.
fn private_keys(text: &str, hits: &mut Vec<Hit>) {
    const HEADER: &str = "-----BEGIN";
    const NAMED: &str = "PRIVATE KEY";
    for (start, _) in text.match_indices(HEADER) {
        let rest = &text.as_bytes()[start + HEADER.len()..];
        let label = rest
            .iter()
            .take(100)
            .take_while(|c| {
                c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, b' ' | b'_' | b'-')
            })
            .count();
        let labelled = &rest[..label];
        let Some(dashes) = labelled.windows(5).position(|w| w == b"-----") else {
            continue;
        };
        if !labelled[..dashes].ends_with(NAMED.as_bytes())
            && !labelled[..dashes].ends_with(b"PRIVATE KEY BLOCK")
        {
            continue;
        }
        let body = rest[dashes + 5..]
            .iter()
            .take_while(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, b'+' | b'/' | b'=' | b'\\' | b' ' | b'\n' | b'\r' | b'\t')
            })
            .count();
        if body >= 64 {
            hits.push(Hit {
                rule: "private-key",
                title: "A private key",
                start,
                shown: format!("-----BEGIN ... PRIVATE KEY----- and {body} characters of it"),
                key: None,
            });
        }
    }
}

fn boundary(c: Option<&u8>) -> bool {
    c.is_none_or(|c| !word_dash(*c))
}

/// Every vendored rule and the private-key rule over one text.
pub fn patterns(text: &str) -> Vec<Hit> {
    let bytes = text.as_bytes();
    let mut hits = Vec::new();
    for rule in RULES {
        for prefix in rule.prefixes {
            for (start, _) in text.match_indices(prefix) {
                if rule.starts_word && start > 0 && !boundary(bytes.get(start - 1)) {
                    continue;
                }
                let Some(end) = fits(bytes, start + prefix.len(), rule.parts) else {
                    continue;
                };
                if rule.ends_word && !boundary(bytes.get(end)) {
                    continue;
                }
                hits.push(Hit {
                    rule: rule.id,
                    title: rule.title,
                    start,
                    shown: format!("{prefix}... ({} characters, not shown)", end - start),
                    key: None,
                });
            }
        }
    }
    private_keys(text, &mut hits);
    hits.sort_by_key(|hit| (hit.start, hit.rule));
    hits
}

/// Whether a name says its value is a credential.
pub fn telling(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.contains("public")
        || [
            "hash", "_id", "path", "file", "name", "word", "board", "len", "size", "count",
        ]
        .iter()
        .any(|end| lower.ends_with(end) && !lower.ends_with("password"))
    {
        return false;
    }
    [
        "token",
        "secret",
        "password",
        "passwd",
        "authorization",
        "credential",
        "api_key",
        "api-key",
        "apikey",
    ]
    .iter()
    .any(|part| lower.contains(part))
        || lower == "key"
        || ["_key", "-key", ".key"]
            .iter()
            .any(|end| lower.ends_with(end))
        || name.ends_with("Key")
}

/// How many bits a character of the value carries, by how often each occurs in it.
fn entropy(value: &[u8]) -> f64 {
    let mut seen = [0u32; 256];
    for c in value {
        seen[*c as usize] += 1;
    }
    let total = value.len() as f64;
    seen.iter()
        .filter(|count| **count > 0)
        .map(|count| {
            let share = f64::from(*count) / total;
            -share * share.log2()
        })
        .sum()
}

fn value_char(c: u8) -> bool {
    alnum(c) || matches!(c, b'+' | b'/' | b'=' | b'_' | b'.' | b'-')
}

/// Whether a value looks like a generated secret: long, mixed and random, and not one of the
/// things people write where a secret would go.
fn random_looking(value: &[u8]) -> bool {
    if value.len() < 20 || entropy(value) < 3.5 {
        return false;
    }
    if !value.iter().any(u8::is_ascii_digit) || !value.iter().any(u8::is_ascii_alphabetic) {
        return false;
    }
    let lower = String::from_utf8_lossy(value).to_ascii_lowercase();
    ![
        "example",
        "xxxx",
        "changeme",
        "placeholder",
        "redacted",
        "sha256",
        "dummy",
        "fake",
    ]
    .iter()
    .any(|filler| lower.contains(filler))
}

/// A long, random looking value under a telling name: `"token": "..."`, `password = "..."`,
/// and with `bare` also `TOKEN=...` with no quotes, as an env or YAML file writes it.
pub fn keyed(text: &str, bare: bool) -> Vec<Hit> {
    let bytes = text.as_bytes();
    let mut hits = Vec::new();
    for (at, c) in bytes.iter().enumerate() {
        if !matches!(c, b':' | b'=') {
            continue;
        }
        // The name before it, past spaces and a closing quote, which a string inside a string
        // writes with a backslash.
        let mut end = at;
        while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
            end -= 1;
        }
        while end > 0 && matches!(bytes[end - 1], b'"' | b'\'' | b'\\') {
            end -= 1;
        }
        let mut start = end;
        while start > 0
            && end - start < 60
            && word_dash(bytes[start - 1]) | (bytes[start - 1] == b'.')
        {
            start -= 1;
        }
        if start == end || !telling(&text[start..end]) {
            continue;
        }
        let mut from = at + 1;
        while from < bytes.len() && matches!(bytes[from], b' ' | b'\t') {
            from += 1;
        }
        let quoted = from < bytes.len() && matches!(bytes[from], b'"' | b'\'' | b'\\');
        while from < bytes.len() && matches!(bytes[from], b'"' | b'\'' | b'\\') {
            from += 1;
        }
        if !quoted && !bare {
            continue;
        }
        let length = bytes[from..].iter().take_while(|c| value_char(**c)).count();
        if random_looking(&bytes[from..from + length]) {
            hits.push(Hit {
                rule: "keyed-secret",
                title: "A random looking value under a name that says it is a credential",
                start: from,
                shown: format!("{} = ({length} characters, not shown)", &text[start..end]),
                key: Some(text[start..end].to_owned()),
            });
        }
    }
    hits
}

/// Both kinds of rule over one text, in the order they occur. A place both kinds match is
/// reported once, by the rule that names what it is.
pub fn scan(text: &str, bare: bool) -> Vec<Hit> {
    let mut hits = patterns(text);
    for hit in keyed(text, bare) {
        if !hits.iter().any(|known| known.start == hit.start) {
            hits.push(hit);
        }
    }
    hits.sort_by_key(|hit| (hit.start, hit.rule));
    hits
}

/// The line of a place in a text, counted from 1.
pub fn line(text: &str, at: usize) -> usize {
    text.as_bytes()[..at.min(text.len())]
        .iter()
        .filter(|c| **c == b'\n')
        .count()
        + 1
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A made-up token: the prefix, then letters and digits that spell nothing. Built here so
    /// that no file of this repository holds a string a scanner would report.
    pub(crate) fn made_up(prefix: &str, length: usize) -> String {
        let filler: String = "Zq7Xw2Lk9Vb4Nm6Hj8Tr3Pf5Gd1Sc0Ya"
            .chars()
            .cycle()
            .take(length)
            .collect();
        format!("{prefix}{filler}")
    }

    #[test]
    fn each_vendored_rule_matches_a_token_of_its_shape_and_not_a_shorter_one() {
        let aws: String = "AKIA".to_owned() + &"Q7XW2LK5VB4NM6HJ"[..16];
        let slack = format!(
            "xoxb-{}-{}-{}",
            "1".repeat(11),
            "2".repeat(12),
            made_up("", 20)
        );
        let jwt = format!(
            "{}.{}.{}",
            made_up("ey", 20),
            made_up("ey", 30),
            made_up("", 20)
        );
        let cases = [
            ("aws-access-token", aws, 8),
            ("github-pat", made_up("ghp_", 36), 8),
            ("github-oauth", made_up("gho_", 36), 8),
            ("github-app-token", made_up("ghs_", 36), 8),
            ("github-refresh-token", made_up("ghr_", 36), 8),
            ("github-fine-grained-pat", made_up("github_pat_", 82), 8),
            ("gitlab-pat", made_up("glpat-", 20), 8),
            ("slack-bot-token", slack, 40),
            ("stripe-access-token", made_up("sk_live_", 24), 16),
            ("anthropic-api-key", made_up("sk-ant-api03-", 93) + "AA", 8),
            ("gcp-api-key", made_up("AIza", 35), 8),
            ("npm-access-token", made_up("npm_", 36), 8),
            ("pypi-upload-token", made_up("pypi-AgEIcHlwaS5vcmc", 60), 12),
            ("sendgrid-api-token", made_up("SG.", 66), 8),
            ("jwt", jwt, 37),
        ];
        for (rule, token, cut) in cases {
            let text = format!("let value = \"{token}\";\n");
            let hits = patterns(&text);
            assert_eq!(hits.len(), 1, "{rule}: {hits:?}");
            assert_eq!(hits[0].rule, rule);
            assert_eq!(hits[0].start, 13);
            // Cut below the shortest the rule takes, it is not a token of that shape.
            let short = format!("let value = \"{}\";\n", &token[..token.len() - cut]);
            assert!(
                patterns(&short).iter().all(|hit| hit.rule != rule),
                "{rule} matched a shorter string"
            );
        }
    }

    #[test]
    fn a_hit_never_holds_the_value() {
        let secret = made_up("ghp_", 36);
        let keyed_value = made_up("", 40);
        let text = format!("token = \"{secret}\"\npassword: \"{keyed_value}\"\n");
        let hits = scan(&text, false);
        assert_eq!(hits.len(), 2, "{hits:?}");
        for hit in &hits {
            let said = format!("{hit:?}");
            assert!(!said.contains(&secret[4..]), "{said}");
            assert!(!said.contains(&keyed_value[..12]), "{said}");
        }
        assert_eq!(hits[0].shown, "ghp_... (40 characters, not shown)");
        assert_eq!(hits[1].shown, "password = (40 characters, not shown)");
        assert_eq!(
            (line(&text, hits[0].start), line(&text, hits[1].start)),
            (1, 2)
        );
    }

    #[test]
    fn a_private_key_needs_its_body_and_a_header_alone_is_not_one() {
        let header = "-----BEGIN RSA PRIVATE KEY-----";
        assert!(patterns(&format!("const PEM: &str = \"{header}\";")).is_empty());
        let key = format!(
            "{header}\\n{}\\n-----END RSA PRIVATE KEY-----",
            made_up("", 80)
        );
        let hits = patterns(&key);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule, "private-key");
        assert!(!hits[0].shown.contains(&made_up("", 12)));
        assert!(patterns("-----BEGIN PUBLIC KEY-----\nAAAA").is_empty());
    }

    #[test]
    fn the_keyed_rule_wants_a_telling_name_and_a_random_looking_value() {
        let value = made_up("", 32);
        let found = |text: String, bare| keyed(&text, bare).len();
        assert_eq!(found(format!("{{\"api_key\":\"{value}\"}}"), false), 1);
        // As a string inside a string writes it, which is how a trace holds an input.
        assert_eq!(
            found(format!("{{\\\"token\\\":\\\"{value}\\\"}}"), false),
            1
        );
        assert_eq!(found(format!("client_secret = '{value}'"), false), 1);
        assert_eq!(found(format!("API_TOKEN={value}"), true), 1);
        assert_eq!(found(format!("API_TOKEN={value}"), false), 0, "no quotes");
        // The same value under a name that tells nothing, and telling names over other values.
        assert_eq!(found(format!("\"digest\":\"{value}\""), false), 0);
        assert_eq!(found(format!("\"public_key\":\"{value}\""), false), 0);
        assert_eq!(found("\"password\":\"hunter2\"".into(), false), 0, "short");
        assert_eq!(
            found(
                "\"token\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa1\"".into(),
                false
            ),
            0,
            "not random"
        );
        assert_eq!(
            found("\"secret\":\"example-0123456789abcdefghij\"".into(), false),
            0,
            "a placeholder"
        );
        assert_eq!(
            found("\"secret\":\"sha256:0123456789abcdef0123\"".into(), false),
            0,
            "a hash a trace shows in place of a value"
        );
    }

    #[test]
    fn names_that_tell_and_names_that_do_not() {
        for name in [
            "token",
            "API_TOKEN",
            "client_secret",
            "password",
            "apiKey",
            "key",
            "signing_key",
        ] {
            assert!(telling(name), "{name}");
        }
        for name in [
            "keyword",
            "monkey",
            "public_key",
            "token_count",
            "secret_path",
            "keyboard",
            "inputs",
        ] {
            assert!(!telling(name), "{name}");
        }
    }
}
