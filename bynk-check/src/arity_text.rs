//! The count at the end of an arity message, with the verb that agrees with it, so a
//! one-argument mistake reads "1 was given" and not "1 were given".

/// "1 was" or "N were", for a message that ends "…, but {} given".
pub(crate) fn count_given(n: usize) -> String {
    if n == 1 {
        "1 was".to_string()
    } else {
        format!("{n} were")
    }
}

/// "1 argument was" or "N arguments were", for a message that ends "…, but {} given".
pub(crate) fn args_given(n: usize) -> String {
    if n == 1 {
        "1 argument was".to_string()
    } else {
        format!("{n} arguments were")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verb_agrees_with_the_count() {
        assert_eq!(count_given(0), "0 were");
        assert_eq!(count_given(1), "1 was");
        assert_eq!(count_given(2), "2 were");
        assert_eq!(args_given(0), "0 arguments were");
        assert_eq!(args_given(1), "1 argument was");
        assert_eq!(args_given(3), "3 arguments were");
    }
}
