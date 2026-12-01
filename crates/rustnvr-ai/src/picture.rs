//! Pictures handed to the built-in engines: JPEG decoding and resizing.

use crate::AiError;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// The RGB pixels of `jpeg` (3 bytes each, row by row), its width and height.
pub(crate) fn decode_rgb(jpeg: &[u8]) -> Result<(Vec<u8>, usize, usize), AiError> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let pixels = decoder
        .decode()
        .map_err(|e| AiError::Provider(format!("JPEG: {e:?}")))?;
    let (width, height) = decoder
        .dimensions()
        .ok_or_else(|| AiError::Provider("JPEG without dimensions".to_owned()))?;
    if pixels.len() != width * height * 3 || width == 0 || height == 0 {
        return Err(AiError::Provider("unexpected JPEG layout".to_owned()));
    }
    Ok((pixels, width, height))
}

/// `rgb` (`width`×`height`) stretched to `to_width`×`to_height` (bilinear,
/// aspect not kept, as the SSD models of the Coral were trained), RGB
/// interleaved: the `1×H×W×3` input of a TensorFlow Lite model.
#[cfg_attr(not(feature = "edgetpu"), allow(dead_code))]
pub(crate) fn stretch_rgb(
    rgb: &[u8],
    width: usize,
    height: usize,
    to_width: usize,
    to_height: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; to_width * to_height * 3];
    let (sx_ratio, sy_ratio) = (
        width as f32 / to_width as f32,
        height as f32 / to_height as f32,
    );
    let sample = |x: usize, y: usize, c: usize| f32::from(rgb[(y * width + x) * 3 + c]);
    for y in 0..to_height {
        let sy = ((y as f32 + 0.5) * sy_ratio - 0.5).clamp(0.0, (height - 1) as f32);
        let (y0, fy) = (sy.floor() as usize, sy.fract());
        let y1 = (y0 + 1).min(height - 1);
        for x in 0..to_width {
            let sx = ((x as f32 + 0.5) * sx_ratio - 0.5).clamp(0.0, (width - 1) as f32);
            let (x0, fx) = (sx.floor() as usize, sx.fract());
            let x1 = (x0 + 1).min(width - 1);
            for c in 0..3 {
                let top = sample(x0, y0, c) * (1.0 - fx) + sample(x1, y0, c) * fx;
                let bottom = sample(x0, y1, c) * (1.0 - fx) + sample(x1, y1, c) * fx;
                out[(y * to_width + x) * 3 + c] =
                    (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretch_keeps_colours_and_fills_the_target() {
        // 4×2: left half red, right half blue; stretched to 2×2.
        let mut rgb = Vec::new();
        for _ in 0..2 {
            rgb.extend([255u8, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255]);
        }
        let out = stretch_rgb(&rgb, 4, 2, 2, 2);
        assert_eq!(out.len(), 12);
        assert_eq!(&out[0..3], &[255, 0, 0]);
        assert_eq!(&out[3..6], &[0, 0, 255]);
        assert_eq!(&out[6..9], &[255, 0, 0]);
    }
}
