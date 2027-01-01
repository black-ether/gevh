//! Hand-rolled mini syntax tokenizer for the Changes diff view.
//!
//! Zero dependencies, one pass over the whole file when the diff popup
//! opens (block comments and multiline strings are stateful, diff rows
//! are folded and non-contiguous). Language comes from the file
//! extension only; unknown extensions stay plain. Spans are char ranges
//! into the tab-expanded line, matching diff row text.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Token {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
}

/// (char_start, char_end, token) inside one line.
pub(crate) type HlSpan = (usize, usize, Token);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    JsTs,
    Python,
    Go,
    Shell,
    Json,
    Toml,
    Markdown,
    CLike,
}

fn lang_of(path: &str) -> Option<Lang> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if ext == path.to_ascii_lowercase() {
        return None;
    }
    Some(match ext.as_str() {
        "rs" => Lang::Rust,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => Lang::JsTs,
        "py" | "pyi" => Lang::Python,
        "go" => Lang::Go,
        "sh" | "bash" | "zsh" | "ps1" | "psm1" => Lang::Shell,
        "json" | "jsonc" => Lang::Json,
        "toml" => Lang::Toml,
        "md" | "markdown" => Lang::Markdown,
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "java" | "cs" | "css" => Lang::CLike,
        _ => return None,
    })
}

fn keywords(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
            "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
            "trait", "true", "type", "unsafe", "use", "where", "while",
        ],
        Lang::JsTs => &[
            "async",
            "await",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "default",
            "delete",
            "else",
            "export",
            "extends",
            "false",
            "finally",
            "for",
            "from",
            "function",
            "if",
            "import",
            "in",
            "instanceof",
            "interface",
            "let",
            "new",
            "null",
            "of",
            "return",
            "static",
            "super",
            "switch",
            "this",
            "throw",
            "true",
            "try",
            "type",
            "typeof",
            "undefined",
            "var",
            "void",
            "while",
            "yield",
        ],
        Lang::Python => &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
            "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import",
            "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return",
            "True", "try", "while", "with", "yield",
        ],
        Lang::Go => &[
            "break",
            "case",
            "chan",
            "const",
            "continue",
            "default",
            "defer",
            "else",
            "fallthrough",
            "false",
            "for",
            "func",
            "go",
            "goto",
            "if",
            "import",
            "interface",
            "map",
            "nil",
            "package",
            "range",
            "return",
            "select",
            "struct",
            "switch",
            "true",
            "type",
            "var",
        ],
        Lang::Shell => &[
            "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if",
            "in", "local", "readonly", "return", "select", "set", "shift", "source", "then",
            "until", "while",
        ],
        Lang::Json => &["true", "false", "null"],
        Lang::Toml => &["true", "false"],
        Lang::Markdown => &[],
        Lang::CLike => &[
            "auto",
            "bool",
            "break",
            "case",
            "catch",
            "char",
            "class",
            "const",
            "constexpr",
            "continue",
            "default",
            "delete",
            "do",
            "double",
            "else",
            "enum",
            "explicit",
            "extern",
            "false",
            "float",
            "for",
            "friend",
            "if",
            "inline",
            "int",
            "long",
            "namespace",
            "new",
            "nullptr",
            "private",
            "protected",
            "public",
            "return",
            "short",
            "signed",
            "sizeof",
            "static",
            "struct",
            "switch",
            "template",
            "this",
            "throw",
            "true",
            "try",
            "typedef",
            "typename",
            "unsigned",
            "using",
            "virtual",
            "void",
            "volatile",
            "while",
        ],
    }
}

fn builtin_types(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &[
            "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8",
            "u16", "u32", "u64", "u128", "usize",
        ],
        Lang::Go => &[
            "bool",
            "byte",
            "complex64",
            "complex128",
            "error",
            "float32",
            "float64",
            "int",
            "int8",
            "int16",
            "int32",
            "int64",
            "rune",
            "string",
            "uint",
            "uint8",
            "uint16",
            "uint32",
            "uint64",
            "uintptr",
        ],
        Lang::JsTs => &[
            "any", "boolean", "never", "number", "object", "string", "unknown",
        ],
        _ => &[],
    }
}

enum State {
    Normal,
    /// Inside /* ... */ (Rust nests; depth tracked).
    BlockComment(usize),
    /// Inside a multiline string opened by this delimiter.
    MultiString(&'static str),
}

/// Highlight tab-expanded lines of `path`; one span list per line.
/// Unknown extension yields empty lists (plain text).
pub(crate) fn highlight(path: &str, lines: &[String]) -> Vec<Vec<HlSpan>> {
    let Some(lang) = lang_of(path) else {
        return vec![Vec::new(); lines.len()];
    };
    let mut state = State::Normal;
    lines
        .iter()
        .map(|line| {
            if lang == Lang::Markdown {
                return markdown_line(line);
            }
            scan_line(lang, line, &mut state)
        })
        .collect()
}

fn starts(chars: &[char], at: usize, pat: &str) -> bool {
    pat.chars()
        .enumerate()
        .all(|(offset, c)| chars.get(at + offset) == Some(&c))
}

fn scan_line(lang: Lang, line: &str, state: &mut State) -> Vec<HlSpan> {
    let chars: Vec<char> = line.chars().collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match state {
            State::BlockComment(depth) => {
                let start = i;
                while i < chars.len() {
                    if starts(&chars, i, "/*") && lang == Lang::Rust {
                        *depth += 1;
                        i += 2;
                    } else if starts(&chars, i, "*/") {
                        *depth -= 1;
                        i += 2;
                        if *depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                spans.push((start, i, Token::Comment));
                if *depth == 0 {
                    *state = State::Normal;
                }
                continue;
            }
            State::MultiString(delim) => {
                let start = i;
                let mut closed = false;
                while i < chars.len() {
                    if starts(&chars, i, delim) {
                        i += delim.chars().count();
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                spans.push((start, i, Token::String));
                if closed {
                    *state = State::Normal;
                }
                continue;
            }
            State::Normal => {}
        }
        let c = chars[i];
        // Comments.
        let line_comment = match lang {
            Lang::Rust | Lang::JsTs | Lang::Go | Lang::CLike => starts(&chars, i, "//"),
            Lang::Python | Lang::Shell | Lang::Toml => c == '#',
            Lang::Json => starts(&chars, i, "//"),
            Lang::Markdown => false,
        };
        if line_comment {
            // Shell/Python '#' mid-word (a#b, url#frag) is not a comment.
            let mid_word = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
            if !mid_word {
                spans.push((i, chars.len(), Token::Comment));
                break;
            }
        }
        if matches!(lang, Lang::Rust | Lang::JsTs | Lang::Go | Lang::CLike)
            && starts(&chars, i, "/*")
        {
            *state = State::BlockComment(1);
            spans.push((i, i + 2, Token::Comment));
            i += 2;
            continue;
        }
        // Rust attribute #[...] and Python decorator @name.
        if lang == Lang::Rust && starts(&chars, i, "#[") {
            let mut j = i + 2;
            let mut depth = 1;
            while j < chars.len() && depth > 0 {
                match chars[j] {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            spans.push((i, j, Token::Type));
            i = j;
            continue;
        }
        if lang == Lang::Python && c == '@' && i + 1 < chars.len() && is_ident_start(chars[i + 1]) {
            let j = ident_end(&chars, i + 1);
            spans.push((i, j, Token::Type));
            i = j;
            continue;
        }
        // Shell / PowerShell variables.
        if lang == Lang::Shell && c == '$' {
            let j = if i + 1 < chars.len() && chars[i + 1] == '{' {
                chars[i..]
                    .iter()
                    .position(|&ch| ch == '}')
                    .map_or(chars.len(), |at| i + at + 1)
            } else {
                ident_end(&chars, i + 1).max(i + 1)
            };
            if j > i + 1 {
                spans.push((i, j, Token::Type));
                i = j;
                continue;
            }
        }
        // Strings.
        if let Some(end) = scan_string(lang, &chars, i, state) {
            // JSON/TOML keys read as types, not strings.
            let token = if matches!(lang, Lang::Json | Lang::Toml)
                && chars[end..].iter().find(|ch| !ch.is_whitespace()) == Some(&':')
            {
                Token::Type
            } else {
                Token::String
            };
            // Shell double quotes still expand $variables: color them.
            if lang == Lang::Shell && chars[i] == '"' {
                let mut seg = i;
                let mut j = i + 1;
                while j < end {
                    if chars[j] == '$' {
                        let var_end = ident_end(&chars, j + 1);
                        if var_end > j + 1 {
                            if seg < j {
                                spans.push((seg, j, Token::String));
                            }
                            spans.push((j, var_end, Token::Type));
                            seg = var_end;
                            j = var_end;
                            continue;
                        }
                    }
                    j += 1;
                }
                if seg < end {
                    spans.push((seg, end, Token::String));
                }
            } else {
                spans.push((i, end, token));
            }
            i = end;
            continue;
        }
        // Numbers.
        if c.is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && (chars[j].is_alphanumeric() || matches!(chars[j], '.' | '_')) {
                // Stop "1.method()" from eating the call.
                if chars[j] == '.' && chars.get(j + 1).is_some_and(|ch| ch.is_alphabetic()) {
                    break;
                }
                j += 1;
            }
            spans.push((i, j, Token::Number));
            i = j;
            continue;
        }
        // Identifiers.
        if is_ident_start(c) {
            let j = ident_end(&chars, i);
            let word: String = chars[i..j].iter().collect();
            let next = chars[j..].iter().find(|ch| !ch.is_whitespace());
            let token = if keywords(lang).contains(&word.as_str()) {
                Some(Token::Keyword)
            } else if builtin_types(lang).contains(&word.as_str())
                || word.chars().next().is_some_and(char::is_uppercase)
            {
                Some(Token::Type)
            } else if next == Some(&'(')
                || (lang == Lang::Rust && next == Some(&'!'))
                || (lang == Lang::Toml && next == Some(&'='))
            {
                Some(Token::Function)
            } else {
                None
            };
            if let Some(token) = token {
                spans.push((i, j, token));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    spans
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn ident_end(chars: &[char], mut at: usize) -> usize {
    while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
        at += 1;
    }
    at
}

/// If a string starts at `i`, return its end (exclusive), setting
/// multiline state when it does not close on this line.
fn scan_string(lang: Lang, chars: &[char], i: usize, state: &mut State) -> Option<usize> {
    // Python triple-quoted.
    if lang == Lang::Python && (starts(chars, i, "\"\"\"") || starts(chars, i, "'''")) {
        let delim: &'static str = if chars[i] == '"' { "\"\"\"" } else { "'''" };
        let mut j = i + 3;
        while j < chars.len() {
            if starts(chars, j, delim) {
                return Some(j + 3);
            }
            j += 1;
        }
        *state = State::MultiString(delim);
        return Some(chars.len());
    }
    // Rust raw string r#"..."# (also r"..." and br#""# via the r check).
    if lang == Lang::Rust && chars[i] == 'r' {
        let mut j = i + 1;
        let mut hashes = 0;
        while j < chars.len() && chars[j] == '#' {
            hashes += 1;
            j += 1;
        }
        if j < chars.len() && chars[j] == '"' && (hashes > 0 || j == i + 1) {
            let close: String = std::iter::once('"')
                .chain(std::iter::repeat_n('#', hashes))
                .collect();
            let mut k = j + 1;
            while k < chars.len() {
                if starts(chars, k, &close) {
                    return Some(k + close.chars().count());
                }
                k += 1;
            }
            // Raw strings can span lines; approximate with a state the
            // closer check handles only for plain quotes. Rare enough
            // to leave the rest of the line as string.
            return Some(chars.len());
        }
        return None;
    }
    let quote = chars[i];
    let is_quote = match lang {
        Lang::Shell => matches!(quote, '"' | '\''),
        Lang::Toml => matches!(quote, '"' | '\''),
        // Rust/Go single quotes are char/rune literals: 'x', '\n'.
        Lang::Rust | Lang::Go => {
            quote == '"'
                || (quote == '\'' && chars.get(i + 2) == Some(&'\'')
                    || (quote == '\'' && chars.get(i + 1) == Some(&'\\')))
        }
        _ => matches!(quote, '"' | '\'' | '`'),
    };
    if !is_quote {
        return None;
    }
    // JS/TS template literals and Go raw strings span lines.
    let multiline = quote == '`' && matches!(lang, Lang::JsTs | Lang::Go);
    let mut j = i + 1;
    while j < chars.len() {
        match chars[j] {
            '\\' if quote != '`' || lang == Lang::JsTs => j += 2,
            c if c == quote => return Some(j + 1),
            _ => j += 1,
        }
    }
    if multiline {
        *state = State::MultiString("`");
    }
    Some(chars.len())
}

fn markdown_line(line: &str) -> Vec<HlSpan> {
    let chars: Vec<char> = line.chars().collect();
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return vec![(0, chars.len(), Token::Keyword)];
    }
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        return vec![(0, chars.len(), Token::Comment)];
    }
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == '`') {
                spans.push((i, i + rel + 2, Token::String));
                i += rel + 2;
                continue;
            }
        }
        if starts(&chars, i, "**") {
            let mut j = i + 2;
            while j + 1 < chars.len() && !starts(&chars, j, "**") {
                j += 1;
            }
            if j + 1 < chars.len() {
                spans.push((i, j + 2, Token::Type));
                i = j + 2;
                continue;
            }
        }
        if chars[i] == '[' {
            if let Some(rel) = chars[i..].iter().position(|&c| c == ']') {
                spans.push((i, i + rel + 1, Token::Function));
                i += rel + 1;
                continue;
            }
        }
        i += 1;
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(path: &str, text: &str) -> Vec<(String, Token)> {
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        highlight(path, &lines)
            .iter()
            .zip(&lines)
            .flat_map(|(spans, line)| {
                let chars: Vec<char> = line.chars().collect();
                spans
                    .iter()
                    .map(|(s, e, t)| (chars[*s..*e].iter().collect::<String>(), *t))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn rust_keywords_types_strings_comments_numbers() {
        let got = tokens(
            "src/main.rs",
            "pub fn tick(&mut self, dt: f64) -> bool { // step\n    let label = \"tick\"; let n = 25_000;\n    /* outer /* nested */ still */ self.count += 1;\n}",
        );
        assert!(got.contains(&("pub".into(), Token::Keyword)));
        assert!(got.contains(&("fn".into(), Token::Keyword)));
        assert!(got.contains(&("tick".into(), Token::Function)));
        assert!(got.contains(&("f64".into(), Token::Type)));
        assert!(got.contains(&("// step".into(), Token::Comment)));
        assert!(got.contains(&("\"tick\"".into(), Token::String)));
        assert!(got.contains(&("25_000".into(), Token::Number)));
        // Nested block comment closes only at the second */.
        assert!(got.contains(&(" outer /* nested */ still */".into(), Token::Comment)));
    }

    #[test]
    fn python_triple_string_and_decorator() {
        let got = tokens(
            "a.py",
            "@cache\ndef f():\n    s = \"\"\"one\ntwo\"\"\"\n    return None  # done",
        );
        assert!(got.contains(&("@cache".into(), Token::Type)));
        assert!(got.contains(&("def".into(), Token::Keyword)));
        assert!(got.contains(&("two\"\"\"".into(), Token::String)));
        assert!(got.contains(&("# done".into(), Token::Comment)));
    }

    #[test]
    fn unknown_extension_stays_plain_and_json_keys_are_types() {
        assert!(tokens("notes.xyz", "fn main() {}").is_empty());
        let got = tokens("a.json", "{\"name\": \"gev\", \"n\": 3, \"ok\": true}");
        assert!(got.contains(&("\"name\"".into(), Token::Type)));
        assert!(got.contains(&("\"gev\"".into(), Token::String)));
        assert!(got.contains(&("true".into(), Token::Keyword)));
    }

    #[test]
    fn shell_variables_and_markdown() {
        let got = tokens("run.sh", "export PATH=\"$HOME/bin:$PATH\" # setup");
        assert!(got.contains(&("$HOME".into(), Token::Type)));
        assert!(got.contains(&("export".into(), Token::Keyword)));
        let md = tokens("README.md", "# Title\nrun `gev open` now");
        assert!(md.contains(&("# Title".into(), Token::Keyword)));
        assert!(md.contains(&("`gev open`".into(), Token::String)));
    }
}
