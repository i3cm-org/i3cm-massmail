//! Placeholders (MiniJinja) with escaping per body format.

use std::collections::HashMap;

use minijinja::{Environment, ErrorKind, UndefinedBehavior, Value};

use super::{Error, Row};

/// Convert CRLF and lone CR to LF (templates edited on Windows).
pub fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Escape every ASCII punctuation character with a backslash (CommonMark allows this for all of
/// them), so a value cannot introduce Markdown or HTML.
pub fn escape_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(if c == '\n' || c == '\r' { ' ' } else { c });
    }
    out
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[derive(Clone, Copy)]
pub enum Esc {
    Markdown,
    Html,
    None,
}

/// Fill placeholders; a missing field is an error.
pub fn fill(
    template: &str,
    name: &str,
    values: &Row,
    esc: Esc,
    extra: Option<(&str, Value)>,
) -> Result<String, Error> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_formatter(move |out, _state, value| {
        let raw = value.to_string();
        let s = if value.is_safe() {
            raw
        } else {
            match esc {
                Esc::Markdown => escape_markdown(&raw),
                Esc::Html => escape_html(&raw),
                Esc::None => raw,
            }
        };
        out.write_str(&s)
            .map_err(|_| minijinja::Error::new(ErrorKind::WriteFailure, "write failed"))
    });
    env.add_template(name, template)
        .map_err(|e| Error(format!("{name}: template syntax: {e:#}")))?;
    let mut ctx: HashMap<String, Value> = values
        .iter()
        .map(|(k, v)| (k.clone(), Value::from(v.clone())))
        .collect();
    if let Some((k, v)) = extra {
        ctx.insert(k.to_string(), v);
    }
    env.get_template(name)
        .and_then(|t| t.render(ctx))
        .map_err(|e| Error(format!("{name}: placeholder: {e:#}")))
}

/// `{{ content }}` with any spacing.
pub fn has_content_slot(s: &str) -> bool {
    let mut rest = s;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else { break };
        if after[..j].trim() == "content" {
            return true;
        }
        rest = &after[j + 2..];
    }
    false
}

/// The field names a template uses at the top level (`{{ Name }}`, `{% if Name %}`), for a
/// check against the columns of a list before anything is rendered.
pub fn variables(template: &str) -> Result<Vec<String>, Error> {
    let env = Environment::new();
    let t = env
        .template_from_str(template)
        .map_err(|e| Error(format!("template syntax: {e:#}")))?;
    let mut v: Vec<String> = t.undeclared_variables(false).into_iter().collect();
    v.sort();
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn markdown_values_cannot_inject() {
        let r = row(&[("Name", "*Bob* <b>")]);
        let s = fill("Hi {{ Name }}", "t", &r, Esc::Markdown, None).unwrap();
        assert_eq!(s, "Hi \\*Bob\\* \\<b\\>");
    }

    #[test]
    fn html_values_are_escaped() {
        let r = row(&[("Name", "<script>")]);
        let s = fill("<p>{{ Name }}</p>", "t", &r, Esc::Html, None).unwrap();
        assert_eq!(s, "<p>&lt;script&gt;</p>");
    }

    #[test]
    fn missing_field_is_an_error() {
        let e = fill("{{ Nope }}", "t", &Row::new(), Esc::None, None).unwrap_err();
        assert!(e.0.contains("placeholder"), "{e}");
    }

    #[test]
    fn content_slot_and_variables() {
        assert!(has_content_slot("<div>{{content}}</div>"));
        assert!(!has_content_slot("<div>{{ contents }}</div>"));
        assert_eq!(
            variables("{{ A }} {% if B %}{{ C }}{% endif %}").unwrap(),
            vec!["A", "B", "C"]
        );
    }
}
