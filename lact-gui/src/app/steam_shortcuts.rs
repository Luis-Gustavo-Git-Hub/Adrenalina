//! Parse Steam binary shortcuts and update only the selected launch-options bytes.

#[derive(Debug, PartialEq)]
pub(super) struct Shortcut {
    pub id: u32,
    pub title: String,
    pub executable: String,
    pub icon: String,
}

enum Value {
    Object(Vec<(String, Value)>, usize),
    Text(String, std::ops::Range<usize>),
    Number(u32),
    Other,
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Reader<'_> {
    fn take(&mut self, length: usize) -> Result<&[u8], String> {
        let end = self
            .position
            .checked_add(length)
            .ok_or("shortcut size overflow")?;
        let value = self
            .bytes
            .get(self.position..end)
            .ok_or("truncated shortcuts.vdf")?;
        self.position = end;
        Ok(value)
    }

    fn text(&mut self) -> Result<String, String> {
        let length = self.bytes[self.position..]
            .iter()
            .position(|byte| *byte == 0)
            .ok_or("unterminated shortcuts.vdf string")?;
        let value = String::from_utf8_lossy(self.take(length)?).into_owned();
        self.take(1)?;
        Ok(value)
    }

    fn object(&mut self, depth: usize) -> Result<Vec<(String, Value)>, String> {
        if depth > 32 {
            return Err("shortcuts.vdf nesting limit exceeded".into());
        }
        let mut fields = Vec::new();
        loop {
            let kind = self.take(1)?[0];
            if kind == 8 {
                return Ok(fields);
            }
            let key = self.text()?;
            let value = match kind {
                0 => {
                    let fields = self.object(depth + 1)?;
                    Value::Object(fields, self.position - 1)
                }
                1 => {
                    let start = self.position;
                    let text = self.text()?;
                    Value::Text(text, start..self.position - 1)
                }
                2 => Value::Number(u32::from_le_bytes(self.take(4)?.try_into().unwrap())),
                3 | 4 | 6 => {
                    self.take(4)?;
                    Value::Other
                }
                7 | 10 => {
                    self.take(8)?;
                    Value::Other
                }
                _ => return Err(format!("unsupported shortcuts.vdf field type {kind}")),
            };
            fields.push((key, value));
        }
    }
}

pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Shortcut>, String> {
    if bytes.len() > 16 * 1024 * 1024 {
        return Err("shortcuts.vdf exceeds size limit".into());
    }
    let root = Reader { bytes, position: 0 }.object(0)?;
    let Some(Value::Object(entries, _)) = root
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("shortcuts"))
        .map(|(_, value)| value)
    else {
        return Ok(Vec::new());
    };
    let mut result = Vec::new();
    for (_, entry) in entries {
        let Value::Object(fields, _) = entry else {
            continue;
        };
        let field = |name: &str| {
            fields
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value)
        };
        let text = |name: &str| match field(name) {
            Some(Value::Text(value, _)) => value.clone(),
            _ => String::new(),
        };
        let Some(Value::Number(id)) = field("appid") else {
            continue;
        };
        let title = text("appname");
        if title.trim().is_empty() {
            continue;
        }
        result.push(Shortcut {
            id: *id,
            title,
            executable: text("exe"),
            icon: text("icon"),
        });
    }
    Ok(result)
}

/// Byte-preserving edit: unrelated fields, tags, and other games stay untouched.
pub(super) fn launch_options(bytes: &[u8], id: u32) -> Result<String, String> {
    let (options, _) = options_location(bytes, id)?;
    Ok(options.map(|(_, text)| text).unwrap_or_default())
}

pub(super) fn update_launch_options(
    bytes: &[u8],
    id: u32,
    options: &str,
) -> Result<Vec<u8>, String> {
    if options.contains('\0') {
        return Err("Launch options contain NUL".into());
    }
    let (current, end) = options_location(bytes, id)?;
    let mut result = bytes.to_vec();
    if let Some((range, _)) = current {
        result.splice(range, options.bytes());
    } else {
        let mut field = b"\x01LaunchOptions\0".to_vec();
        field.extend_from_slice(options.as_bytes());
        field.push(0);
        result.splice(end..end, field);
    }
    if launch_options(&result, id)? != options {
        return Err("Shortcut update verification failed".into());
    }
    Ok(result)
}

type OptionsLocation = (Option<(std::ops::Range<usize>, String)>, usize);
fn options_location(bytes: &[u8], id: u32) -> Result<OptionsLocation, String> {
    // Validate size/types/nesting before collecting offsets.
    parse(bytes)?;
    let root = Reader { bytes, position: 0 }.object(0)?;
    let mut found = None;
    for (key, value) in root {
        if !key.eq_ignore_ascii_case("shortcuts") {
            continue;
        }
        let Value::Object(entries, _) = value else {
            continue;
        };
        for (_, entry) in entries {
            let Value::Object(fields, end) = entry else {
                continue;
            };
            if !fields.iter().any(|(key, value)| {
                key.eq_ignore_ascii_case("appid")
                    && matches!(value, Value::Number(value) if *value == id)
            }) {
                continue;
            }
            if found.is_some() {
                return Err("Duplicate shortcut AppID".into());
            }
            let mut options = None;
            for (key, value) in fields {
                if !key.eq_ignore_ascii_case("LaunchOptions") {
                    continue;
                }
                if options.is_some() {
                    return Err("Duplicate LaunchOptions field".into());
                }
                let Value::Text(text, range) = value else {
                    return Err("Invalid shortcut LaunchOptions type".into());
                };
                options = Some((range, text));
            }
            found = Some((options, end));
        }
    }
    found.ok_or_else(|| format!("Steam shortcut {id} not found"))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/steam_shortcuts/shortcuts.vdf");

    #[test]
    fn edits_only_the_selected_shortcut_and_preserves_original_bytes() {
        let updated =
            update_launch_options(FIXTURE, 0xf1234567, "MANGOHUD=1 %command% --name 'ação'")
                .unwrap();
        assert_eq!(parse(&updated).unwrap(), parse(FIXTURE).unwrap());
        assert_eq!(
            launch_options(&updated, 0xf1234567).unwrap(),
            "MANGOHUD=1 %command% --name 'ação'"
        );
        assert_eq!(launch_options(&updated, 0xa0000001).unwrap(), "");
        let replaced = update_launch_options(&updated, 0xf1234567, "new %command%").unwrap();
        assert_eq!(
            launch_options(&replaced, 0xf1234567).unwrap(),
            "new %command%"
        );
        assert_eq!(
            update_launch_options(&replaced, 0xf1234567, "new %command%").unwrap(),
            replaced
        );
        let (Some((range, _)), _) = options_location(&updated, 0xf1234567).unwrap() else {
            panic!("options missing")
        };
        // Removing the inserted field restores the entire original file exactly.
        let mut restored = updated.clone();
        restored.drain(range.start - b"\x01LaunchOptions\0".len()..range.end + 1);
        assert_eq!(restored, FIXTURE);
    }

    #[test]
    fn refuses_missing_ids_and_nul_without_changing_the_input() {
        assert!(update_launch_options(FIXTURE, 1, "x").is_err());
        assert!(update_launch_options(FIXTURE, 0xf1234567, "x\0y").is_err());
        assert!(update_launch_options(&FIXTURE[..20], 0xf1234567, "x").is_err());
    }

    #[test]
    fn reads_unsigned_ids_mixed_case_strings_and_nested_tags() {
        let games = parse(FIXTURE).unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].id, 0xf1234567);
        assert_eq!(games[0].title, "Fixture Non-Steam Game");
        assert_eq!(games[0].executable, "\"/games/Fixture Game/game.exe\"");
        assert_eq!(games[1].title, "Outro jogo — teste");
    }

    #[test]
    fn rejects_truncated_files_without_partial_results() {
        for length in 0..FIXTURE.len() {
            assert!(
                parse(&FIXTURE[..length]).is_err(),
                "accepted {length} bytes"
            );
        }
    }

    #[test]
    fn rejects_unsupported_types_and_excessive_nesting() {
        assert!(parse(b"\xffbad\0").is_err());
        let mut bytes = b"\0x\0".repeat(34);
        bytes.extend([8; 35]);
        assert!(parse(&bytes).is_err());
    }
}
