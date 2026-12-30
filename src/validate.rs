//! Input validation at the API trust boundary. All limits are in characters, not bytes.

pub const MAX_NAME_LEN: usize = 32;
pub const MAX_MESSAGE_LEN: usize = 2000;
pub const MAX_TITLE_LEN: usize = 200;
pub const MAX_OPTION_LEN: usize = 100;
pub const MIN_OPTIONS: usize = 2;
pub const MAX_OPTIONS: usize = 10;
pub const MAX_TOTAL_OPTIONS: usize = 30; // creation is capped at MAX_OPTIONS; options can be appended up to this total

fn checked(value: &str, max: usize, field: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if trimmed.chars().count() > max {
        return Err(format!("{field} must be at most {max} characters"));
    }
    Ok(trimmed.to_string())
}

pub fn validate_name(raw: &str) -> Result<String, String> {
    checked(raw, MAX_NAME_LEN, "name")
}

pub fn validate_message(raw: &str) -> Result<String, String> {
    checked(raw, MAX_MESSAGE_LEN, "message")
}

pub fn validate_title(raw: &str) -> Result<String, String> {
    checked(raw, MAX_TITLE_LEN, "poll title")
}

pub fn validate_option(raw: &str) -> Result<String, String> {
    checked(raw, MAX_OPTION_LEN, "option")
}

pub fn validate_options(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.len() < MIN_OPTIONS {
        return Err(format!("poll needs at least {MIN_OPTIONS} options"));
    }
    if raw.len() > MAX_OPTIONS {
        return Err(format!("poll allows at most {MAX_OPTIONS} options"));
    }
    raw.iter().map(|o| validate_option(o)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_empty_name_when_validating_then_error() {
        assert!(validate_name("   ").is_err());
    }

    #[test]
    fn given_name_over_32_chars_when_validating_then_error() {
        let long = "a".repeat(MAX_NAME_LEN + 1);
        assert!(validate_name(&long).is_err());
    }

    #[test]
    fn given_valid_name_when_validating_then_trimmed_name_returned() {
        assert_eq!(validate_name("  Rou ").as_deref(), Ok("Rou"));
    }

    #[test]
    fn given_message_over_2000_chars_when_validating_then_error() {
        let long = "x".repeat(MAX_MESSAGE_LEN + 1);
        assert!(validate_message(&long).is_err());
    }

    #[test]
    fn given_empty_message_when_validating_then_error() {
        assert!(validate_message("").is_err());
    }

    #[test]
    fn given_single_option_when_validating_poll_then_error() {
        assert!(validate_options(&["only one".to_string()]).is_err());
    }

    #[test]
    fn given_eleven_options_when_validating_poll_then_error() {
        let many = vec!["a".to_string(); MAX_OPTIONS + 1];
        assert!(validate_options(&many).is_err());
    }

    #[test]
    fn given_blank_option_when_validating_poll_then_error() {
        assert!(validate_options(&["ok".to_string(), "  ".to_string()]).is_err());
    }

    #[test]
    fn given_two_valid_options_when_validating_then_trimmed_options_returned() {
        let opts = vec![" yes ".to_string(), "no".to_string()];
        assert_eq!(
            validate_options(&opts).as_deref(),
            Ok(&["yes".to_string(), "no".to_string()][..])
        );
    }

    #[test]
    fn given_unicode_name_when_counting_then_counts_chars_not_bytes() {
        let name = "äöü".repeat(10); // 30 chars, 60 bytes
        assert!(validate_name(&name).is_ok());
    }
}
