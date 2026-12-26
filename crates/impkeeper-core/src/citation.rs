//! Field rules of a report citation, shared by the read tool that accepts one
//! and the product API that returns one.

/// `test` is a bounded test path, `file` a bounded relative path without empty,
/// `.` or `..` segments and `line` is 1-based.
pub fn valid_citation(test: &str, file: &str, line: u32) -> bool {
    let file_ok = file.len() <= 160
        && file.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        });
    let test_ok = !test.is_empty()
        && test.len() <= 160
        && test
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:".contains(&b));
    file_ok && test_ok && line > 0
}
