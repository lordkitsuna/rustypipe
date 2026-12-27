//! Escaping text for HTML and Markdown

/// Replace all html control characters to make a string safe for inserting into HTML.
pub fn escape_html(input: &str) -> String {
    let mut buf = String::with_capacity(input.len());
    escape_html_append(input, &mut buf);
    buf
}

pub fn escape_html_append(input: &str, buf: &mut String) {
    for c in input.chars() {
        match c {
            '<' => buf.push_str("&lt;"),
            '>' => buf.push_str("&gt;"),
            '&' => buf.push_str("&amp;"),
            '"' => buf.push_str("&quot;"),
            '\'' => buf.push_str("&#x27;"),
            '\n' => buf.push_str("<br>"),
            _ => buf.push(c),
        };
    }
}

/// Make a URL safe for inserting into the parentheses of a Markdown link.
///
/// Without this, a closing parenthesis in the URL ends the link, and the rest of the URL is
/// read as Markdown.
pub fn escape_markdown_url(url: &str) -> String {
    let mut buf = String::with_capacity(url.len());
    for c in url.chars() {
        match c {
            ' ' => buf.push_str("%20"),
            '(' => buf.push_str("%28"),
            ')' => buf.push_str("%29"),
            '<' => buf.push_str("%3C"),
            '>' => buf.push_str("%3E"),
            '\\' => buf.push_str("%5C"),
            '`' => buf.push_str("%60"),
            // Never part of a valid URL
            c if c.is_ascii_control() => {}
            _ => buf.push(c),
        };
    }
    buf
}

/// Replace all markdown control characters to make a string safe for
/// inserting into Markdown.
pub fn escape_markdown(input: &str) -> String {
    let mut buf = String::with_capacity(input.len());
    escape_markdown_append(input, &mut buf);
    buf
}

pub fn escape_markdown_append(input: &str, buf: &mut String) {
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // A link which follows the text would become an image, which loads by itself
            '!' if chars.peek().is_none() => buf.push_str("\\!"),
            '<' => buf.push_str("&lt;"),
            '>' => buf.push_str("&gt;"),
            '\n' => buf.push_str("<br>"),
            '*' | '#' | '(' | ')' | '[' | ']' | '_' | '`' | '~' | '$' | '^' | '=' | ':' | '+'
            | '&' | '\\' => {
                buf.push('\\');
                buf.push(c);
            }
            _ => buf.push(c),
        };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn escape_markdown_keeps_entities_as_text() {
        assert_eq!(super::escape_markdown("&lt; R&B"), r"\&lt; R\&B");
        assert_eq!(super::escape_markdown("<"), "&lt;");
    }
}
