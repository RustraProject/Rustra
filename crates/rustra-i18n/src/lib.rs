//! Small, deterministic locale catalogs for plain text.
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    English,
    Persian,
}
impl Language {
    pub fn resolve(tag: &str) -> Self {
        if tag
            .split(['-', '_'])
            .next()
            .is_some_and(|lang| lang.eq_ignore_ascii_case("fa"))
        {
            Self::Persian
        } else {
            Self::English
        }
    }
    pub fn direction(self) -> &'static str {
        match self {
            Self::Persian => "rtl",
            Self::English => "ltr",
        }
    }
}

#[derive(Clone, Default)]
pub struct Catalog {
    en: BTreeMap<String, String>,
    fa: BTreeMap<String, String>,
}
impl Catalog {
    pub fn insert(&mut self, language: Language, key: &str, text: &str) {
        let map = match language {
            Language::English => &mut self.en,
            Language::Persian => &mut self.fa,
        };
        map.insert(key.into(), text.into());
    }
    /// Regional tags use their base language, then English, then the key itself.
    pub fn text<'a>(&'a self, tag: &str, key: &'a str) -> &'a str {
        if Language::resolve(tag) == Language::Persian
            && let Some(s) = self.fa.get(key)
        {
            return s;
        }
        self.en.get(key).map_or(key, String::as_str)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regional_and_missing() {
        let mut catalog = Catalog::default();
        catalog.insert(Language::English, "hello", "Hello");
        catalog.insert(Language::Persian, "hello", "درود");
        catalog.insert(Language::English, "ready", "Ready");
        assert_eq!(catalog.text("FA-ir", "hello"), "درود");
        assert_eq!(catalog.text("fa", "ready"), "Ready");
        assert_eq!(catalog.text("en-US", "hello"), "Hello");
        assert_eq!(catalog.text("fr", "hello"), "Hello");
        assert_eq!(catalog.text("fa", "missing"), "missing");
        assert_eq!(Language::resolve("fa_IR").direction(), "rtl");
    }
}
