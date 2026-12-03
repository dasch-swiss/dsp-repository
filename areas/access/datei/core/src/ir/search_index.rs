/// `c` is a tag capital, the character [`case_term`] writes for an ASCII
/// capital.
pub fn is_tag_capital(c: char) -> bool {
    u32::from(c)
        .checked_sub(TAG_OFFSET)
        .and_then(char::from_u32)
        .is_some_and(|ascii| ascii.is_ascii_uppercase())
}

/// The distance from an ASCII character to its Unicode tag character.
pub const TAG_OFFSET: u32 = 0xE0000;
