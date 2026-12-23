pub fn normalize(value: &str) -> Option<String> {
    let name = value.trim();
    (!name.is_empty() && name.chars().count() <= 120).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_blank_or_oversized_names() {
        assert_eq!(super::normalize(" sample ").as_deref(), Some("sample"));
        assert_eq!(super::normalize("  "), None);
        assert_eq!(super::normalize(&"a".repeat(121)), None);
    }
}
