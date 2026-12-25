//! Image assets: the bytes a document carries, and their decoded pixels.

use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;
use std::sync::Arc;

use image::{DynamicImage, ImageFormat};
use ligma_formats::pictures::decode;
use ligma_formats::raster::encode_jpg;
use rune::Pixels;
use sha2::{Digest, Sha256};

/// Larger pictures are scaled down on import; more pixels than this don't
/// survive any export and only cost memory.
const MAX_SIDE: u32 = 8192;

/// A picture that fits the limit. Photos stay JPEG, or they would grow many
/// times larger.
fn smaller(img: &DynamicImage, photo: bool) -> image::ImageResult<Vec<u8>> {
    let img = img.thumbnail(MAX_SIDE, MAX_SIDE);
    if photo {
        return encode_jpg(&img.to_rgb8(), img.width(), img.height());
    }
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png)?;
    Ok(png.into_inner())
}

#[derive(Default)]
pub struct Images {
    bytes: HashMap<String, Arc<[u8]>>,
    decoded: HashMap<String, Option<Pixels>>,
}

pub struct Picture {
    pub key: String,
    pub width: u32,
    pub height: u32,
}

impl Images {
    pub fn insert(&mut self, key: String, bytes: Arc<[u8]>) {
        self.decoded.remove(&key);
        self.bytes.insert(key, bytes);
    }

    /// Adds a picture under its content hash, the name the server uses too.
    pub fn import(&mut self, bytes: Vec<u8>) -> Result<Picture, String> {
        let img = decode(&bytes).map_err(|e| format!("This picture can't be read: {e}."))?;
        let (width, height) = (img.width(), img.height());
        let bytes = if width.max(height) > MAX_SIDE {
            let photo = image::guess_format(&bytes).is_ok_and(|f| f == ImageFormat::Jpeg);
            smaller(&img, photo).map_err(|e| format!("This picture can't be scaled down: {e}."))?
        } else {
            bytes
        };
        let digest = Sha256::digest(&bytes);
        let key: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        self.insert(key.clone(), bytes.into());
        Ok(Picture { key, width, height })
    }

    pub fn bytes(&self, key: &str) -> Option<&Arc<[u8]>> {
        self.bytes.get(key)
    }

    pub fn rgba(&self, key: &str) -> Option<image::RgbaImage> {
        decode(self.bytes.get(key)?).ok().map(|i| i.to_rgba8())
    }

    /// Decoded pixels, kept so an image is uploaded to the GPU once.
    pub fn pixels(&mut self, key: &str) -> Option<Pixels> {
        if !self.decoded.contains_key(key) {
            let pixels = self.rgba(key).map(|i| Pixels::from_rgba(i.width(), i.height(), i.into_raw()));
            self.decoded.insert(key.to_string(), pixels);
        }
        self.decoded.get(key).cloned().flatten()
    }

    /// The assets a document needs, for writing it to disk.
    pub fn used(&self, keys: &BTreeSet<String>) -> Vec<(String, Arc<[u8]>)> {
        keys.iter().filter_map(|k| Some((k.clone(), self.bytes.get(k)?.clone()))).collect()
    }

    pub fn clear(&mut self) {
        self.bytes.clear();
        self.decoded.clear();
    }
}
