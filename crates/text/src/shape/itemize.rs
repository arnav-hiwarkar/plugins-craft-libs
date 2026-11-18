use unicode_script::{Script as UScript, UnicodeScript};

use crate::bidi::Paragraph;

use super::{Item, Options, Script};

pub(super) fn itemize(text: &str, options: &Options) -> Vec<Item> {
    let levels = Paragraph::new(text, options.base).into_levels();
    let scripts = resolved_scripts(text);
    let mut items: Vec<Item> = Vec::new();
    for ((start, c), script) in text.char_indices().zip(scripts) {
        let level = levels.get(start).copied().unwrap_or(0);
        let language = language_at(options, start);
        let end = start + c.len_utf8();
        match items.last_mut() {
            Some(item) if item.level == level && item.script == script && item.language == language => item.range.end = end,
            _ => items.push(Item { range: start..end, level, script, language }),
        }
    }
    items
}

fn language_at(options: &Options, byte: usize) -> Option<String> {
    options.languages.iter().rev().find(|span| span.range.contains(&byte)).map(|span| span.language.clone()).or_else(|| options.language.clone())
}

fn resolved_scripts(text: &str) -> Vec<Script> {
    let raw: Vec<Option<Script>> = text.chars().map(|c| real_script(c.script())).collect();
    let first = raw.iter().flatten().next().copied().unwrap_or(Script::COMMON);
    let mut current = first;
    raw.into_iter()
        .map(|s| {
            if let Some(s) = s {
                current = s;
            }
            current
        })
        .collect()
}

fn real_script(script: UScript) -> Option<Script> {
    match script {
        UScript::Common | UScript::Inherited | UScript::Unknown => None,
        other => {
            let name = other.short_name().as_bytes();
            let tag: [u8; 4] = name.try_into().ok()?;
            Some(Script(tag))
        }
    }
}
