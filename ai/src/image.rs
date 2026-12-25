use crate::types::ImageBlock;
use std::fmt;

mod normalize;
pub use normalize::{normalize_new, normalize_new_cancellable, normalize_new_with_metadata_cancellable,
    ImageGeometry, NormalizedImage};

pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageValidationError {
    EmptyPrompt,
    UnsupportedMimeType,
    InvalidBase64Length,
    InvalidBase64Encoding,
    NoncanonicalBase64Padding,
}

impl fmt::Display for ImageValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EmptyPrompt => "empty prompt",
            Self::UnsupportedMimeType => "unsupported image MIME type",
            Self::InvalidBase64Length => "invalid image base64 length",
            Self::InvalidBase64Encoding => "invalid image base64 encoding",
            Self::NoncanonicalBase64Padding => "noncanonical image base64 padding",
        })
    }
}

impl std::error::Error for ImageValidationError {}

pub fn validate(image: &ImageBlock) -> Result<(), ImageValidationError> {
    if !matches!(
        image.mime_type.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    ) {
        return Err(ImageValidationError::UnsupportedMimeType);
    }

    let data = image.data.as_str();
    if data.is_empty() || data.len() % 4 != 0 {
        return Err(ImageValidationError::InvalidBase64Length);
    }

    let bytes = data.as_bytes();
    let padding = bytes
        .iter()
        .rev()
        .take_while(|byte| **byte == b'=')
        .count();
    if padding > 2 {
        return Err(ImageValidationError::InvalidBase64Encoding);
    }

    let unpadded = &bytes[..bytes.len() - padding];
    if !unpadded
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
    {
        return Err(ImageValidationError::InvalidBase64Encoding);
    }

    let last = *unpadded
        .last()
        .ok_or(ImageValidationError::InvalidBase64Encoding)?;
    let value = match last {
        b'A'..=b'Z' => last - b'A',
        b'a'..=b'z' => last - b'a' + 26,
        b'0'..=b'9' => last - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return Err(ImageValidationError::InvalidBase64Encoding),
    };
    if (padding == 2 && value & 15 != 0) || (padding == 1 && value & 3 != 0) {
        return Err(ImageValidationError::NoncanonicalBase64Padding);
    }

    Ok(())
}

