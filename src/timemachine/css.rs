//! Style sheets of a saved page: every address in them becomes one of a saved file, or nothing.

use url::Url;

/// What an address in a style sheet becomes. `None`: nothing is shown there.
pub type Files<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Stands where a picture was that isn't saved. Nothing is loaded for it.
const NOTHING: &str = "url(\"data:,\")";
/// Small pictures that a sheet carries itself.
const MOST_INLINE: usize = 64 * 1024;

/// The sheet without comments, imports and addresses of the internet. `dark` is the look that the page
/// was saved in: it stays, whatever the look of the system is later.
pub fn clean(text: &str, base: &str, dark: bool, files: Files) -> String {
    let base = Url::parse(base).ok();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        let (end, instead) = match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'*') => (end_of_comment(bytes, i), String::new()),
            b'"' | b'\'' => {
                i = end_of_string(bytes, i);
                continue;
            }
            b'\\' => {
                i += 2;
                continue;
            }
            b'@' if starts_with(bytes, i, b"@import") => (end_of_import(bytes, i), String::new()),
            b'@' if starts_with(bytes, i, b"@charset") => (end_of_import(bytes, i), String::new()),
            b'u' | b'U' if starts_with(bytes, i, b"url(") && !is_name(bytes, i) => {
                let (address, end) = address(text, i + 4);
                (end, replaced(&address, base.as_ref(), files))
            }
            b'p' | b'P' if starts_with(bytes, i, b"prefers-color-scheme") && !is_name(bytes, i) => {
                let end = i + bytes[i..].iter().position(|b| matches!(b, b')' | b'{' | b';')).unwrap_or(bytes.len() - i);
                let asks_dark = text.get(i..end).is_some_and(|t| t.to_ascii_lowercase().contains("dark"));
                (end, (if asks_dark == dark { "min-width:0" } else { "max-width:0" }).to_string())
            }
            _ => {
                i += 1;
                continue;
            }
        };
        // Every place where something was found is an ASCII letter, so both cuts are whole letters.
        out.push_str(text.get(copied..i).unwrap_or_default());
        out.push_str(&instead);
        i = end.max(i + 1);
        copied = i;
    }
    out.push_str(text.get(copied..).unwrap_or_default());
    out
}

/// The addresses of the fonts of these families (the first file of each).
pub fn fonts(text: &str, base: &str, families: &[String]) -> Vec<String> {
    let base = Url::parse(base).ok();
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    for (at, _) in lower.match_indices("@font-face") {
        let Some(rule) = text.get(at..).and_then(|t| t.split('}').next()) else { continue };
        let small = rule.to_ascii_lowercase();
        let named = |f: &String| small.contains(&f.to_ascii_lowercase());
        if !families.iter().any(named) {
            continue;
        }
        // The ones for other alphabets than the page needs are many: the basic letters are enough.
        if small.split_once("unicode-range:").is_some_and(|(_, range)| !covers_letters(range)) {
            continue;
        }
        let Some(start) = small.find("url(") else { continue };
        let (address, _) = address(rule, start + 4);
        found.extend(resolve(&address, base.as_ref()));
    }
    found
}

fn covers_letters(range: &str) -> bool {
    let start = range.split([',', ';']).next().unwrap_or_default().trim().trim_start_matches("u+");
    let first = start.split('-').next().unwrap_or_default().replace('?', "0");
    u32::from_str_radix(&first, 16).is_ok_and(|first| first <= 0x41)
}

fn starts_with(bytes: &[u8], at: usize, word: &[u8]) -> bool {
    bytes.get(at..at + word.len()).is_some_and(|b| b.eq_ignore_ascii_case(word))
}

/// Whether the letter at `at` goes on with a name (`myurl(`).
fn is_name(bytes: &[u8], at: usize) -> bool {
    at.checked_sub(1).is_some_and(|i| bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_') || bytes[i] >= 0x80)
}

fn end_of_comment(bytes: &[u8], at: usize) -> usize {
    bytes[at + 2..].windows(2).position(|w| w == b"*/").map_or(bytes.len(), |n| at + 2 + n + 2)
}

fn end_of_string(bytes: &[u8], at: usize) -> usize {
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' => return i,
            b if b == bytes[at] => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

fn end_of_import(bytes: &[u8], at: usize) -> usize {
    let mut i = at;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = end_of_string(bytes, i),
            // The address of an import can hold a `;` of its own.
            b'(' => i += bytes[i..].iter().position(|&b| b == b')').unwrap_or(bytes.len() - i),
            b';' => return i + 1,
            b'{' | b'}' => return i,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The address in `url(…)` from behind the bracket, and where the bracket closes.
fn address(text: &str, from: usize) -> (String, usize) {
    let bytes = text.as_bytes();
    let start = from + bytes[from..].iter().take_while(|b| b.is_ascii_whitespace()).count();
    let quoted = matches!(bytes.get(start), Some(b'"' | b'\''));
    let end = if quoted {
        end_of_string(bytes, start)
    } else {
        let mut i = start;
        while i < bytes.len() && bytes[i] != b')' {
            i += if bytes[i] == b'\\' { 2 } else { 1 };
        }
        i.min(bytes.len())
    };
    let inside = if quoted { text.get(start + 1..end.saturating_sub(1)) } else { text.get(start..end).map(str::trim) };
    let close = end + bytes.get(end..).unwrap_or_default().iter().position(|&b| b == b')').map_or(0, |n| n + 1);
    (unescaped(inside.unwrap_or_default()), close.max(end))
}

/// `\)` and `\00002f ` as the letters they stand for.
fn unescaped(text: &str) -> String {
    if !text.contains('\\') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut code = String::new();
        while code.len() < 6
            && let Some(digit) = letters.next_if(char::is_ascii_hexdigit)
        {
            code.push(digit);
        }
        if code.is_empty() {
            out.extend(letters.next().filter(|&c| c != '\n'));
        } else {
            letters.next_if(|c| c.is_ascii_whitespace());
            out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
        }
    }
    out
}

fn resolve(address: &str, base: Option<&Url>) -> Option<String> {
    let url = match base {
        Some(base) => base.join(address).ok()?,
        None => Url::parse(address).ok()?,
    };
    matches!(url.scheme(), "http" | "https").then(|| url.into())
}

fn replaced(address: &str, base: Option<&Url>, files: Files) -> String {
    let small = address.get(..11).unwrap_or(address).to_ascii_lowercase();
    if address.starts_with('#') || (small.starts_with("data:") && is_kept_inline(address)) {
        return format!("url(\"{}\")", address.replace('\\', "\\\\").replace('"', "\\\"").replace(['\n', '\r'], ""));
    }
    resolve(address, base).and_then(|url| files(&url)).map_or_else(|| NOTHING.to_string(), |file| format!("url(\"{file}\")"))
}

fn is_kept_inline(address: &str) -> bool {
    let kind = address.get(5..).unwrap_or_default().trim_start().to_ascii_lowercase();
    address.len() <= MOST_INLINE && ["image/", "font/", "application/font", "application/x-font"].iter().any(|k| kind.starts_with(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(text: &str) -> String {
        clean(text, "https://a.example/css/main.css", true, &|url| {
            (url == "https://a.example/img/logo.png").then(|| "/blob/12".to_string())
        })
    }

    #[test]
    fn no_address_of_the_internet_stays() {
        assert_eq!(cleaned("a{background:url(../img/logo.png) no-repeat}"), "a{background:url(\"/blob/12\") no-repeat}");
        assert_eq!(cleaned("a{background:URL( '/img/logo.png' )}"), "a{background:url(\"/blob/12\")}");
        assert_eq!(cleaned("a{background:url(https://t.example/x.gif?a=(1\\))}b{}"), "a{background:url(\"data:,\")}b{}");
        assert_eq!(cleaned("a{b:u\\rl(x)}"), "a{b:u\\rl(x)}", "the engine reads it as `url`, and the page's rules stop it");
        assert_eq!(cleaned("a{b:url(\\68ttps://t.example/x)}"), "a{b:url(\"data:,\")}");
        assert_eq!(cleaned("a{filter:url(#blur)}"), "a{filter:url(\"#blur\")}");
        assert_eq!(cleaned("a{b:url(data:image/png;base64,AA==)}"), "a{b:url(\"data:image/png;base64,AA==\")}");
        assert_eq!(cleaned("a{b:url(data:text/html,x)}"), "a{b:url(\"data:,\")}");
        assert_eq!(cleaned("a{b:myurl(x)}"), "a{b:myurl(x)}");
    }

    #[test]
    fn imports_comments_and_open_ends() {
        assert_eq!(cleaned("@import url(\"x;y.css\") screen;a{}"), "a{}");
        assert_eq!(cleaned("@charset \"utf-8\";@IMPORT 'x.css';a{}/* url(x) */b{}"), "a{}b{}");
        assert_eq!(cleaned("a{content:\"url(x) /* @import\"}"), "a{content:\"url(x) /* @import\"}");
        for odd in ["url(", "a{b:url(\"x", "/*", "@import", "@import 'x", "\\", "a{b:url(\\", "é url(é) ü", "url('é')", "prefers-color-scheme", "\"\\"] {
            let _ = cleaned(odd);
        }
    }

    #[test]
    fn the_page_keeps_the_look_it_had() {
        let sheet = "@media (prefers-color-scheme: dark){a{}}@media (prefers-color-scheme:light){b{}}";
        assert_eq!(cleaned(sheet), "@media (min-width:0){a{}}@media (max-width:0){b{}}");
        assert_eq!(clean(sheet, "", false, &|_| None), "@media (max-width:0){a{}}@media (min-width:0){b{}}");
    }

    #[test]
    fn only_fonts_that_the_page_uses() {
        let sheet = "@font-face{font-family:Inter;src:url(i-cyr.woff2);unicode-range:U+0400-04FF}\
            @font-face{font-family:'Inter';src:url(i.woff2) format('woff2'),url(i.woff);unicode-range:U+0000-00FF}\
            @font-face{font-family:Other;src:url(o.woff2)}";
        assert_eq!(fonts(sheet, "https://a.example/f/x.css", &["inter".into()]), ["https://a.example/f/i.woff2"]);
    }
}
