use crate::{Error, Result};

/// Key/value pairs of one map entity, in file order.
#[derive(Clone, Debug, Default)]
pub struct Entity(Vec<(String, String)>);

impl Entity {
    pub fn get(&self, key: &str) -> Option<&str> {
        // A repeated key replaces the earlier one.
        let pair = self.0.iter().rev().find(|(k, _)| k == key);
        pair.map(|(_, value)| value.as_str())
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn class(&self) -> &str {
        self.get("classname").unwrap_or("")
    }

    pub fn number(&self, key: &str) -> Option<f32> {
        self.get(key)?
            .trim()
            .parse()
            .ok()
            .filter(|n: &f32| n.is_finite())
    }

    pub fn vector(&self, key: &str) -> Option<[f32; 3]> {
        let mut parts = self
            .get(key)?
            .split_whitespace()
            .map(|n| n.parse().ok().filter(|n: &f32| n.is_finite()));
        Some([parts.next()??, parts.next()??, parts.next()??])
    }
}

/// Parses the entity text of a map.
pub fn parse(text: &str) -> Result<Vec<Entity>> {
    let mut entities = Vec::new();
    let mut rest = text;
    while let Some(token) = next_token(&mut rest)? {
        if token != Token::Open {
            return Err(Error::invalid("expected { in entity text"));
        }
        let mut entity = Entity::default();
        loop {
            match next_token(&mut rest)? {
                Some(Token::Close) => break,
                Some(Token::Text(key)) => {
                    let Some(Token::Text(value)) = next_token(&mut rest)? else {
                        return Err(Error::invalid("entity key without a value"));
                    };
                    // Some maps have keys with trailing spaces.
                    entity.0.push((key.trim_end().into(), value.into()));
                }
                _ => return Err(Error::invalid("unterminated entity")),
            }
        }
        entities.push(entity);
    }
    Ok(entities)
}

#[derive(PartialEq)]
enum Token<'a> {
    Open,
    Close,
    Text(&'a str),
}

fn next_token<'a>(rest: &mut &'a str) -> Result<Option<Token<'a>>> {
    loop {
        *rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '\0');
        let Some(comment) = rest.strip_prefix("//") else {
            break;
        };
        *rest = comment.split_once('\n').map_or("", |(_, after)| after);
    }
    let token = if let Some(after) = rest.strip_prefix('{') {
        *rest = after;
        Token::Open
    } else if let Some(after) = rest.strip_prefix('}') {
        *rest = after;
        Token::Close
    } else if let Some(after) = rest.strip_prefix('"') {
        let (text, after) = after
            .split_once('"')
            .ok_or_else(|| Error::invalid("unterminated string in entity text"))?;
        *rest = after;
        Token::Text(text)
    } else if rest.is_empty() {
        return Ok(None);
    } else {
        return Err(Error::invalid("unquoted entity text"));
    };
    Ok(Some(token))
}
