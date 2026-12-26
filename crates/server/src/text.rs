use std::collections::HashMap;

use formats::Bsp;

/// The texts of the rerelease, which its game code refers to as `$name`.
#[derive(Default)]
pub struct Texts(HashMap<String, String>);

impl Texts {
    /// Reads lines of the form `name = "text"`.
    pub fn parse(file: &str) -> Self {
        let entry = |line: &str| {
            let (name, value) = line.split_once('=')?;
            let value = value.trim().strip_prefix('"')?.strip_suffix('"')?;
            Some((name.trim().to_owned(), unescape(value)))
        };
        Self(file.lines().filter_map(entry).collect())
    }

    /// Looks up a `$name`. Other texts stay as they are.
    pub fn get<'a>(&'a self, text: &'a str) -> &'a str {
        text.strip_prefix('$')
            .and_then(|name| self.0.get(name.trim_end()))
            .map_or(text, String::as_str)
    }

    /// Name of a level for people.
    pub fn title(&self, bsp: &Bsp) -> String {
        let world = bsp.entities.first();
        let title = world.and_then(|e| e.get("message")).unwrap_or("");
        self.get(title).replace("\\n", "\n")
    }

    /// Joins the parts of a message. If the first is a known name, the others
    /// fill the gaps `{0}`, `{1}` and so on in its text.
    pub(crate) fn message(&self, parts: &[String]) -> String {
        let Some((first, rest)) = parts.split_first() else {
            return String::new();
        };
        let text = self.get(first);
        if text == first {
            return parts.iter().map(|part| self.get(part)).collect();
        }
        let mut text = text.to_owned();
        for (i, part) in rest.iter().enumerate() {
            text = text.replace(&format!("{{{i}}}"), self.get(part));
        }
        text
    }
}

fn unescape(text: &str) -> String {
    text.replace("\\n", "\n").replace("\\\"", "\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_gaps_and_leaves_plain_texts_alone() {
        let file = "// note\ngot = \"You got {0}\\n\"\nkey = \"the \\\"key\\\"\"\n";
        let texts = Texts::parse(file);
        let message = |parts: &[&str]| {
            let parts: Vec<String> = parts.iter().map(|&p| p.into()).collect();
            texts.message(&parts)
        };
        assert_eq!(message(&["$got", "$key"]), "You got the \"key\"\n");
        assert_eq!(
            message(&["You get ", "5", " health\n"]),
            "You get 5 health\n"
        );
        assert_eq!(message(&["$unknown"]), "$unknown");
        assert_eq!(message(&[]), "");
    }
}
