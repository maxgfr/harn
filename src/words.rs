//! Literal shell-style words for command arguments and the restricted Bash matcher.

pub(crate) struct Segment<'a> {
    pub raw: &'a str,
    pub argv: Vec<String>,
}

/// Split quotes and backslash escapes without evaluating the text. Bash rules opt into
/// a stricter grammar and get one argv per simple pipeline/list component.
pub(crate) fn words(text: &str, bash: bool) -> Result<Vec<Segment<'_>>, &'static str> {
    let mut commands = Vec::new();
    let mut argv = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quoted_name = false;
    let mut quote = None;
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let escaped_equal =
            c == '\\' && quote != Some('\'') && matches!(chars.peek(), Some((_, '=')));
        if bash
            && (quoted_name && c == '=' || escaped_equal)
            && !word.contains('=')
            && argv.iter().all(|w: &String| w.contains('='))
            && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("ambiguous command assignment");
        }
        if quote == Some(c) {
            quote = None;
        } else if c == '\\' && quote != Some('\'') {
            quoted_name |= !word.contains('=');
            let (_, next) = chars.next().ok_or("unfinished escape")?;
            if next != '\n' {
                if quote == Some('"') && !matches!(next, '$' | '`' | '"' | '\\') {
                    word.push('\\');
                }
                word.push(next);
                started = true;
            }
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quoted_name |= !word.contains('=');
            quote = Some(c);
            started = true;
        } else if quote.is_none() && (matches!(c, ' ' | '\t') || (!bash && c.is_whitespace())) {
            if started {
                argv.push(std::mem::take(&mut word));
                started = false;
                quoted_name = false;
            }
        } else if bash && quote.is_none() && matches!(c, ';' | '|' | '&') {
            if started {
                argv.push(std::mem::take(&mut word));
                started = false;
                quoted_name = false;
            }
            if argv.is_empty() || (c == '&' && !matches!(chars.peek(), Some((_, '&')))) {
                return Err("unsupported shell operator");
            }
            if c != ';' && chars.peek().is_some_and(|(_, next)| *next == c) {
                chars.next();
            }
            commands.push(Segment {
                raw: &text[start..at],
                argv: std::mem::take(&mut argv),
            });
            start = chars.peek().map_or(text.len(), |(i, _)| *i);
        } else {
            if bash
                && ((quote != Some('\'') && matches!(c, '$' | '`'))
                    || (quote.is_none() && ("<>*?[]{}()!#~".contains(c) || c.is_control())))
            {
                return Err("unsupported shell syntax");
            }
            word.push(c);
            started = true;
        }
    }
    if quote.is_some() {
        return Err("unclosed quote");
    }
    if started {
        argv.push(word);
    }
    if bash && argv.is_empty() {
        return Err("expected simple command");
    }
    commands.push(Segment {
        raw: &text[start..],
        argv,
    });
    Ok(commands)
}
