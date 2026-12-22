use crate::{models::ModelImageResizeOptions, types::ImageBlock};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::metadata::Orientation;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageEncoder, ImageFormat, ImageReader};
use std::io::{Cursor, Write};

const MAX_DIMENSION: u32 = 32_768;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageGeometry {
    pub source_width: u32,
    pub source_height: u32,
    pub oriented_width: u32,
    pub oriented_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub orientation: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedImage {
    pub image: ImageBlock,
    pub geometry: ImageGeometry,
}

pub fn normalize_new(
    input: &ImageBlock,
    profile: Option<&ModelImageResizeOptions>,
) -> Result<ImageBlock, String> {
    normalize_new_cancellable(input, profile, &|| false)
}

pub fn normalize_new_cancellable(
    input: &ImageBlock,
    profile: Option<&ModelImageResizeOptions>,
    cancelled: &impl Fn() -> bool,
) -> Result<ImageBlock, String> {
    normalize_new_with_metadata_cancellable(input, profile, cancelled).map(|result| result.image)
}

pub fn normalize_new_with_metadata_cancellable(
    input: &ImageBlock,
    profile: Option<&ModelImageResizeOptions>,
    cancelled: &impl Fn() -> bool,
) -> Result<NormalizedImage, String> {
    check_cancel(cancelled)?;
    if input.data.is_empty() {
        return Err("source image is empty".into());
    }
    let bytes = STANDARD
        .decode(input.data.as_str())
        .map_err(|_| "invalid image base64 encoding")?;
    let format = match input.mime_type.as_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::WebP,
        _ => return Err("unsupported image MIME type".into()),
    };
    if image::guess_format(&bytes).ok() != Some(format) {
        return Err("image bytes do not match MIME type".into());
    }
    let webp = if format == ImageFormat::WebP {
        Some(validate_webp_container(&bytes)?)
    } else {
        None
    };
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = if webp.is_none() {
        Some(
            reader
                .into_decoder()
                .map_err(|_| "invalid image or image dimensions exceed decode limits")?,
        )
    } else {
        None
    };
    let (width, height, orientation) = if let Some(metadata) = webp {
        metadata
    } else {
        let decoder = decoder.as_mut().unwrap();
        let (width, height) = decoder.dimensions();
        let orientation = decoder
            .orientation()
            .map_err(|_| "invalid image orientation")?;
        (width, height, orientation)
    };
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || decoder
            .as_ref()
            .is_some_and(|decoder| decoder.total_bytes() > MAX_DECODE_BYTES)
    {
        return Err("image dimensions exceed decode limits".into());
    }
    let rotated = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (display_width, display_height) = if rotated {
        (height, width)
    } else {
        (width, height)
    };
    let geometry = ImageGeometry {
        source_width: width,
        source_height: height,
        oriented_width: display_width,
        oriented_height: display_height,
        output_width: display_width,
        output_height: display_height,
        orientation: orientation.to_exif(),
    };
    let Some(profile) = profile else {
        super::validate(input).map_err(|error| error.to_string())?;
        check_cancel(cancelled)?;
        return Ok(NormalizedImage {
            image: input.clone(),
            geometry,
        });
    };
    let max_width = profile.max_width.unwrap_or(2000);
    let max_height = profile.max_height.unwrap_or(2000);
    let max_bytes = profile.max_bytes.unwrap_or(super::MAX_IMAGE_BYTES);
    let quality = profile.jpeg_quality.unwrap_or(80);
    if display_width <= max_width && display_height <= max_height && input.data.len() <= max_bytes {
        super::validate(input).map_err(|error| error.to_string())?;
        check_cancel(cancelled)?;
        return Ok(NormalizedImage {
            image: input.clone(),
            geometry,
        });
    }
    check_cancel(cancelled)?;
    let mut decoded = if format == ImageFormat::WebP {
        decode_webp(&bytes, width, height, MAX_DECODE_BYTES as usize)?
    } else {
        DynamicImage::from_decoder(decoder.unwrap()).map_err(|_| "image decode failed")?
    };
    check_cancel(cancelled)?;
    decoded.apply_orientation(orientation);
    let source = DynamicImage::ImageRgba8(decoded.into_rgba8());
    let (source_width, source_height) = source.dimensions();
    let scale = (f64::from(max_width) / f64::from(source_width))
        .min(f64::from(max_height) / f64::from(source_height))
        .min(1.0);
    let mut width = (f64::from(source_width) * scale).floor().max(1.0) as u32;
    let mut height = (f64::from(source_height) * scale).floor().max(1.0) as u32;
    let raw_output_limit = max_bytes / 4 * 3;
    loop {
        check_cancel(cancelled)?;
        let resized = source
            .resize_exact(width, height, image::imageops::FilterType::Triangle)
            .into_rgba8();
        check_cancel(cancelled)?;
        let mut output = BoundedOutput::new(raw_output_limit);
        if image::codecs::png::PngEncoder::new(&mut output)
            .write_image(
                resized.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
            .is_ok()
        {
            check_cancel(cancelled)?;
            return Ok(NormalizedImage {
                image: encoded(output.bytes, "image/png"),
                geometry: ImageGeometry {
                    output_width: width,
                    output_height: height,
                    ..geometry
                },
            });
        }
        if resized.pixels().all(|pixel| pixel.0[3] == 255) {
            let rgb = DynamicImage::ImageRgba8(resized).into_rgb8();
            for candidate_quality in [quality, quality.min(60), quality.min(40)] {
                check_cancel(cancelled)?;
                let mut output = BoundedOutput::new(raw_output_limit);
                if image::codecs::jpeg::JpegEncoder::new_with_quality(
                    &mut output,
                    candidate_quality,
                )
                .encode(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
                .is_ok()
                {
                    check_cancel(cancelled)?;
                    return Ok(NormalizedImage {
                        image: encoded(output.bytes, "image/jpeg"),
                        geometry: ImageGeometry {
                            output_width: width,
                            output_height: height,
                            ..geometry
                        },
                    });
                }
            }
        }
        if width == 1 && height == 1 {
            return Err("image cannot fit configured maxBytes".into());
        }
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
}

fn check_cancel(cancelled: &impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("image normalization cancelled".into())
    } else {
        Ok(())
    }
}

fn decode_webp(
    bytes: &[u8],
    width: u32,
    height: u32,
    budget: usize,
) -> Result<DynamicImage, String> {
    let mut decoder =
        ox_bounded_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(|_| "invalid WebP image")?;
    decoder.set_memory_limit(budget);
    if decoder.dimensions() != (width, height) {
        return Err("WebP dimensions differ from container".into());
    }
    let size = decoder
        .output_buffer_size()
        .filter(|size| *size <= MAX_DECODE_BYTES as usize)
        .ok_or("image dimensions exceed decode limits")?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(size)
        .map_err(|_| "WebP output allocation failed")?;
    pixels.resize(size, 0);
    decoder
        .read_image(&mut pixels)
        .map_err(|error| match error {
            ox_bounded_webp::DecodingError::MemoryLimitExceeded => {
                "WebP decode allocation limit exceeded"
            }
            _ => "WebP image decode failed",
        })?;
    if decoder.has_alpha() {
        image::RgbaImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgba8)
    } else {
        image::RgbImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgb8)
    }
    .ok_or_else(|| "invalid WebP output dimensions".into())
}

fn bounded_dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err("image dimensions exceed decode limits".into());
    }
    Ok(())
}

fn u24(bytes: &[u8]) -> u32 {
    u32::from(bytes[0]) | (u32::from(bytes[1]) << 8) | (u32::from(bytes[2]) << 16)
}

fn validate_webp_container(bytes: &[u8]) -> Result<(u32, u32, Orientation), String> {
    if bytes.len() < 12 {
        return Err("invalid WebP container".into());
    }
    let length = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if length.checked_add(8) != Some(bytes.len()) {
        return Err("invalid WebP container length".into());
    }
    if !matches!(bytes.get(12..16), Some(b"VP8 " | b"VP8L" | b"VP8X")) {
        return Err("invalid WebP first chunk".into());
    }
    validate_webp_chunks(&bytes[12..], true, None)
}

fn validate_webp_chunks(
    bytes: &[u8],
    top_level: bool,
    mut canvas: Option<(u32, u32)>,
) -> Result<(u32, u32, Orientation), String> {
    let mut offset = 0usize;
    let mut has_bitstream = false;
    let mut orientation = Orientation::NoTransforms;
    let mut seen_exif = false;
    while offset < bytes.len() {
        let header = bytes
            .get(offset..offset + 8)
            .ok_or("invalid WebP chunk header")?;
        let length = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
        let start = offset.checked_add(8).ok_or("invalid WebP chunk length")?;
        let end = start
            .checked_add(length)
            .ok_or("invalid WebP chunk length")?;
        let payload = bytes.get(start..end).ok_or("invalid WebP chunk length")?;
        offset = end
            .checked_add(length & 1)
            .filter(|end| *end <= bytes.len())
            .ok_or("invalid WebP chunk padding")?;
        match &header[..4] {
            b"VP8X" if top_level => {
                if payload.len() != 10 {
                    return Err("invalid WebP extended header".into());
                }
                let dimensions = (u24(&payload[4..7]) + 1, u24(&payload[7..10]) + 1);
                bounded_dimensions(dimensions.0, dimensions.1)?;
                canvas = Some(dimensions);
            }
            b"VP8 " => {
                if payload.len() < 10 || payload[0] & 1 != 0 || payload[3..6] != [0x9d, 1, 0x2a] {
                    return Err("invalid WebP VP8 header".into());
                }
                let width =
                    u32::from(u16::from_le_bytes(payload[6..8].try_into().unwrap()) & 0x3fff);
                let height =
                    u32::from(u16::from_le_bytes(payload[8..10].try_into().unwrap()) & 0x3fff);
                bounded_dimensions(width, height)?;
                if canvas.is_some_and(|expected| expected != (width, height)) {
                    return Err("WebP bitstream dimensions differ from canvas".into());
                }
                canvas = Some((width, height));
                has_bitstream = true;
            }
            b"VP8L" => {
                if payload.len() < 5 || payload[0] != 0x2f {
                    return Err("invalid WebP lossless header".into());
                }
                let bits = u32::from_le_bytes(payload[1..5].try_into().unwrap());
                if bits >> 29 != 0 {
                    return Err("invalid WebP lossless version".into());
                }
                let dimensions = ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1);
                bounded_dimensions(dimensions.0, dimensions.1)?;
                if canvas.is_some_and(|expected| expected != dimensions) {
                    return Err("WebP bitstream dimensions differ from canvas".into());
                }
                canvas = Some(dimensions);
                has_bitstream = true;
            }
            b"ANMF" if top_level => {
                if payload.len() < 16 {
                    return Err("invalid WebP animation frame".into());
                }
                let dimensions = (u24(&payload[6..9]) + 1, u24(&payload[9..12]) + 1);
                bounded_dimensions(dimensions.0, dimensions.1)?;
                if canvas.is_some_and(|(width, height)| {
                    u24(&payload[0..3]) * 2 + dimensions.0 > width
                        || u24(&payload[3..6]) * 2 + dimensions.1 > height
                }) {
                    return Err("WebP animation frame exceeds canvas".into());
                }
                validate_webp_chunks(&payload[16..], false, Some(dimensions))?;
                has_bitstream = true;
            }
            b"ANMF" | b"VP8X" => return Err("invalid nested WebP container".into()),
            b"EXIF" if top_level && !seen_exif => {
                let payload = payload.strip_prefix(b"Exif\0\0").unwrap_or(payload);
                orientation =
                    Orientation::from_exif_chunk(payload).unwrap_or(Orientation::NoTransforms);
                seen_exif = true;
            }
            _ => {}
        }
    }
    if !has_bitstream {
        return Err("WebP lacks image bitstream".into());
    }
    canvas
        .map(|(width, height)| (width, height, orientation))
        .ok_or_else(|| "WebP lacks image dimensions".into())
}

fn encoded(bytes: Vec<u8>, mime: &str) -> ImageBlock {
    ImageBlock {
        data: STANDARD.encode(bytes).into(),
        mime_type: mime.into(),
    }
}

struct BoundedOutput {
    bytes: Vec<u8>,
    limit: usize,
}

impl BoundedOutput {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }
}

impl Write for BoundedOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::other("image encoding exceeds maxBytes"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

