//! What glass lets through on Linux. No desktop there blurs what lies behind a
//! window for every program, so the window draws the wallpaper itself, blurred.

use image::{DynamicImage, ImageFormat, Rgb};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use crate::error::{At, Code, Failure, Result};
use crate::preview::{self, Picture};
use pro_file_sync::copy;

/// Small on purpose: the window stretches it, which blurs it further for nothing.
const EDGE: u32 = 200;
const BLUR: f32 = 7.0;

/// Changes with the wallpaper. `None`: there is none that can be read.
pub fn version() -> Option<String> {
    let path = wallpaper()?;
    let meta = path.metadata().ok()?;
    let text = format!(
        "{}\0{}\0{}",
        path.display(),
        meta.len(),
        copy::mtime_ns(&meta)
    );
    Some(blake3::hash(text.as_bytes()).to_hex()[..16].to_owned())
}

pub fn picture(dark: bool, cache: &Path) -> Result<Picture> {
    let none = || Failure::new(Code::NotFound, Path::new(""), "no wallpaper");
    let path = wallpaper().ok_or_else(none)?;
    let key = version().ok_or_else(none)?;
    let cached = cache.join(format!("backdrop-{key}-{dark}"));
    let mime = "image/png";
    if let Ok(bytes) = fs::read(&cached) {
        return Ok(Picture { mime, bytes });
    }
    let small = preview::picture(&path, EDGE, cache).or_else(|_| convert(&path, cache))?;
    let bad = |e: image::ImageError| Failure::new(Code::Other, &path, e);
    let image = image::load_from_memory(&small.bytes).map_err(bad)?;
    let image = soften(&image, dark);
    let mut bytes = Vec::new();
    // Not JPEG: its squares would show when stretched.
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .map_err(bad)?;
    let _ = fs::create_dir_all(cache).and_then(|()| fs::write(&cached, &bytes));
    Ok(Picture { mime, bytes })
}

/// Blurs, and keeps the light away from the colour of the letters: a black wallpaper
/// must not make dark text unreadable.
fn soften(image: &DynamicImage, dark: bool) -> DynamicImage {
    let mut image = image.blur(BLUR).to_rgb8();
    for Rgb(pixel) in image.pixels_mut() {
        let [r, g, b] = pixel.map(f32::from);
        let gray = 0.299 * r + 0.587 * g + 0.114 * b;
        *pixel = [r, g, b].map(|c| {
            let lively = gray + (c - gray) * 1.35;
            let toned = if dark {
                lively * 0.5
            } else {
                255.0 - (255.0 - lively) * 0.55
            };
            toned.clamp(0.0, 255.0) as u8
        });
    }
    image.into()
}

/// GNOME's own tool knows the formats of its wallpapers, such as JPEG XL.
fn convert(path: &Path, cache: &Path) -> Result<Picture> {
    let program = Path::new("gdk-pixbuf-thumbnailer");
    let _ = fs::create_dir_all(cache);
    let out = cache.join(format!("backdrop-{}.png", std::process::id()));
    let done = std::process::Command::new(program)
        .args(["-s", &EDGE.to_string()])
        .args([path, &out])
        .output()
        .at(program)?;
    let bytes = fs::read(&out);
    let _ = fs::remove_file(&out);
    if !done.status.success() {
        return Err(Failure::new(Code::Other, path, "not a picture"));
    }
    Ok(Picture {
        mime: "image/png",
        bytes: bytes.at(path)?,
    })
}

#[cfg(target_os = "linux")]
fn wallpaper() -> Option<PathBuf> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let found = if desktop.contains("KDE") {
        let list = dirs::config_dir()?.join("plasma-org.kde.plasma.desktop-appletsrc");
        kde(&fs::read_to_string(list).ok()?)?
    } else {
        let schema = match () {
            () if desktop.contains("Cinnamon") => "org.cinnamon.desktop.background",
            () => "org.gnome.desktop.background",
        };
        let dark = setting("org.gnome.desktop.interface", "color-scheme")
            .is_some_and(|scheme| scheme == "prefer-dark");
        let own = dark.then(|| setting(schema, "picture-uri-dark")).flatten();
        let uri = own.or_else(|| setting(schema, "picture-uri"))?;
        crate::read_address(uri.as_ref())?.select.pop()?
    };
    resolve(found)
}

#[cfg(not(target_os = "linux"))]
fn wallpaper() -> Option<PathBuf> {
    None
}

fn setting(schema: &str, key: &str) -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(["get", schema, key])
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim().trim_matches('\'');
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}

/// The last `Image=` in Plasma's list of widgets.
fn kde(list: &str) -> Option<PathBuf> {
    let image = list.lines().rev().find_map(|l| l.strip_prefix("Image="))?;
    Some(image.trim_start_matches("file://").into())
}

/// A wallpaper can also be a folder with sizes to choose from, or a list that
/// changes with the time of day.
fn resolve(path: PathBuf) -> Option<PathBuf> {
    if path.is_dir() {
        let images = fs::read_dir(path.join("contents/images")).ok()?;
        return images.flatten().map(|e| e.path()).max();
    }
    if path.extension().is_some_and(|e| e == "xml") {
        return first_in(&fs::read_to_string(&path).ok()?).filter(|p| p.is_file());
    }
    path.is_file().then_some(path)
}

fn first_in(xml: &str) -> Option<PathBuf> {
    let at = |tag: &str| {
        let rest = &xml[xml.find(tag)? + tag.len()..];
        let path = rest[..rest.find('<')?].trim();
        path.starts_with('/').then(|| path.into())
    };
    at("<file>").or_else(|| at("<from>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_stay_readable_on_any_wallpaper() {
        for (color, dark, good) in [(0, false, 100..=200), (255, true, 60..=140)] {
            let image = image::RgbImage::from_pixel(40, 30, Rgb([color; 3]));
            let soft = soften(&image.into(), dark).to_rgb8();
            assert!(good.contains(&soft.get_pixel(20, 15)[0]));
        }
    }

    #[test]
    fn wallpapers_of_desktops() {
        assert_eq!(
            kde("[x]\nImage=file:///a/b.png\n").unwrap(),
            Path::new("/a/b.png")
        );
        let xml = "<background><static><file>/a/day.jpg</file></static></background>";
        assert_eq!(first_in(xml).unwrap(), Path::new("/a/day.jpg"));
        assert!(first_in("<file></file>").is_none());
    }
}
