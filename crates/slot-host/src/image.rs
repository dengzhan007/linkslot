//! Test-card decoding and framebuffer pixel packing.
//!
//! The image is always exactly 1280x720 8-bit RGB/RGBA.  Packing derives the
//! 32-bit word from the framebuffer's own field offsets (never assumes BGRA)
//! and honours `line_length` so padded strides stay intact.

use std::fmt;

/// The only image size v0.1 accepts.
pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;

/// Built-in test card compiled into the binary.
pub const BUILTIN_PNG: &[u8] = include_bytes!("../assets/testcard-1280x720.png");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    Png(String),
    Dimensions { width: u32, height: u32 },
    Format(String),
    PixelData(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::Png(msg) => write!(f, "invalid PNG: {msg}"),
            ImageError::Dimensions { width, height } => {
                write!(f, "image is {width}x{height}, expected {WIDTH}x{HEIGHT}")
            }
            ImageError::Format(msg) => write!(f, "unsupported image format: {msg}"),
            ImageError::PixelData(msg) => write!(f, "pixel packing failed: {msg}"),
        }
    }
}

impl std::error::Error for ImageError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// Decode a PNG that must be exactly 1280x720 8-bit RGB or RGBA.
pub fn decode(bytes: &[u8]) -> Result<DecodedImage, ImageError> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|e| ImageError::Png(e.to_string()))?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width != WIDTH || height != HEIGHT {
        return Err(ImageError::Dimensions { width, height });
    }
    let color = info.color_type;
    let depth = info.bit_depth;
    if depth != png::BitDepth::Eight {
        return Err(ImageError::Format(format!(
            "bit depth {depth:?} is not 8-bit"
        )));
    }
    if !matches!(color, png::ColorType::Rgb | png::ColorType::Rgba) {
        return Err(ImageError::Format(format!(
            "color type {color:?} is not RGB/RGBA"
        )));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| ImageError::Png(e.to_string()))?;
    if frame.width != WIDTH || frame.height != HEIGHT {
        return Err(ImageError::Dimensions {
            width: frame.width,
            height: frame.height,
        });
    }
    let pixels = (width as usize) * (height as usize);
    let rgba = match frame.color_type {
        png::ColorType::Rgba => {
            if buf.len() < pixels * 4 {
                return Err(ImageError::PixelData("short RGBA buffer".into()));
            }
            buf[..pixels * 4].to_vec()
        }
        png::ColorType::Rgb => {
            if buf.len() < pixels * 3 {
                return Err(ImageError::PixelData("short RGB buffer".into()));
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for chunk in buf[..pixels * 3].chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 0xFF]);
            }
            out
        }
        other => {
            return Err(ImageError::Format(format!("color type {other:?}")));
        }
    };
    Ok(DecodedImage {
        width,
        height,
        rgba,
    })
}

/// Decode any PNG or JPEG into tightly packed RGBA8, regardless of its
/// dimensions.  Used for game box covers (retail box fronts, `BoxFronts/`
/// PNG/JPEG uploads, and label fallbacks), which are scaled into cards by the
/// UI renderer.  Palette/indexed, grayscale and 16-bit PNG sources are
/// normalised to 8-bit RGB/RGBA before conversion.
pub fn decode_any(bytes: &[u8]) -> Result<DecodedImage, ImageError> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return decode_jpeg_any(bytes);
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| ImageError::Png(e.to_string()))?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 {
        return Err(ImageError::Format("zero-sized PNG".into()));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| ImageError::Png(e.to_string()))?;
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| ImageError::PixelData("image dimensions overflow".into()))?;
    let data = &buf[..frame.buffer_size()];
    let to_rgba = |rgb: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(pixels * 4);
        for chunk in rgb.chunks_exact(3) {
            out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 0xFF]);
        }
        out
    };
    let rgba = match frame.color_type {
        png::ColorType::Rgba => {
            if data.len() < pixels * 4 {
                return Err(ImageError::PixelData("short RGBA buffer".into()));
            }
            data[..pixels * 4].to_vec()
        }
        png::ColorType::Rgb => {
            if data.len() < pixels * 3 {
                return Err(ImageError::PixelData("short RGB buffer".into()));
            }
            to_rgba(&data[..pixels * 3])
        }
        png::ColorType::Grayscale => {
            if data.len() < pixels {
                return Err(ImageError::PixelData("short grayscale buffer".into()));
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for &g in &data[..pixels] {
                out.extend_from_slice(&[g, g, g, 0xFF]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if data.len() < pixels * 2 {
                return Err(ImageError::PixelData("short grayscale-alpha buffer".into()));
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for chunk in data[..pixels * 2].chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        other => {
            return Err(ImageError::Format(format!("color type {other:?}")));
        }
    };
    Ok(DecodedImage {
        width,
        height,
        rgba,
    })
}

fn decode_jpeg_any(bytes: &[u8]) -> Result<DecodedImage, ImageError> {
    use jpeg_decoder::PixelFormat;
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    let data = decoder
        .decode()
        .map_err(|err| ImageError::Format(format!("invalid JPEG: {err}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| ImageError::Format("JPEG has no frame info".into()))?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    if width == 0 || height == 0 {
        return Err(ImageError::Format("zero-sized JPEG".into()));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| ImageError::PixelData("image dimensions overflow".into()))?;
    let mut rgba = Vec::with_capacity(pixels * 4);
    match info.pixel_format {
        PixelFormat::RGB24 => {
            if data.len() < pixels * 3 {
                return Err(ImageError::PixelData("short JPEG RGB buffer".into()));
            }
            for chunk in data[..pixels * 3].chunks_exact(3) {
                rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 0xFF]);
            }
        }
        PixelFormat::L8 => {
            if data.len() < pixels {
                return Err(ImageError::PixelData("short JPEG grayscale buffer".into()));
            }
            for &g in &data[..pixels] {
                rgba.extend_from_slice(&[g, g, g, 0xFF]);
            }
        }
        PixelFormat::L16 => {
            if data.len() < pixels * 2 {
                return Err(ImageError::PixelData("short JPEG 16-bit buffer".into()));
            }
            for chunk in data[..pixels * 2].chunks_exact(2) {
                let g = chunk[0];
                rgba.extend_from_slice(&[g, g, g, 0xFF]);
            }
        }
        other => {
            return Err(ImageError::Format(format!(
                "unsupported JPEG pixel format: {other:?}"
            )));
        }
    }
    Ok(DecodedImage {
        width,
        height,
        rgba,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitField {
    pub offset: u32,
    pub length: u32,
}

/// 32-bit framebuffer pixel layout read back from `FBIOGET_VSCREENINFO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelFormat {
    pub bits_per_pixel: u32,
    pub red: BitField,
    pub green: BitField,
    pub blue: BitField,
    pub alpha: Option<BitField>,
}

impl PixelFormat {
    /// Build a format from the fb variable-screen bitfields.  v0.1 only
    /// accepts 32 bpp with 8-bit R/G/B; alpha is optional but must be 8-bit.
    pub fn new(
        bits_per_pixel: u32,
        red: (u32, u32),
        green: (u32, u32),
        blue: (u32, u32),
        alpha: Option<(u32, u32)>,
    ) -> Result<Self, ImageError> {
        if bits_per_pixel != 32 {
            return Err(ImageError::Format(format!(
                "bits_per_pixel {bits_per_pixel} is not 32"
            )));
        }
        let field = |name: &str, (offset, length): (u32, u32)| -> Result<BitField, ImageError> {
            if length != 8 {
                return Err(ImageError::Format(format!(
                    "{name} length {length} is not 8"
                )));
            }
            if offset > 24 {
                return Err(ImageError::Format(format!(
                    "{name} offset {offset} overflows 32 bits"
                )));
            }
            Ok(BitField { offset, length })
        };
        let red = field("red", red)?;
        let green = field("green", green)?;
        let blue = field("blue", blue)?;
        let alpha = match alpha {
            Some((offset, 0)) => {
                let _ = offset;
                None
            }
            Some((offset, length)) => Some(field("alpha", (offset, length))?),
            None => None,
        };
        Ok(PixelFormat {
            bits_per_pixel,
            red,
            green,
            blue,
            alpha,
        })
    }

    pub fn from_var(var: &crate::hw::fbdev::FbVarScreeninfo) -> Result<Self, ImageError> {
        PixelFormat::new(
            var.bits_per_pixel,
            (var.red.offset, var.red.length),
            (var.green.offset, var.green.length),
            (var.blue.offset, var.blue.length),
            (var.transp.length > 0).then_some((var.transp.offset, var.transp.length)),
        )
    }

    pub fn pack(&self, r: u8, g: u8, b: u8) -> u32 {
        let mut word = (u32::from(r) << self.red.offset)
            | (u32::from(g) << self.green.offset)
            | (u32::from(b) << self.blue.offset);
        if let Some(alpha) = self.alpha {
            word |= 0xFFu32 << alpha.offset;
        }
        word
    }
}

/// A packed visible frame ready to be written at `offset` bytes into fb0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedFrame {
    pub offset: u64,
    pub bytes: Vec<u8>,
}

/// Pack RGBA8 pixels into 32-bit fb words using `line_length` as the row
/// stride; bytes after `width * 4` in each row are zero padding.  The write
/// starts at `yoffset * line_length`.
pub fn pack_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
    format: PixelFormat,
    line_length: u32,
    yoffset: u32,
) -> Result<PackedFrame, ImageError> {
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| ImageError::PixelData("width overflow".into()))?;
    if rgba.len() != row_bytes * height as usize {
        return Err(ImageError::PixelData(format!(
            "rgba length {} does not match {width}x{height}",
            rgba.len()
        )));
    }
    if (line_length as usize) < row_bytes {
        return Err(ImageError::PixelData(format!(
            "line_length {line_length} is smaller than row bytes {row_bytes}"
        )));
    }
    let stride = line_length as usize;
    let mut bytes = vec![0u8; stride * height as usize];
    for y in 0..height as usize {
        let dst_row = &mut bytes[y * stride..y * stride + stride];
        let src_row = &rgba[y * row_bytes..(y + 1) * row_bytes];
        for (x, px) in src_row.chunks_exact(4).enumerate() {
            let word = format.pack(px[0], px[1], px[2]);
            dst_row[x * 4..x * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
    }
    Ok(PackedFrame {
        offset: u64::from(yoffset) * u64::from(line_length),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_card_decodes_to_1280x720_rgba() {
        let img = decode(BUILTIN_PNG).expect("builtin test card must decode");
        assert_eq!((img.width, img.height), (WIDTH, HEIGHT));
        assert_eq!(img.rgba.len(), 1280 * 720 * 4);
        // Top-left pixel is part of the 8 px bright safe border.
        assert_eq!(&img.rgba[0..4], &[255, 200, 0, 255]);
    }

    #[test]
    fn a_wrong_sized_png_is_rejected() {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 16, 16);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![0u8; 16 * 16 * 3]).unwrap();
        }
        match decode(&out) {
            Err(ImageError::Dimensions { width, height }) => {
                assert_eq!((width, height), (16, 16));
            }
            other => panic!("expected dimension error, got {other:?}"),
        }
    }

    #[test]
    fn non_eight_bit_and_grey_pngs_are_rejected() {
        let mut grey = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut grey, WIDTH, HEIGHT);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![0u8; (WIDTH * HEIGHT) as usize])
                .unwrap();
        }
        match decode(&grey) {
            Err(ImageError::Format(msg)) => assert!(msg.contains("Grayscale"), "{msg}"),
            other => panic!("expected format error, got {other:?}"),
        }

        let mut sixteen = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut sixteen, WIDTH, HEIGHT);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Sixteen);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![0u8; (WIDTH * HEIGHT * 6) as usize])
                .unwrap();
        }
        match decode(&sixteen) {
            Err(ImageError::Format(msg)) => assert!(msg.contains("bit depth"), "{msg}"),
            other => panic!("expected format error, got {other:?}"),
        }
    }

    #[test]
    fn a_rgba_png_decodes_too() {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, WIDTH, HEIGHT);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&vec![0xABu8; (WIDTH * HEIGHT * 4) as usize])
                .unwrap();
        }
        let img = decode(&out).unwrap();
        assert_eq!(img.rgba.len(), 1280 * 720 * 4);
        assert_eq!(&img.rgba[0..4], &[0xAB; 4]);
    }

    #[test]
    fn decode_any_accepts_arbitrary_sizes_and_grayscale() {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 4, 4);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[0x7Fu8; 16]).unwrap();
        }
        let img = decode_any(&out).unwrap();
        assert_eq!((img.width, img.height), (4, 4));
        assert_eq!(&img.rgba[0..4], &[0x7F, 0x7F, 0x7F, 0xFF]);
        assert_eq!(img.rgba.len(), 64);
        // `decode` keeps its strict 1280x720 RGB/RGBA contract for test cards.
        assert!(matches!(decode(&out), Err(ImageError::Dimensions { .. })));
    }

    #[test]
    fn decode_any_dispatches_jpeg_by_magic() {
        let jpeg = include_bytes!("../tests/fixtures/red.jpg");
        let img = decode_any(jpeg).unwrap();
        assert_eq!((img.width, img.height), (1, 1));
        assert_eq!(img.rgba.len(), 4);
        assert!(img.rgba[0] > 180 && img.rgba[1] < 80 && img.rgba[2] < 80, "{:?}", img.rgba);
        assert_eq!(img.rgba[3], 0xFF);
        assert!(decode_any(b"not an image").is_err());
    }

    #[test]
    fn corrupted_png_fails_to_decode() {
        assert!(matches!(decode(b"not a png"), Err(ImageError::Png(_))));
    }

    #[test]
    fn bgra_words_are_packed_from_the_field_offsets() {
        let fmt = PixelFormat::new(32, (16, 8), (8, 8), (0, 8), Some((24, 8))).unwrap();
        // Pure red -> byte 2 (bits 16..24); little-endian 0x00FF0000 => 00 00 FF 00.
        let frame = pack_frame(&[255, 0, 0, 128], 1, 1, fmt, 4, 0).unwrap();
        assert_eq!(frame.bytes, vec![0x00, 0x00, 0xFF, 0xFF]);
        let frame = pack_frame(&[0x12, 0x34, 0x56, 0xFF], 1, 1, fmt, 4, 0).unwrap();
        assert_eq!(frame.bytes, vec![0x56, 0x34, 0x12, 0xFF]);
    }

    #[test]
    fn xrgb_words_leave_alpha_full_when_no_alpha_field() {
        let fmt = PixelFormat::new(32, (16, 8), (8, 8), (0, 8), None).unwrap();
        let frame = pack_frame(&[0x12, 0x34, 0x56, 0x00], 1, 1, fmt, 4, 0).unwrap();
        assert_eq!(frame.bytes, vec![0x56, 0x34, 0x12, 0x00]);
    }

    #[test]
    fn unusual_rgb_offsets_follow_the_bitfields() {
        // RGB565-style ordering but 8-bit fields: r at 0, g at 8, b at 16.
        let fmt = PixelFormat::new(32, (0, 8), (8, 8), (16, 8), None).unwrap();
        let frame = pack_frame(&[0xAA, 0xBB, 0xCC, 0], 1, 1, fmt, 4, 0).unwrap();
        assert_eq!(frame.bytes, vec![0xAA, 0xBB, 0xCC, 0x00]);
    }

    #[test]
    fn stride_padding_is_zeroed_and_rows_line_up() {
        let fmt = PixelFormat::new(32, (16, 8), (8, 8), (0, 8), None).unwrap();
        let rgba = [
            255, 0, 0, 255, // row 0 px 0 red
            0, 255, 0, 255, // row 0 px 1 green
            0, 0, 255, 255, // row 1 px 0 blue
            255, 255, 255, 255, // row 1 px 1 white
        ];
        // 2 px * 4 bytes = 8, stride 12 (+4 padding).
        let frame = pack_frame(&rgba, 2, 2, fmt, 12, 0).unwrap();
        assert_eq!(frame.offset, 0);
        assert_eq!(frame.bytes.len(), 24);
        assert_eq!(&frame.bytes[0..4], &[0, 0, 255, 0]); // red -> B=0 G=0 R=FF
        assert_eq!(&frame.bytes[4..8], &[0, 255, 0, 0]); // green
        assert_eq!(&frame.bytes[8..12], &[0, 0, 0, 0]); // padding
        assert_eq!(&frame.bytes[12..16], &[255, 0, 0, 0]); // blue
        assert_eq!(&frame.bytes[16..20], &[255, 255, 255, 0]); // white
        assert_eq!(&frame.bytes[20..24], &[0, 0, 0, 0]);
    }

    #[test]
    fn the_yoffset_moves_the_write_offset() {
        let fmt = PixelFormat::new(32, (16, 8), (8, 8), (0, 8), None).unwrap();
        let frame = pack_frame(&[0, 0, 0, 255], 1, 1, fmt, 8, 3).unwrap();
        assert_eq!(frame.offset, 24);
    }

    #[test]
    fn invalid_formats_are_rejected() {
        assert!(PixelFormat::new(16, (11, 5), (5, 6), (0, 5), None).is_err());
        assert!(PixelFormat::new(32, (16, 8), (8, 8), (0, 4), None).is_err());
        assert!(PixelFormat::new(32, (28, 8), (8, 8), (0, 8), None).is_err());
        assert!(PixelFormat::new(32, (16, 8), (8, 8), (0, 8), Some((25, 8))).is_err());
    }

    #[test]
    fn pack_rejects_short_buffers_and_narrow_strides() {
        let fmt = PixelFormat::new(32, (16, 8), (8, 8), (0, 8), None).unwrap();
        assert!(matches!(
            pack_frame(&[0; 4], 2, 1, fmt, 8, 0),
            Err(ImageError::PixelData(_))
        ));
        assert!(matches!(
            pack_frame(&[0; 8], 2, 1, fmt, 4, 0),
            Err(ImageError::PixelData(_))
        ));
    }

    #[test]
    fn a_full_hd_frame_packs_to_stride_times_height() {
        let img = decode(BUILTIN_PNG).unwrap();
        let fmt = PixelFormat::new(32, (16, 8), (8, 8), (0, 8), Some((24, 8))).unwrap();
        let frame = pack_frame(&img.rgba, img.width, img.height, fmt, 1280 * 4, 0).unwrap();
        assert_eq!(frame.bytes.len(), 1280 * 720 * 4);
        assert_eq!(frame.offset, 0);
    }
}
