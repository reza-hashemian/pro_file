//! Comparing names the way a person reads them, in Persian and in English.

/// One spelling for letters that look the same: Arabic ي and ك, digits, accents.
fn fold(c: char) -> Option<char> {
    Some(match c {
        'ي' | 'ى' | 'ئ' => 'ی',
        'ك' => 'ک',
        'ة' | 'ۀ' => 'ه',
        'ؤ' => 'و',
        'أ' | 'إ' | 'ٱ' | 'آ' => 'ا',
        '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
        '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
        // Tatweel, short vowels and direction marks.
        'ـ' | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{200D}'..='\u{200F}' => return None,
        _ => c,
    })
}

/// A search text, ready to be compared with many names.
pub struct Needle(Vec<String>);

/// Half-spaces are typed in many ways, so a name is seen both without them and
/// with a space instead.
fn spellings(text: &str) -> [String; 2] {
    let spell = |half_space: &str| {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if c == '\u{200C}' {
                out.push_str(half_space);
            } else if let Some(c) = fold(c) {
                out.extend(c.to_lowercase());
            }
        }
        out
    };
    [spell(""), spell(" ")]
}

impl Needle {
    pub fn new(text: &str) -> Self {
        let mut all = spellings(text.trim()).to_vec();
        all.dedup();
        Self(all)
    }

    pub fn is_empty(&self) -> bool {
        self.0[0].is_empty()
    }

    pub fn found_in(&self, name: &str) -> bool {
        let names = spellings(name);
        self.0.iter().any(|n| names.iter().any(|x| x.contains(n)))
    }
}

const PERSIAN: &str = "ءاآبپتثجچحخدذرزژسشصضطظعغفقکگلمنوهی";

/// Sorting by this puts `2` before `10` in either script, and پ after ب
/// instead of after ی, where Unicode has it.
pub fn sort_key(name: &str) -> Vec<u32> {
    const DIGITS: u32 = 1 << 24;
    const LETTER: u32 = 2 << 24;
    const PERSIAN_LETTER: u32 = 3 << 24;
    let mut key = Vec::with_capacity(name.len());
    let mut chars = name.chars().filter_map(|c| match c {
        'آ' => Some(c),
        _ => fold(c),
    });
    let mut next = chars.next();
    while let Some(c) = next {
        if c.is_ascii_digit() {
            let mut digits = Vec::new();
            while let Some(d) = next.and_then(|c| c.to_digit(10)) {
                if d != 0 || !digits.is_empty() {
                    digits.push(d);
                }
                next = chars.next();
            }
            // Longer number, larger number.
            key.push(DIGITS | digits.len() as u32);
            key.extend(digits);
            continue;
        }
        if let Some(rank) = PERSIAN.chars().position(|p| p == c) {
            key.push(PERSIAN_LETTER | rank as u32);
        } else if c.is_alphabetic() {
            key.extend(c.to_lowercase().map(|c| LETTER | c as u32));
        } else {
            key.push(c as u32);
        }
        next = chars.next();
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_how_it_was_typed() {
        let found = |needle: &str, name: &str| Needle::new(needle).found_in(name);
        assert!(found("كتابي", "کتابی.pdf"));
        assert!(found("میشود", "چه می‌شود.txt"));
        assert!(found("می شود", "چه می‌شود.txt"));
        assert!(found("می‌شود", "چه می شود.txt"));
        assert!(found("۱۲", "file12.TXT") && found("12", "فصل ۱۲"));
        assert!(found("readme", "README.md"));
        assert!(!found("متن", "کتاب"));
        assert!(Needle::new(" \u{200C}").found_in("x") == Needle::new("").found_in("x"));
    }

    #[test]
    fn natural_order() {
        let mut names = vec![
            "فصل ۱۰",
            "file10",
            "فصل ۲",
            "یک",
            "file2",
            "پدر",
            "بابا",
            "گل",
            "کتاب",
            "آب",
            "07-x",
            "7-a",
            "File3",
            "تلگرام",
        ];
        names.sort_by_key(|n| sort_key(n));
        assert_eq!(
            names,
            [
                "7-a",
                "07-x",
                "file2",
                "File3",
                "file10",
                "آب",
                "بابا",
                "پدر",
                "تلگرام",
                "فصل ۲",
                "فصل ۱۰",
                "کتاب",
                "گل",
                "یک"
            ]
        );
    }
}
