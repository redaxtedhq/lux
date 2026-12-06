//! Finding media files by name or path, ranked: the FTS5 query for what
//! someone typed. [`super::list`] runs it.

/// A match in the file name counts this many times one elsewhere in the path,
/// so `matrix` ranks `The Matrix.mkv` above `Matrix Collection/Extras.mkv`.
pub(super) const NAME_WEIGHT: f64 = 10.0;

/// Turns what someone typed into an FTS5 query that can't be a syntax error:
/// each word (split on whitespace) becomes a quoted prefix phrase (`"matrix"*`),
/// and the phrases are ANDed. Quoting means FTS5 operators (`AND`, `NEAR`, `-`,
/// `^`, column filters) are searched for as text instead of interpreted, and
/// punctuation inside a word splits it the way it splits file names
/// (`the.matrix` is the phrase "the matrix").
///
/// Words with no letters or digits are dropped: they'd be empty phrases. NUL
/// separates words like whitespace does, because FTS5 reads it as the end of
/// the query and would see an unterminated quote.
pub(super) fn match_expression(text: &str) -> Option<String> {
    let phrases: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();

    (!phrases.is_empty()).then(|| phrases.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_match_expression() {
        assert_eq!(match_expression("matrix").as_deref(), Some("\"matrix\"*"));
        assert_eq!(
            match_expression("  the   matrix ").as_deref(),
            Some("\"the\"* \"matrix\"*")
        );
        assert_eq!(
            match_expression("say \"hi\"").as_deref(),
            Some("\"say\"* \"\"\"hi\"\"\"*")
        );
        assert_eq!(match_expression("- ^ \" *"), None);
        assert_eq!(
            match_expression("\0heat\0wave\0").as_deref(),
            Some("\"heat\"* \"wave\"*")
        );
        assert_eq!(match_expression(""), None);
    }
}
