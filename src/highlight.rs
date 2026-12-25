//! Proste kolorowanie składni: komentarze, napisy, liczby i słowa kluczowe.

use std::ops::Range;

use eframe::egui::{Color32, FontId, TextFormat, text::LayoutJob};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Plain,
    Comment,
    Text,
    Number,
    Keyword,
    /// klucz w JSON/TOML/YAML albo nagłówek w Markdown
    Key,
}

struct Lang {
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    keywords: &'static str,
    /// napis albo słowo przed tym znakiem to klucz
    key: Option<char>,
}

const PLAIN: Lang = Lang { line: &[], block: None, quotes: "", keywords: "", key: None };

fn lang(ext: &str) -> Lang {
    let c = |keywords, quotes| Lang { line: &["//"], block: Some(("/*", "*/")), quotes, keywords, key: None };
    let hash = |keywords| Lang { line: &["#"], block: None, quotes: "\"'", keywords, key: None };
    match ext {
        "rs" => c("as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while", "\""),
        "js" | "mjs" | "ts" | "tsx" | "jsx" => c("async await break case catch class const continue default delete do else export extends false finally for from function if import in instanceof interface let new null of return static super switch this throw true try type typeof undefined var void while yield", "\"'`"),
        "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "go" | "kt" | "swift" | "php" => c("abstract auto bool boolean break byte case catch char class const continue default defer delete do double else enum extends false final finally float for func fun go if implements import int interface long namespace new nil null override package private protected public return short signed sizeof static string struct super switch template this throw true try typedef uint union unsigned using val var virtual void volatile while", "\"'`"),
        "css" | "scss" => Lang { line: &[], ..c("important media import keyframes", "\"'") },
        "py" => hash("and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield"),
        "sh" => hash("case do done elif else esac export fi for function if in local return then until while"),
        "ps1" | "psm1" => Lang { block: Some(("<#", "#>")), ..hash("break catch class continue do else elseif finally for foreach function if in param process return switch throw try until while") },
        "lua" | "luau" => Lang { line: &["--"], block: Some(("--[[", "]]")), quotes: "\"'", keywords: "and break continue do else elseif end export false for function if in local nil not or repeat return then true type until while", key: None },
        "sql" => Lang { line: &["--"], quotes: "'\"", keywords: "select SELECT from FROM where WHERE insert INSERT update UPDATE delete DELETE join JOIN create CREATE table TABLE and AND or OR not NOT null NULL order ORDER by BY group GROUP", ..c("", "") },
        "json" => Lang { quotes: "\"", keywords: "true false null", key: Some(':'), ..PLAIN },
        "toml" => Lang { key: Some('='), ..hash("true false") },
        "yaml" | "yml" => Lang { key: Some(':'), ..hash("true false null") },
        "ini" | "cfg" | "conf" | "env" | "properties" => Lang { line: &["#", ";"], quotes: "\"", keywords: "true false", key: Some('='), ..PLAIN },
        "bat" | "cmd" => Lang { line: &["::", "rem ", "REM "], quotes: "\"", keywords: "call echo else exit for goto if in not set setlocal endlocal start", ..PLAIN },
        "html" | "htm" | "xml" | "svg" => Lang { block: Some(("<!--", "-->")), quotes: "\"", ..PLAIN },
        _ => PLAIN,
    }
}

/// Czy w tym rodzaju pliku długie linie zawijać (tekst), czy przewijać (kod).
pub fn wraps(ext: &str) -> bool {
    matches!(ext, "txt" | "md" | "log")
}

/// Kawałki tekstu po kolei; razem pokrywają go w całości.
pub fn spans(text: &str, ext: &str) -> Vec<(Range<usize>, Kind)> {
    let mut out: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut push = |range: Range<usize>, kind: Kind| match out.last_mut() {
        Some(last) if last.1 == kind && last.0.end == range.start => last.0.end = range.end,
        _ => out.push((range, kind)),
    };
    let lang = lang(ext);
    let markdown = ext == "md";
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let first = rest.chars().next().unwrap_or(' ');
        let start_of_line = at == 0 || text.as_bytes()[at - 1] == b'\n';
        if markdown && start_of_line && first == '#' {
            let end = rest.find('\n').map_or(text.len(), |n| at + n);
            push(at..end, Kind::Key);
            at = end;
            continue;
        }
        // komentarz blokowy przed liniowym: "--[[" zaczyna się jak "--"
        if let Some((open, close)) = lang.block
            && rest.starts_with(open)
        {
            let end = rest[open.len()..].find(close).map_or(text.len(), |n| at + open.len() + n + close.len());
            push(at..end, Kind::Comment);
            at = end;
            continue;
        }
        if lang.line.iter().any(|mark| rest.starts_with(mark)) {
            let end = rest.find('\n').map_or(text.len(), |n| at + n);
            push(at..end, Kind::Comment);
            at = end;
            continue;
        }
        if lang.quotes.contains(first) {
            // napis kończy się na końcu linii, poza `szablonami`
            let mut end = text.len();
            let mut escaped = false;
            for (i, ch) in rest.char_indices().skip(1) {
                if ch == '\n' && first != '`' {
                    end = at + i;
                    break;
                }
                if !escaped && ch == first {
                    end = at + i + ch.len_utf8();
                    break;
                }
                escaped = !escaped && ch == '\\';
            }
            let key = lang.key == Some(':') && text[end..].trim_start().starts_with(':');
            push(at..end, if key { Kind::Key } else { Kind::Text });
            at = end;
            continue;
        }
        if first.is_alphanumeric() || first == '_' {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' && lang.key.is_some())).map_or(text.len(), |n| at + n);
            let word = &text[at..end];
            let is_key = lang.key.is_some_and(|mark| {
                text[end..].trim_start_matches([' ', '\t']).starts_with(mark)
                    && text[..at].rsplit('\n').next().is_some_and(|before| before.trim_start_matches([' ', '\t', '-']).is_empty())
            });
            let kind = if is_key {
                Kind::Key
            } else if first.is_ascii_digit() && !lang.quotes.is_empty() {
                Kind::Number
            } else if lang.keywords.split(' ').any(|k| k == word) {
                Kind::Keyword
            } else {
                Kind::Plain
            };
            push(at..end, kind);
            at = end;
            continue;
        }
        let end = at + first.len_utf8();
        push(at..end, Kind::Plain);
        at = end;
    }
    out
}

fn color(kind: Kind, dark: bool, plain: Color32) -> Color32 {
    let pick = |d: (u8, u8, u8), l: (u8, u8, u8)| {
        let (r, g, b) = if dark { d } else { l };
        Color32::from_rgb(r, g, b)
    };
    match kind {
        Kind::Plain => plain,
        Kind::Comment => pick((118, 138, 122), (100, 120, 104)),
        Kind::Text => pick((152, 210, 130), (40, 128, 50)),
        Kind::Number => pick((240, 180, 110), (170, 90, 10)),
        Kind::Keyword => pick((200, 150, 250), (130, 60, 190)),
        Kind::Key => pick((120, 185, 255), (20, 90, 190)),
    }
}

pub fn job(text: &str, ext: &str, size: f32, dark: bool, plain: Color32, wrap: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = if wraps(ext) { wrap } else { f32::INFINITY };
    for (range, kind) in spans(text, ext) {
        let format = TextFormat { font_id: FontId::monospace(size), color: color(kind, dark, plain), ..Default::default() };
        job.append(&text[range], 0.0, format);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of<'a>(text: &'a str, ext: &str, kind: Kind) -> Vec<&'a str> {
        spans(text, ext).into_iter().filter(|s| s.1 == kind).map(|s| &text[s.0]).collect()
    }

    #[test]
    fn colors_cover_the_whole_text() {
        let code = "fn main() { // zażółć\n let x = \"a\\\"b\"; 42 /* ą";
        let all: String = spans(code, "rs").into_iter().map(|s| &code[s.0]).collect();
        assert_eq!(all, code);
        assert_eq!(of(code, "rs", Kind::Keyword), ["fn", "let"]);
        assert_eq!(of(code, "rs", Kind::Comment), ["// zażółć", "/* ą"]);
        assert_eq!(of(code, "rs", Kind::Text), ["\"a\\\"b\""]);
        assert_eq!(of(code, "rs", Kind::Number), ["42"]);
        assert_eq!(of("{\"a\": \"b\"}", "json", Kind::Key), ["\"a\""]);
        assert_eq!(of("--[[ x\ny ]] local", "lua", Kind::Comment), ["--[[ x\ny ]]"]);
        assert_eq!(of("don't # nic", "txt", Kind::Plain), ["don't # nic"]);
    }
}
