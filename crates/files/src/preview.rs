use pro_file_sync::copy;
use serde::Serialize;
use std::fs;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use crate::covers::{self, Failed};
use crate::error::{At, Code, Failure, Result};

const TEXT_LIMIT: u64 = 256 * 1024;

#[derive(Debug, Serialize)]
pub struct Text {
    /// `None` when the file is not text.
    pub text: Option<String>,
    pub truncated: bool,
}

pub fn text(path: &Path) -> Result<Text> {
    let file = copy::open_regular(path).at(path)?;
    let size = file.metadata().at(path)?.len();
    let mut bytes = Vec::new();
    file.take(TEXT_LIMIT).read_to_end(&mut bytes).at(path)?;
    Ok(Text {
        text: decode(&bytes),
        truncated: size > TEXT_LIMIT,
    })
}

fn decode(bytes: &[u8]) -> Option<String> {
    if let Some((encoding, skip)) = encoding_rs::Encoding::for_bom(bytes) {
        return Some(
            encoding
                .decode_without_bom_handling(&bytes[skip..])
                .0
                .into(),
        );
    }
    if bytes.contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.into()),
        // Cut in the middle of a letter by the limit above.
        Err(e) if e.error_len().is_none() => {
            Some(String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into())
        }
        // Old Persian text, above all subtitles, is almost always Windows-1256.
        Err(_) => Some(encoding_rs::WINDOWS_1256.decode(bytes).0.into()),
    }
}

pub struct Picture {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// A picture no larger than `edge`, cached by path, size and time.
pub fn picture(path: &Path, edge: u32, cache: &Path) -> Result<Picture> {
    let mut file = copy::open_regular(path).at(path)?;
    let meta = file.metadata().at(path)?;
    let ext = path.extension().unwrap_or_default().to_ascii_lowercase();
    if ext == "svg" {
        // Safe inside <img>, where scripts and outside links do not run.
        let mut bytes = Vec::new();
        file.take(8 << 20).read_to_end(&mut bytes).at(path)?;
        return Ok(Picture {
            mime: "image/svg+xml",
            bytes,
        });
    }
    let key = format!(
        "{}\0{}\0{}\0{edge}",
        path.display(),
        meta.len(),
        copy::mtime_ns(&meta)
    );
    let cached: PathBuf = cache.join(blake3::hash(key.as_bytes()).to_hex().as_str());
    let bad = |e: image::ImageError| Failure::new(Code::Other, path, e);
    if let Ok(bytes) = fs::read(&cached) {
        if bytes.is_empty() {
            return Err(Failure::new(Code::Other, path, "has no cover"));
        }
        let mime = if bytes.starts_with(b"\x89PNG") {
            "image/png"
        } else {
            "image/jpeg"
        };
        return Ok(Picture { mime, bytes });
    }
    if let Some(kind) = covers::kind(path) {
        drop(file);
        let _ = fs::create_dir_all(cache);
        return match covers::draw(path, kind, edge, &cached) {
            Ok(image) => store(shrink(image, edge), &cached).map_err(bad),
            Err(why) => {
                if matches!(why, Failed::Unreadable) {
                    // Remembered, or every look at the folder would try again.
                    let _ = fs::write(&cached, []);
                }
                Err(Failure::new(Code::Other, path, "has no cover"))
            }
        };
    }
    file.rewind().at(path)?;
    let mut reader = image::ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .at(path)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let turn = image::ImageDecoder::orientation(&mut decoder).map_err(bad)?;
    let mut image = shrink(
        image::DynamicImage::from_decoder(decoder).map_err(bad)?,
        edge,
    );
    image.apply_orientation(turn);
    store(image, &cached).map_err(bad)
}

fn shrink(image: image::DynamicImage, edge: u32) -> image::DynamicImage {
    if image.width() > edge || image.height() > edge {
        return image.thumbnail(edge, edge);
    }
    image
}

fn store(mut image: image::DynamicImage, cached: &Path) -> image::ImageResult<Picture> {
    let (mime, format) = if image.color().has_alpha() {
        ("image/png", image::ImageFormat::Png)
    } else {
        ("image/jpeg", image::ImageFormat::Jpeg)
    };
    if format == image::ImageFormat::Jpeg {
        image = image.to_rgb8().into();
    }
    let mut bytes = Vec::new();
    image.write_to(&mut Cursor::new(&mut bytes), format)?;
    // The cache only saves time; without it everything still works.
    let _ = fs::create_dir_all(cached.parent().unwrap_or(cached))
        .and_then(|()| fs::write(cached, &bytes));
    Ok(Picture { mime, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persian_text_in_any_encoding() {
        let windows = encoding_rs::WINDOWS_1256.encode("سلام دنيا").0;
        assert_eq!(decode(&windows).unwrap(), "سلام دنيا");
        assert_eq!(decode("سلام".as_bytes()).unwrap(), "سلام");
        assert_eq!(decode(&"سلام".as_bytes()[..7]).unwrap(), "سلا");
        assert_eq!(decode(b"\xff\xfeh\0i\0").unwrap(), "hi");
        assert!(decode(b"\x7fELF\0\0").is_none());
    }

    #[test]
    fn pictures_are_shrunk_and_cached() {
        let dir = tempfile::tempdir().unwrap();
        let (file, cache) = (dir.path().join("a.png"), dir.path().join("cache"));
        image::RgbImage::new(800, 400).save(&file).unwrap();
        let picture_of = || picture(&file, 200, &cache).unwrap();
        let first = picture_of();
        let size = image::load_from_memory(&first.bytes).unwrap();
        assert_eq!((size.width(), size.height()), (200, 100));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
        assert_eq!(picture_of().bytes, first.bytes);
        fs::write(&file, "not a picture").unwrap();
        assert!(picture(&file, 200, &cache).is_err());
    }
}
