//! Search on the cover wall, for a panel without a keyboard: the text typed on
//! the card's letter pad, the items it matches and the keys that can follow.
//! A text matches a name or an artist from the start of a word, running on into
//! the next words; case, accents and punctuation are ignored.

use crate::wall::WallItem;
use std::collections::HashSet;

/// A key of the letter pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub label: char,
    /// Whether adding it to the text would still match something.
    pub enabled: bool,
}

/// The search of one wall.
#[derive(Debug, Clone, Default)]
pub struct WallSearch {
    /// Name and artist of each item.
    index: Vec<[Field; 2]>,
    text: String,
    open: bool,
    shown: Vec<usize>,
}

impl WallSearch {
    /// Index the items again and apply the current text; text that no longer
    /// matches anything is cleared (the pad stays as it was).
    pub fn set_items(&mut self, items: &[WallItem]) {
        self.index = items
            .iter()
            .map(|i| {
                [
                    Field::new(&i.name),
                    Field::new(i.artist.as_deref().unwrap_or_default()),
                ]
            })
            .collect();
        if !self.matches_any(&self.text) {
            self.text.clear();
        }
        self.filter();
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    /// Clear the text and close the pad.
    pub fn close(&mut self) {
        self.open = false;
        self.text.clear();
        self.filter();
    }

    /// Add a character; false (and no change) if it would match nothing.
    pub fn push(&mut self, c: char) -> bool {
        let mut text = self.text.clone();
        text.push(c);
        if !self.matches_any(&text) {
            return false;
        }
        self.text = text;
        self.filter();
        true
    }

    /// Remove the last character, if any.
    pub fn erase(&mut self) {
        self.text.pop();
        self.filter();
    }

    /// Take over text and open state from before a rebuild; call before `set_items`.
    pub fn resume(&mut self, text: &str, open: bool) {
        self.text = text.to_string();
        self.open = open;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Indexes into the items, in their order: position on screen → item.
    pub fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// A to Z, then 0 to 9 if any name or artist has a digit.
    pub fn keys(&self) -> Vec<Key> {
        let fields = || self.index.iter().flatten();
        let next: HashSet<char> = fields()
            .flat_map(|f| f.after(&self.text))
            .filter_map(|rest| rest.chars().next())
            .collect();
        let digits = fields().any(|f| f.letters.bytes().any(|b| b.is_ascii_digit()));
        ('A'..='Z')
            .chain(('0'..='9').filter(|_| digits))
            .map(|label| Key {
                label,
                enabled: next.contains(&label),
            })
            .collect()
    }

    fn matches_any(&self, text: &str) -> bool {
        self.index.iter().any(|fields| matches(fields, text))
    }

    fn filter(&mut self) {
        self.shown = (0..self.index.len())
            .filter(|&i| matches(&self.index[i], &self.text))
            .collect();
    }
}

/// No text matches every item, also one with nothing that can be typed.
fn matches(fields: &[Field; 2], text: &str) -> bool {
    text.is_empty() || fields.iter().any(|f| f.after(text).next().is_some())
}

/// A name or artist as it is searched.
#[derive(Debug, Clone, Default)]
struct Field {
    /// Its letters and digits, `A-Z0-9` only, words run together.
    letters: String,
    /// Where each word starts in `letters`.
    words: Vec<usize>,
}

impl Field {
    fn new(s: &str) -> Self {
        let mut field = Field::default();
        let mut new_word = true;
        for c in s.chars() {
            let at = field.letters.len();
            if !fold(c, &mut field.letters) {
                new_word = true;
            } else if new_word && field.letters.len() > at {
                field.words.push(at);
                new_word = false;
            }
        }
        field
    }

    /// What follows `text` at each word that starts with it.
    fn after<'a>(&'a self, text: &'a str) -> impl Iterator<Item = &'a str> {
        self.words
            .iter()
            .filter_map(move |&at| self.letters[at..].strip_prefix(text))
    }
}

/// Append what `c` is typed as on the pad, which for an apostrophe, a combining
/// mark or a letter of another script is nothing; false if `c` ends the word.
fn fold(c: char, letters: &mut String) -> bool {
    if c.is_ascii_alphanumeric() {
        letters.push(c.to_ascii_uppercase());
    } else if let Some(base) = latin(c) {
        letters.push_str(base);
    } else {
        return matches!(c, '\'' | '’' | 'ʼ' | '\u{300}'..='\u{36f}') || c.is_alphabetic();
    }
    true
}

/// The base letters of an accented Latin letter: U+00C0 to U+017F, and those of
/// Romanian and Vietnamese beyond it.
fn latin(c: char) -> Option<&'static str> {
    Some(match c {
        'À'..='Å' | 'à'..='å' | 'Ā'..='ą' | 'Ạ'..='ặ' => "A",
        'Æ' | 'æ' => "AE",
        'Ç' | 'ç' | 'Ć'..='č' => "C",
        'Ð' | 'ð' | 'Ď'..='đ' => "D",
        'È'..='Ë' | 'è'..='ë' | 'Ē'..='ě' | 'Ẹ'..='ệ' => "E",
        'Ĝ'..='ģ' => "G",
        'Ĥ'..='ħ' => "H",
        'Ì'..='Ï' | 'ì'..='ï' | 'Ĩ'..='ı' | 'Ỉ'..='ị' => "I",
        'Ĳ' | 'ĳ' => "IJ",
        'Ĵ' | 'ĵ' => "J",
        'Ķ'..='ĸ' => "K",
        'Ĺ'..='ł' => "L",
        'Ñ' | 'ñ' | 'Ń'..='ŋ' => "N",
        'Ò'..='Ö' | 'Ø' | 'ò'..='ö' | 'ø' | 'Ō'..='ő' | 'Ơ' | 'ơ' | 'Ọ'..='ợ' => "O",
        'Œ' | 'œ' => "OE",
        'Ŕ'..='ř' => "R",
        'Ś'..='š' | 'ſ' | 'Ș' | 'ș' => "S",
        'ß' => "SS",
        'Ţ'..='ŧ' | 'Ț' | 'ț' => "T",
        'Þ' | 'þ' => "TH",
        'Ù'..='Ü' | 'ù'..='ü' | 'Ũ'..='ų' | 'Ư' | 'ư' | 'Ụ'..='ự' => "U",
        'Ŵ' | 'ŵ' => "W",
        'Ý' | 'ý' | 'ÿ' | 'Ŷ'..='Ÿ' | 'Ỳ'..='ỹ' => "Y",
        'Ź'..='ž' => "Z",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(pairs: &[(&str, &str)]) -> Vec<WallItem> {
        pairs
            .iter()
            .map(|&(name, artist)| WallItem {
                name: name.into(),
                artist: (!artist.is_empty()).then(|| artist.into()),
                ..WallItem::default()
            })
            .collect()
    }

    /// What is shown after typing `text`, every key of which must be accepted.
    fn found(items: &[WallItem], text: &str) -> Vec<usize> {
        let mut s = WallSearch::default();
        s.set_items(items);
        for c in text.chars() {
            assert!(s.push(c), "{c} of {text} is refused");
        }
        s.shown().to_vec()
    }

    #[test]
    fn finds_title_or_artist() {
        let it = items(&[
            ("Beach Days", "Coastal Static"),
            ("Abbey Road", "The Beatles"),
            ("Low Boats", "Orla Finch"),
        ]);
        assert_eq!(found(&it, "BEA"), [0, 1]); // one by title, one by artist
        assert_eq!(found(&it, "ROAD"), [1]); // title only
        assert_eq!(found(&it, "ORLA"), [2]); // artist only
        assert_eq!(found(&it, "THEB"), [1]); // on into the next word
    }

    #[test]
    fn a_match_starts_a_word() {
        let mut s = WallSearch::default();
        s.set_items(&items(&[("Beatles", "")]));
        assert!(!s.push('E'), "E is only inside a word");
        assert_eq!((s.text(), s.shown()), ("", &[0][..]));
    }

    #[test]
    fn a_match_does_not_run_from_title_into_artist() {
        let mut s = WallSearch::default();
        s.set_items(&items(&[("Blue", "Joni")]));
        for c in "BLUE".chars() {
            assert!(s.push(c));
        }
        assert!(!s.push('J'));
    }

    #[test]
    fn accents_and_punctuation() {
        let it = items(&[
            ("Élan", ""),
            ("Don't", ""),
            ("Bjo\u{308}rk", ""),
            ("Straße Ørsted Æon Łódź", ""),
            ("Jay-Z", ""),
            ("(Deluxe)", ""),
            ("Ștefan Țara", ""),
            ("Phở Việt", ""),
        ]);
        for (text, i) in [
            ("ELAN", 0),
            ("DONT", 1),
            ("BJORK", 2),
            ("STRASSE", 3),
            ("ORSTED", 3),
            ("AEON", 3),
            ("LODZ", 3),
            ("JAYZ", 4),
            ("Z", 4),
            ("DEL", 5),
            ("STEFAN", 6),
            ("TARA", 6),
            ("PHO", 7),
            ("VIET", 7),
        ] {
            assert_eq!(found(&it, text), [i], "{text}");
        }
    }

    #[test]
    fn keys_show_what_can_follow() {
        let mut s = WallSearch::default();
        s.set_items(&items(&[("Silver", ""), ("Signals", "")]));
        assert_eq!(s.keys().len(), 26, "no digits on this wall");
        s.push('S');
        s.push('I');
        let on: String = s
            .keys()
            .iter()
            .filter(|k| k.enabled)
            .map(|k| k.label)
            .collect();
        assert_eq!(on, "GL");
        s.set_items(&items(&[("1989", "")]));
        assert_eq!(s.keys().len(), 36);
    }

    #[test]
    fn only_the_pad_characters_are_taken() {
        let mut s = WallSearch::default();
        s.set_items(&items(&[("Élan Vital", "")]));
        for c in ['e', 'é', 'É', ' ', '\''] {
            assert!(!s.push(c), "{c:?}");
        }
        assert_eq!(s.text(), "");
    }

    #[test]
    fn non_latin_names_disable_every_key() {
        let mut s = WallSearch::default();
        s.set_items(&items(&[("東京", "Кино")]));
        assert!(s.keys().iter().all(|k| !k.enabled));
        assert_eq!(s.shown(), [0]);
    }

    #[test]
    fn clearing_and_new_items() {
        let mut s = WallSearch::default();
        s.set_items(&items(&[("Alpha", ""), ("Beta", "")]));
        s.open();
        s.push('B');
        s.set_items(&items(&[("Alpha", ""), ("Gamma", ""), ("Bravo", "")]));
        assert_eq!((s.text(), s.shown()), ("B", &[2][..]));
        s.set_items(&items(&[("Alpha", "")]));
        assert_eq!((s.text(), s.shown(), s.is_open()), ("", &[0][..], true));
        s.push('A');
        s.erase();
        s.erase();
        assert_eq!((s.text(), s.is_open()), ("", true));
        s.push('A');
        s.close();
        assert_eq!((s.text(), s.shown().len(), s.is_open()), ("", 1, false));
        s.resume("AL", true);
        s.set_items(&items(&[("Alpha", ""), ("Beta", "")]));
        assert_eq!((s.text(), s.shown(), s.is_open()), ("AL", &[0][..], true));
    }
}
