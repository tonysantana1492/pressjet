//! Automatic hyphenation: where a word may break at a syllable, for text with `hyphens: "auto"`.
//!
//! The breaks come from the TeX hyphenation patterns of the text's language (through `hypher`),
//! never closer than [`MINIMUM_BEFORE`] letters to the start of a word or [`MINIMUM_AFTER`]
//! letters to its end, or from the document's `hyphenationExceptions`, which replace the patterns
//! for the words they name and break them where written. A word breaks only when it has at least
//! [`MINIMUM_WORD`] letters; words with anything but letters (digits, codes, soft hyphens the
//! author placed) are left whole. Without the `hyphenation` feature no word breaks, though
//! exceptions are still validated.

#[cfg(feature = "hyphenation")]
mod us;

use std::collections::BTreeMap;
use std::rc::Rc;

/// The fewest letters a word needs to break at all.
pub const MINIMUM_WORD: usize = 5;
/// The fewest letters left before a break.
#[cfg_attr(not(feature = "hyphenation"), allow(dead_code))]
pub const MINIMUM_BEFORE: usize = 2;
/// The fewest letters carried after a break.
#[cfg_attr(not(feature = "hyphenation"), allow(dead_code))]
pub const MINIMUM_AFTER: usize = 3;
/// The most words `hyphenationExceptions` may list.
pub const MAXIMUM_EXCEPTIONS: usize = 256;
/// The most characters, hyphens included, of one exception.
pub const MAXIMUM_EXCEPTION_LENGTH: usize = 64;

/// What automatic hyphenation needs of a text: the language it is in and the document's
/// exceptions.
#[derive(Debug, PartialEq)]
pub(crate) struct Hyphenation {
    pub(crate) lang: Rc<str>,
    pub(crate) exceptions: Rc<Exceptions>,
}

/// The document's own breaks for words the patterns get wrong: each word, in letters folded to
/// lower case, with the number of letters before each of its breaks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exceptions {
    words: BTreeMap<String, Vec<usize>>,
    // An explicitly requested dictionary may have zero custom entries.
    pub(super) configured: bool,
}

impl Exceptions {
    /// Reads `hyphenationExceptions`: words of letters with a `-` at each break, such as
    /// `"Press-jet"`; a word without one never breaks.
    pub fn parse(list: &[String]) -> Result<Exceptions, String> {
        if list.len() > MAXIMUM_EXCEPTIONS {
            return Err(format!("at most {MAXIMUM_EXCEPTIONS} hyphenation exceptions"));
        }
        let mut words = BTreeMap::new();

        for entry in list {
            let length = entry.chars().count();
            let letters =
                entry.chars().all(|character| character == '-' || character.is_alphabetic());
            if !(1..=MAXIMUM_EXCEPTION_LENGTH).contains(&length)
                || !letters
                || entry.starts_with('-')
                || entry.ends_with('-')
                || entry.contains("--")
            {
                return Err(format!(
                    "a hyphenation exception is 1 to {MAXIMUM_EXCEPTION_LENGTH} letters with a single - at each break"
                ));
            }
            let mut breaks = Vec::new();
            let mut letters = 0;
            for character in entry.chars() {
                if character == '-' {
                    breaks.push(letters);
                } else {
                    letters += 1;
                }
            }
            if words.insert(folded(&entry.replace('-', "")), breaks).is_some() {
                return Err("a word is listed twice in hyphenationExceptions".to_owned());
            }
        }

        Ok(Exceptions { words, configured: true })
    }
}

/// The letters of `word` in lower case, one for one, so letter counts stay the same.
fn folded(word: &str) -> String {
    word.chars()
        .map(|character| {
            let mut lower = character.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(single), None) => single,
                _ => character,
            }
        })
        .collect()
}

/// The byte offsets inside `word` where it may break, in increasing order, for text in the
/// language tagged `lang` (only its primary subtag counts). A language without patterns gives
/// no breaks unless an exception names the word.
pub fn points(word: &str, lang: &str, exceptions: &Exceptions) -> Vec<usize> {
    if !cfg!(feature = "hyphenation")
        || word.chars().count() < MINIMUM_WORD
        || !word.chars().all(char::is_alphabetic)
    {
        return Vec::new();
    }
    let key = folded(word);
    if let Some(breaks) = exceptions.words.get(&key) {
        let offsets: Vec<usize> = word.char_indices().map(|(offset, _)| offset).collect();
        return breaks.iter().map(|&letters| offsets[letters]).collect();
    }

    // The document takes precedence over the US dictionary, which in turn
    // corrects the generic TeX patterns. Use the same defaults on wasm.
    #[cfg(feature = "hyphenation")]
    if (lang.eq_ignore_ascii_case("en") || lang.eq_ignore_ascii_case("en-US"))
        && word.is_ascii()
        && let Ok(index) = us::WORDS
            .binary_search_by(|entry| entry.bytes().filter(|&b| b != b'-').cmp(key.bytes()))
    {
        return us::WORDS[index]
            .match_indices('-')
            .enumerate()
            .map(|(count, (at, _))| at - count)
            .filter(|&at| at >= MINIMUM_BEFORE && word.len() - at >= MINIMUM_AFTER)
            .collect();
    }
    patterns(word, lang)
}

#[cfg(all(feature = "hyphenation", target_arch = "wasm32", feature = "wasm-font-assets"))]
fn patterns(word: &str, lang: &str) -> Vec<usize> {
    let Ok(mut iso) = <[u8; 2]>::try_from(lang.split('-').next().unwrap_or_default().as_bytes())
    else {
        return Vec::new();
    };
    iso.make_ascii_lowercase();
    #[allow(unsafe_code)]
    #[link(wasm_import_module = "pressjet")]
    unsafe extern "C" {
        fn hyphenate(
            word: *const u8,
            size: usize,
            iso: u16,
            before: usize,
            after: usize,
            flags: *mut u8,
        );
    }
    let mut flags = vec![0; word.len()];
    // SAFETY: the SDK copies only the given slice and writes one byte per
    // input byte before returning. These slices stay live across suspension.
    #[allow(unsafe_code)]
    unsafe {
        hyphenate(
            word.as_ptr(),
            word.len(),
            u16::from_le_bytes(iso),
            MINIMUM_BEFORE,
            MINIMUM_AFTER,
            flags.as_mut_ptr(),
        )
    };
    word.char_indices().skip(1).filter_map(|(i, _)| (flags[i] != 0).then_some(i)).collect()
}

#[cfg(all(
    feature = "hyphenation",
    not(all(target_arch = "wasm32", feature = "wasm-font-assets"))
))]
fn patterns(word: &str, lang: &str) -> Vec<usize> {
    let primary = lang.split('-').next().unwrap_or_default().to_ascii_lowercase();
    let Some(language) =
        <[u8; 2]>::try_from(primary.as_bytes()).ok().and_then(hypher::Lang::from_iso)
    else {
        return Vec::new();
    };
    let mut offset = 0;
    let mut breaks = Vec::new();

    for syllable in hypher::hyphenate_bounded(word, language, MINIMUM_BEFORE, MINIMUM_AFTER) {
        if offset > 0 {
            breaks.push(offset);
        }
        offset += syllable.len();
    }

    breaks
}

#[cfg(not(feature = "hyphenation"))]
fn patterns(_word: &str, _lang: &str) -> Vec<usize> {
    Vec::new()
}

/// The byte offsets inside `text` where its words may break: each stretch between two Unicode
/// line-break opportunities, without the punctuation and spaces around it, is one word. A soft
/// hyphen ends no word, so a word the author hyphenated reaches [`points`] whole and keeps only
/// the author's breaks.
pub(super) fn text_points(text: &str, lang: &str, exceptions: &Exceptions) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut start = 0;

    for (end, _) in unicode_linebreak::linebreaks(text) {
        if end < text.len() && text[..end].ends_with('\u{00ad}') {
            continue;
        }
        let not_letter = |character: char| !character.is_alphabetic();
        let segment = &text[start..end];
        let trimmed = segment.trim_start_matches(not_letter);
        let base = start + segment.len() - trimmed.len();
        let word = trimmed.trim_end_matches(not_letter);
        breaks.extend(points(word, lang, exceptions).into_iter().map(|offset| base + offset));
        start = end;
    }

    breaks
}

#[cfg(test)]
mod tests {
    use super::{Exceptions, points, text_points};

    #[cfg(feature = "hyphenation")]
    #[test]
    fn us_dictionary_respects_language_limits_and_author_overrides() {
        let none = Exceptions::default();
        assert_eq!(points("Notwithstanding", "en-us", &none), [3, 7, 12]);
        assert_eq!(points("academy", "en", &none), [4]);
        assert_eq!(points("notwithstanding", "en-GB", &none), [7, 12]);
        let custom = Exceptions::parse(&["notwithstanding".into()]).unwrap();
        assert!(points("notwithstanding", "en", &custom).is_empty());
        let keys = super::us::WORDS.iter().map(|s| s.replace('-', ""));
        assert!(keys.is_sorted_by(|a, b| a < b));
    }

    #[test]
    #[cfg_attr(not(feature = "hyphenation"), ignore = "needs the hyphenation patterns")]
    fn english_and_spanish_words_break_at_syllables() {
        let none = Exceptions::default();
        assert_eq!(points("hyphenation", "en", &none), vec![2, 6, 7]); // hy-phen-a-tion
        assert_eq!(points("hyphenation", "en-GB", &none), vec![2, 6]); // hy-phen-ation
        // a-rren-da-mien-to: 1 is under MINIMUM_BEFORE and 11 leaves two letters, under MINIMUM_AFTER.
        assert_eq!(points("arrendamiento", "es-MX", &none), vec![5, 7]);
        // pe-que-ñí-si-mo: the minimums count letters, the offsets are bytes.
        assert_eq!(points("pequeñísimo", "es", &none), vec![2, 5, 9]);
    }

    #[test]
    #[cfg_attr(not(feature = "hyphenation"), ignore = "needs the hyphenation patterns")]
    fn the_words_of_a_text_break_without_their_punctuation() {
        let none = Exceptions::default();
        assert_eq!(text_points("(hyphenation), into", "en", &none), vec![3, 7, 8]);
        assert_eq!(text_points("(hyphenation), into", "en-GB", &none), vec![3, 7]);
        assert!(text_points("hy\u{ad}phen\u{ad}ation", "en", &none).is_empty());
        // The author's soft hyphen keeps "ordinary" from breaking at or-di-nary on its own.
        assert!(text_points("extra\u{ad}ordinary", "en", &none).is_empty());
        assert_eq!(text_points("extra\u{ad}ordinary hyphenation", "en", &none), vec![18, 22, 23]);
        assert_eq!(text_points("extra\u{ad}ordinary hyphenation", "en-GB", &none), vec![18, 22]);
    }

    #[test]
    fn short_words_unknown_languages_and_non_letters_do_not_break() {
        let none = Exceptions::default();
        assert!(points("into", "en", &none).is_empty());
        assert!(points("hyphenation", "ar", &none).is_empty());
        assert!(points("INV-2026-0042", "en", &none).is_empty());
    }

    #[test]
    #[cfg_attr(not(feature = "hyphenation"), ignore = "needs the hyphenation patterns")]
    fn an_exception_replaces_the_patterns() {
        let exceptions = Exceptions::parse(&["Press-jet".to_owned()]).unwrap();
        assert_eq!(points("Pressjet", "en", &exceptions), vec![5]);
        assert_eq!(points("PRESSJET", "en", &exceptions), vec![5]);
    }

    #[test]
    fn exceptions_are_words_of_letters_with_single_hyphens() {
        let list = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert!(Exceptions::parse(&list(&["ta-ble", "Pressjet", "ár-bol"])).is_ok());
        for wrong in [
            &["-table"][..],
            &["table-"],
            &["ta--ble"],
            &["v2-table"],
            &[""],
            &["ta-ble", "Ta-ble"],
        ] {
            assert!(Exceptions::parse(&list(wrong)).is_err(), "{wrong:?}");
        }
        assert!(Exceptions::parse(&vec!["word".to_owned(); 257]).is_err());
        assert!(Exceptions::parse(&list(&[&"a".repeat(65)])).is_err());
    }
}
