pub fn is_retryable_assistant_error(msg: &str) -> bool {
    crate::errors::retryable(msg)
}

