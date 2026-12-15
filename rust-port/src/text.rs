//! Validation for user-entered text, preserving international writing systems.
#[derive(Debug, PartialEq, Eq)]
pub enum TextError {
    TooLong,
    ForbiddenCharacter,
}

pub fn validate_text(value: &str, max_chars: usize, multiline: bool) -> Result<(), TextError> {
    if value.chars().count() > max_chars || value.len() > max_chars.saturating_mul(4) {
        return Err(TextError::TooLong);
    }
    for ch in value.chars() {
        let cp = ch as u32;
        let allowed_multiline = multiline && matches!(ch, '\r' | '\n' | '\t');
        let noncharacter = (cp & 0xffff) >= 0xfffe || (0xfdd0..=0xfdef).contains(&cp);
        let hidden = (0x202a..=0x202e).contains(&cp)
            || (0x2066..=0x2069).contains(&cp)
            || matches!(cp, 0x200b | 0xfeff);
        if (ch.is_control() && !allowed_multiline)
            || matches!(cp, 0x2028 | 0x2029)
            || noncharacter
            || hidden
        {
            return Err(TextError::ForbiddenCharacter);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_many_languages() {
        for value in [
            "Artista Demo – Brano Esempio",
            "東京の例",
            "가상노래",
            "Пример",
            "Ελληνικά",
            "L'esempio",
        ] {
            assert_eq!(validate_text(value, 150, false), Ok(()));
        }
    }
    #[test]
    fn counts_unicode_characters_instead_of_bytes() {
        assert_eq!(validate_text("日本語", 3, false), Ok(()));
        assert_eq!(validate_text("日本語!", 3, false), Err(TextError::TooLong));
    }
    #[test]
    fn rejects_controls_and_direction_overrides() {
        for value in [
            "a\0b",
            "a\u{202e}b",
            "a\u{2066}b",
            "a\u{fdd0}b",
            "a\u{2028}b",
            "a\u{200b}b",
        ] {
            assert_eq!(
                validate_text(value, 150, false),
                Err(TextError::ForbiddenCharacter)
            );
        }
    }
    #[test]
    fn multiline_is_explicit() {
        assert_eq!(validate_text("uno\ndue\t tre", 150, true), Ok(()));
        assert_eq!(
            validate_text("uno\ndue", 150, false),
            Err(TextError::ForbiddenCharacter)
        );
    }
}
