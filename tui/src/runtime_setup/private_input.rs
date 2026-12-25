use std::fmt;

use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroize;

pub struct SecretBuffer {
    bytes: Vec<u8>,
    max_bytes: usize,
}

impl SecretBuffer {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(max_bytes),
            max_bytes,
        }
    }

    pub fn insert(&mut self, text: &str) -> bool {
        if text.chars().any(char::is_control) || text.len() > self.max_bytes - self.bytes.len() {
            return false;
        }

        self.bytes.extend_from_slice(text.as_bytes());
        true
    }

    pub fn backspace(&mut self) -> bool {
        let Some((start, _)) = self.as_str().grapheme_indices(true).next_back() else {
            return false;
        };

        self.bytes[start..].zeroize();
        self.bytes.truncate(start);
        true
    }

    pub fn clear(&mut self) {
        self.bytes.zeroize();
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn masked(&self) -> String {
        "•".repeat(self.as_str().graphemes(true).count())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes).expect("SecretBuffer must contain valid UTF-8")
    }
}

impl fmt::Debug for SecretBuffer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[redacted]")
    }
}

impl Drop for SecretBuffer {
    fn drop(&mut self) {
        self.clear();
    }
}

