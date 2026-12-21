//! Name validation used by the MVP fixture project.
//!
//! The bug is intentional: `validate_name` accepts an empty name, so the
//! test `rejects_empty_name` fails. The saved report in
//! `reports/test-report.json` cites that test and its declaration line.
//! Keep the declaration on line 27; the report worker verifies it.

/// Returns `Ok(())` when `name` is acceptable.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.len() > 64 {
        return Err("name_too_long");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_name;

    #[test]
    fn accepts_plain_name() {
        assert_eq!(validate_name("alice"), Ok(()));
    }

    // The expected answer cites the declaration on the next line.
    #[test]
    fn rejects_empty_name() {
        assert_eq!(validate_name(""), Err("name_empty"));
    }
}
