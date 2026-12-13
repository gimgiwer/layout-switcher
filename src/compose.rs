use super::Layout;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Default)]
struct Table {
    forward: HashMap<(u32, char), char>,
    reverse: HashMap<char, Vec<(u32, char)>>,
}
static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let mut table = Table::default();
    let rows: &[(u32, char, char)] = include!(concat!(env!("OUT_DIR"), "/compose.rs"));
    for &(a, b, c) in rows {
        table.forward.insert((a, b), c);
        table.reverse.entry(c).or_default().push((a, b));
    }
    table
});

fn mapped(c: char, from: &Layout, to: &Layout) -> Option<char> {
    let i = *from.char_to_idx.get(&c)?;
    *to.keys.get(i)?
}

fn expand(c: char, from: &Layout, to: &Layout) -> Option<String> {
    // A directly printable key has priority over every inferred sequence.
    for &(a, b) in TABLE.reverse.get(&c)? {
        let Some(last) = mapped(b, from, to) else {
            continue;
        };
        if let Some(first) = char::from_u32(a) {
            if let Some(key) = mapped(first, from, to) {
                if let Some(result) = TABLE.forward.get(&(key as u32, last)) {
                    return Some(result.to_string());
                }
            }
        } else {
            for (&i, &dead) in &from.dead {
                if dead != a {
                    continue;
                }
                if let Some(Some(first)) = to.keys.get(i) {
                    return Some(format!("{first}{last}"));
                }
                if let Some(result) = to
                    .dead
                    .get(&i)
                    .and_then(|key| TABLE.forward.get(&(*key, last)))
                {
                    return Some(result.to_string());
                }
            }
        }
    }
    None
}

pub(super) fn translate(text: &str, from: &Layout, to: &Layout) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(&i) = from.char_to_idx.get(&c) {
            if let Some(&dead) = to.dead.get(&i) {
                if let Some(next) = chars
                    .peek()
                    .and_then(|&b| mapped(b, from, to))
                    .and_then(|b| TABLE.forward.get(&(dead, b)))
                {
                    out.push(*next);
                    chars.next();
                    continue;
                }
            }
            out.push(mapped(c, from, to).unwrap_or(c));
        } else if let Some(pair) = expand(c, from, to) {
            out.push_str(&pair)
        } else {
            out.push(c)
        }
    }
    out
}

pub(super) fn has_dead_pair(layout: &Layout, c: char) -> bool {
    !layout.dead.is_empty()
        && TABLE.reverse.get(&c).is_some_and(|pairs| {
            pairs.iter().any(|(key, last)| {
                layout.char_to_idx.contains_key(last)
                    && layout.dead.values().any(|dead| dead == key)
            })
        })
}
