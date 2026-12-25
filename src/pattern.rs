//! What the user types to find something, when names may have more words than
//! they typed: `vanguard*bond` finds "Vanguard Total Bond Market".

/// The parts of a search text, in small letters.
pub struct Pattern {
    parts: Vec<String>,
    /// Whether the parts must come in the order in which they were typed.
    in_order: bool,
}

impl Pattern {
    /// A `*` stands for any text, or none. With one, the parts between the
    /// `*`s must come in this order. Without, all words must be there, in any
    /// order.
    pub fn new(text: &str) -> Self {
        let text = text.to_lowercase();
        let in_order = text.contains('*');
        let parts: Vec<&str> = if in_order {
            text.split('*').map(str::trim).collect()
        } else {
            text.split_whitespace().collect()
        };
        let parts = parts.into_iter().filter(|part| !part.is_empty());
        Self {
            parts: parts.map(String::from).collect(),
            in_order,
        }
    }

    /// Whether a name has all parts. They may be parts of words too. An empty
    /// pattern matches everything.
    pub fn matches(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        if !self.in_order {
            return self.parts.iter().all(|part| name.contains(part));
        }
        let mut rest = name.as_str();
        self.parts
            .iter()
            .all(|part| match rest.find(part.as_str()) {
                Some(at) => {
                    rest = &rest[at + part.len()..]; // look for the next one after it
                    true
                }
                None => false,
            })
    }

    /// Whether there is a `*`.
    pub fn has_star(&self) -> bool {
        self.in_order
    }

    /// Whether other text may come between the parts.
    pub fn has_gaps(&self) -> bool {
        self.in_order || self.parts.len() > 1
    }

    /// All words, the longest first. For sources that do not know `*`.
    pub fn words(&self) -> Vec<&str> {
        let parts = self.parts.iter();
        let mut words: Vec<&str> = parts.flat_map(|part| part.split_whitespace()).collect();
        words.sort_by_key(|word| std::cmp::Reverse(word.len())); // stable
        words
    }

    /// The longest part.
    pub fn longest(&self) -> &str {
        let longest = self.parts.iter().max_by_key(|part| part.len());
        longest.map_or("", String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name that the tests look for.
    const NAME: &str = "Vanguard Total Bond Market Index Fund ETF Shares";

    /// Stars stand for any text, but the order counts.
    #[test]
    fn stars_stand_for_any_text() {
        for text in [
            "vanguard*bond",
            "VANG*BOND*ETF",
            "*total bond*",
            "vanguard*total",
            "*",
        ] {
            assert!(Pattern::new(text).matches(NAME), "{text}");
        }
        for text in [
            "bond*vanguard",
            "vanguard*stock",
            "total*total",
            "vanguard bond*etf",
        ] {
            assert!(!Pattern::new(text).matches(NAME), "{text}");
        }
    }

    /// Without stars, all words must be there, in any order.
    #[test]
    fn words_come_in_any_order() {
        assert!(Pattern::new("bond  vanguard").matches(NAME));
        assert!(!Pattern::new("bond stock").matches(NAME));
        assert!(Pattern::new("").matches(NAME));
    }

    /// The parts for sources that cannot search with stars.
    #[test]
    fn parts_for_other_searches() {
        let pattern = Pattern::new("etf*total bond*Vanguard");
        assert_eq!(pattern.words(), ["vanguard", "total", "bond", "etf"]);
        assert_eq!(pattern.longest(), "total bond");
        assert!(Pattern::new("bnd*").has_gaps() && !Pattern::new("bnd").has_gaps());
        assert!(!Pattern::new("a b").has_star());
    }
}
