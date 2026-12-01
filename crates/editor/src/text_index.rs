//! Text positions in commands are character indices: counts of Unicode
//! scalar values from the start of the text (as Python's `str` indexing or
//! JavaScript's `Array.from(text)` count them), never UTF-8 bytes. They are
//! what an agent can count reliably. Core's caret API works in UTF-8 byte
//! offsets; these two functions convert at the boundary.

/// The byte offset in `text` of the character at `index`, or the text's
/// length when `index` is past its end.
pub fn byte_offset(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(byte, _)| byte)
}

/// The character index of the byte offset `byte` in `text`. An offset inside
/// a character counts that character; past the end gives the character
/// count.
pub fn character_index(text: &str, byte: usize) -> usize {
    text.char_indices()
        .take_while(|(start, _)| *start < byte)
        .count()
}
