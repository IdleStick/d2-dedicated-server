use std::error::Error;

/// An error with everything beneath it: wrappers such as "database error" say nothing alone.
pub fn with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        // Some libraries already include the cause in their own message.
        let nested = error.to_string();
        if !text.ends_with(&nested) {
            text = format!("{text}: {nested}");
        }
        cause = error.source();
    }
    text
}
