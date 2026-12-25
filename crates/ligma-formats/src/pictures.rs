//! Reading picture files into pixels.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

/// Decodes a picture the right way up: cameras store photos as the sensor
/// saw them, with a note on how to turn them. The colors come out as sRGB, which
/// is what the rest of the app draws in.
pub fn decode(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
    // A tiny file can claim to be an enormous picture.
    Limits::default().reserve(decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    let profile = decoder.icc_profile().ok().flatten();
    let mut img = DynamicImage::from_decoder(decoder)?;
    if let Some(srgb) = profile.and_then(|p| to_srgb(&img, &p)) {
        img = srgb;
    }
    img.apply_orientation(orientation);
    Ok(img)
}

/// The same picture in sRGB. Phones and cameras save photos in wider color
/// spaces, which look dull when taken for sRGB. A profile that can't be used
/// changes nothing.
fn to_srgb(img: &DynamicImage, profile: &[u8]) -> Option<DynamicImage> {
    let profile = ColorProfile::new_from_slice(profile).ok()?;
    if profile.color_space != DataColorSpace::Rgb || !img.color().has_color() {
        return None;
    }
    let options = TransformOptions::default();
    let srgb = ColorProfile::new_srgb();
    if img.color().has_alpha() {
        let mut out = img.to_rgba8();
        let to = profile.create_transform_8bit(Layout::Rgba, &srgb, Layout::Rgba, options).ok()?;
        to.transform(&img.to_rgba8(), &mut out).ok()?;
        Some(out.into())
    } else {
        let mut out = img.to_rgb8();
        let to = profile.create_transform_8bit(Layout::Rgb, &srgb, Layout::Rgb, options).ok()?;
        to.transform(&img.to_rgb8(), &mut out).ok()?;
        Some(out.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;

    #[test]
    fn photos_in_a_wide_color_space_keep_their_colors() {
        let encoded = |profile: Option<ColorProfile>| {
            let mut out = Vec::new();
            let mut png = image::codecs::png::PngEncoder::new(&mut out);
            if let Some(p) = profile {
                png.set_icc_profile(p.encode().unwrap()).unwrap();
            }
            png.write_image(&[200, 100, 50, 128], 1, 1, image::ExtendedColorType::Rgba8).unwrap();
            decode(&out).unwrap().to_rgba8().get_pixel(0, 0).0
        };
        assert_eq!(encoded(None), [200, 100, 50, 128]);
        let same = encoded(Some(ColorProfile::new_srgb()));
        assert!(same.iter().zip([200, 100, 50, 128]).all(|(a, b)| a.abs_diff(b) <= 1), "{same:?}");
        // The same numbers mean a stronger orange in Display P3.
        let wide = encoded(Some(ColorProfile::new_display_p3()));
        assert!(wide[0] > 208 && wide[1] < 100 && wide[2] < 40 && wide[3] == 128, "{wide:?}");
    }
}
