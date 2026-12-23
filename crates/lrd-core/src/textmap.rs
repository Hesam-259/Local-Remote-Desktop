//! ASCII character -> logical key mapping for `InputEvent::Text`.

use lrd_proto::Key;

/// Map an ASCII character to a key and whether Shift is needed.
pub fn ascii_to_key(ch: char) -> Option<(Key, bool)> {
    let key = match ch {
        'a' => (Key::A, false),
        'b' => (Key::B, false),
        'c' => (Key::C, false),
        'd' => (Key::D, false),
        'e' => (Key::E, false),
        'f' => (Key::F, false),
        'g' => (Key::G, false),
        'h' => (Key::H, false),
        'i' => (Key::I, false),
        'j' => (Key::J, false),
        'k' => (Key::K, false),
        'l' => (Key::L, false),
        'm' => (Key::M, false),
        'n' => (Key::N, false),
        'o' => (Key::O, false),
        'p' => (Key::P, false),
        'q' => (Key::Q, false),
        'r' => (Key::R, false),
        's' => (Key::S, false),
        't' => (Key::T, false),
        'u' => (Key::U, false),
        'v' => (Key::V, false),
        'w' => (Key::W, false),
        'x' => (Key::X, false),
        'y' => (Key::Y, false),
        'z' => (Key::Z, false),
        'A' => (Key::A, true),
        'B' => (Key::B, true),
        'C' => (Key::C, true),
        'D' => (Key::D, true),
        'E' => (Key::E, true),
        'F' => (Key::F, true),
        'G' => (Key::G, true),
        'H' => (Key::H, true),
        'I' => (Key::I, true),
        'J' => (Key::J, true),
        'K' => (Key::K, true),
        'L' => (Key::L, true),
        'M' => (Key::M, true),
        'N' => (Key::N, true),
        'O' => (Key::O, true),
        'P' => (Key::P, true),
        'Q' => (Key::Q, true),
        'R' => (Key::R, true),
        'S' => (Key::S, true),
        'T' => (Key::T, true),
        'U' => (Key::U, true),
        'V' => (Key::V, true),
        'W' => (Key::W, true),
        'X' => (Key::X, true),
        'Y' => (Key::Y, true),
        'Z' => (Key::Z, true),
        '0' => (Key::Digit0, false),
        '1' => (Key::Digit1, false),
        '2' => (Key::Digit2, false),
        '3' => (Key::Digit3, false),
        '4' => (Key::Digit4, false),
        '5' => (Key::Digit5, false),
        '6' => (Key::Digit6, false),
        '7' => (Key::Digit7, false),
        '8' => (Key::Digit8, false),
        '9' => (Key::Digit9, false),
        ' ' => (Key::Space, false),
        '\n' | '\r' => (Key::Enter, false),
        '\t' => (Key::Tab, false),
        '-' => (Key::Minus, false),
        '_' => (Key::Minus, true),
        '=' => (Key::Equal, false),
        '+' => (Key::Equal, true),
        '[' => (Key::BracketLeft, false),
        '{' => (Key::BracketLeft, true),
        ']' => (Key::BracketRight, false),
        '}' => (Key::BracketRight, true),
        '\\' => (Key::Backslash, false),
        '|' => (Key::Backslash, true),
        ';' => (Key::Semicolon, false),
        ':' => (Key::Semicolon, true),
        '\'' => (Key::Quote, false),
        '"' => (Key::Quote, true),
        '`' => (Key::Backquote, false),
        '~' => (Key::Backquote, true),
        ',' => (Key::Comma, false),
        '<' => (Key::Comma, true),
        '.' => (Key::Period, false),
        '>' => (Key::Period, true),
        '/' => (Key::Slash, false),
        '?' => (Key::Slash, true),
        '!' => (Key::Digit1, true),
        '@' => (Key::Digit2, true),
        '#' => (Key::Digit3, true),
        '$' => (Key::Digit4, true),
        '%' => (Key::Digit5, true),
        '^' => (Key::Digit6, true),
        '&' => (Key::Digit7, true),
        '*' => (Key::Digit8, true),
        '(' => (Key::Digit9, true),
        ')' => (Key::Digit0, true),
        _ => return None,
    };
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_ascii_and_rejects_unicode() {
        assert_eq!(ascii_to_key('a'), Some((Key::A, false)));
        assert_eq!(ascii_to_key('A'), Some((Key::A, true)));
        assert_eq!(ascii_to_key('!'), Some((Key::Digit1, true)));
        assert_eq!(ascii_to_key(' '), Some((Key::Space, false)));
        assert_eq!(ascii_to_key('س'), None);
        assert_eq!(ascii_to_key('é'), None);
    }
}
