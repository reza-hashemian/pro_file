//! A picture of what is in a film or a PDF. The programs of the system draw it,
//! so nothing here has to understand these formats.

use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const VIDEOS: [&str; 14] = [
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "flv", "wmv", "mpg", "mpeg", "3gp", "mts", "m2ts",
    "ogv",
];

/// A broken file, or a disk that does not answer, must not hold up the others.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Video,
    Pdf,
}

pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some(Kind::Pdf),
        ext if VIDEOS.contains(&ext) => Some(Kind::Video),
        _ => None,
    }
}

/// Whether this system can draw them.
#[derive(Serialize)]
pub struct Able {
    pub video: bool,
    pub pdf: bool,
}

pub fn able() -> Able {
    let any = |names: &[&str]| cfg!(not(target_os = "linux")) || names.iter().any(|n| has(n));
    Able {
        video: any(&["ffmpeg", "ffmpegthumbnailer", "totem-video-thumbnailer"]),
        pdf: any(&["pdftocairo", "evince-thumbnailer"]),
    }
}

fn has(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}

pub enum Failed {
    /// Trying again would end the same way.
    Unreadable,
    /// No program for it, or it took too long.
    NotNow,
}

/// Runs a program and gives what it said, or nothing when it had to be stopped.
fn run(program: &str, args: &[&OsStr]) -> Option<(bool, String)> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut said = child.stderr.take()?;
    // Read meanwhile, or a talkative program would wait for us.
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = said.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let end = Instant::now() + PATIENCE;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                // Stuck in the disk it may not end even now.
                std::thread::spawn(move || child.wait());
                return None;
            }
        }
    };
    Some((status.success(), reader.join().unwrap_or_default()))
}

/// Where in the film to look, and the stream of a cover that came with it.
fn read_probe(text: &str) -> (f64, Option<String>) {
    let length = text
        .split_once("Duration: ")
        .and_then(|(_, rest)| rest.split(',').next())
        .and_then(|time| {
            time.trim().split(':').try_fold(0.0, |sum, part| {
                Some(sum * 60.0 + part.parse::<f64>().ok()?)
            })
        })
        .unwrap_or(0.0);
    let cover = text
        .lines()
        .find(|line| line.contains("(attached pic)"))
        .and_then(|line| line.split_once("Stream #"))
        .map(|(_, rest)| {
            let digits = |c: &char| c.is_ascii_digit() || *c == ':';
            let number: String = rest.chars().take_while(digits).collect();
            number.trim_end_matches(':').to_owned()
        })
        .filter(|number| number.contains(':'));
    // Past the black start, before anything that gives the story away.
    ((length * 0.1).min(300.0), cover)
}

fn ffmpeg(path: &Path, edge: u32, out: &Path) -> Option<bool> {
    let word = OsStr::new;
    // `file:` keeps a name with a colon from being read as an address.
    let as_file = |path: &Path| {
        let mut name = OsString::from("file:");
        name.push(path);
        name
    };
    let (input, target) = (as_file(path), as_file(out));
    // A film may name other places to load from. Only files are opened.
    let open = ["-nostdin", "-hide_banner", "-protocol_whitelist", "file"].map(word);
    let mut probe = open.to_vec();
    probe.extend([word("-i"), &input]);
    let (_, about) = run("ffmpeg", &probe)?;
    let (from, cover) = read_probe(&about);
    let scale = format!("scale='min({edge},iw*sar)':-2");
    for from in [from, 0.0] {
        let from = format!("{from:.1}");
        let mut args = open.to_vec();
        args.extend(["-y", "-threads", "1"].map(word));
        if cover.is_none() {
            args.extend(["-noaccurate_seek", "-ss", &from].map(word));
        }
        args.extend([word("-i"), &input]);
        if let Some(cover) = &cover {
            args.extend(["-map", cover].map(word));
        }
        args.extend(["-an", "-sn", "-frames:v", "1", "-vf", &scale].map(word));
        args.extend(
            [
                "-threads", "1", "-f", "image2", "-update", "1", "-c:v", "png",
            ]
            .map(word),
        );
        args.push(&target);
        run("ffmpeg", &args)?;
        if out.metadata().is_ok_and(|m| m.len() > 0) {
            return Some(true);
        }
    }
    Some(false)
}

/// Draws the cover into the file `out`, which ends in `.png`.
fn draw_with_programs(path: &Path, kind: Kind, edge: u32, out: &Path) -> Result<(), Failed> {
    let size = edge.to_string();
    let size = OsStr::new(&size);
    let word = OsStr::new;
    let bare = out.with_extension("");
    let simple: &[(&str, Vec<&OsStr>)] = match kind {
        Kind::Video => &[
            (
                "ffmpegthumbnailer",
                vec![
                    word("-s"),
                    size,
                    word("-i"),
                    path.as_ref(),
                    word("-o"),
                    out.as_ref(),
                ],
            ),
            (
                "totem-video-thumbnailer",
                vec![word("-s"), size, path.as_ref(), out.as_ref()],
            ),
        ],
        Kind::Pdf => &[
            (
                "pdftocairo",
                vec![
                    word("-png"),
                    word("-singlefile"),
                    word("-f"),
                    word("1"),
                    word("-l"),
                    word("1"),
                    word("-scale-to"),
                    size,
                    path.as_ref(),
                    bare.as_ref(),
                ],
            ),
            (
                "evince-thumbnailer",
                vec![word("-s"), size, path.as_ref(), out.as_ref()],
            ),
        ],
    };
    let done = || out.metadata().is_ok_and(|m| m.len() > 0);
    let mut tried = false;
    if kind == Kind::Video && has("ffmpeg") {
        tried = true;
        if ffmpeg(path, edge, out).ok_or(Failed::NotNow)? {
            return Ok(());
        }
    }
    for (program, args) in simple {
        if !has(program) {
            continue;
        }
        tried = true;
        run(program, args).ok_or(Failed::NotNow)?;
        if done() {
            return Ok(());
        }
    }
    Err(if tried {
        Failed::Unreadable
    } else {
        Failed::NotNow
    })
}

/// Quick Look of macOS knows every kind of file that Finder does.
fn draw_with_quick_look(path: &Path, edge: u32, out: &Path) -> Result<(), Failed> {
    let dir = out.with_extension("dir");
    let _ = std::fs::create_dir_all(&dir);
    let size = edge.to_string();
    let args = [
        OsStr::new("-t"),
        OsStr::new("-s"),
        OsStr::new(&size),
        OsStr::new("-o"),
        dir.as_ref(),
        path.as_ref(),
    ];
    let ran = run("qlmanage", &args);
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".png");
    let made = std::fs::rename(dir.join(name), out);
    let _ = std::fs::remove_dir_all(&dir);
    match (ran, made) {
        (None, _) => Err(Failed::NotNow),
        (_, Ok(())) => Ok(()),
        _ => Err(Failed::Unreadable),
    }
}

/// The cover, about `edge` large. `spare` is a free name for files on the way.
pub fn draw(
    path: &Path,
    kind: Kind,
    edge: u32,
    spare: &Path,
) -> Result<image::DynamicImage, Failed> {
    #[cfg(windows)]
    {
        let _ = (kind, spare);
        shell::draw(path, edge).ok_or(Failed::Unreadable)
    }
    #[cfg(not(windows))]
    {
        let out: PathBuf = spare.with_extension("png");
        let drawn = if cfg!(target_os = "macos") {
            draw_with_quick_look(path, edge, &out)
        } else {
            draw_with_programs(path, kind, edge, &out)
        };
        let image = drawn.and_then(|()| image::open(&out).map_err(|_| Failed::Unreadable));
        let _ = std::fs::remove_file(&out);
        image
    }
}

/// The same pictures that Explorer shows.
#[cfg(windows)]
mod shell {
    use std::path::Path;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
        GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
    };
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK,
        SIIGBF_THUMBNAILONLY,
    };
    use windows::core::HSTRING;

    pub fn draw(path: &Path, edge: u32) -> Option<image::DynamicImage> {
        let path = HSTRING::from(path.as_os_str());
        // A thread of its own, so that COM starts and ends with it.
        std::thread::spawn(move || {
            // SAFETY: COM is ended on the same thread, after everything made with it is gone.
            unsafe {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return None;
                }
                let image = ask(&path, edge as i32);
                CoUninitialize();
                image
            }
        })
        .join()
        .ok()?
    }

    unsafe fn ask(path: &HSTRING, edge: i32) -> Option<image::DynamicImage> {
        // SAFETY: the picture is deleted once, after its points were copied.
        unsafe {
            let item: IShellItemImageFactory = SHCreateItemFromParsingName(path, None).ok()?;
            let size = SIZE { cx: edge, cy: edge };
            let picture = item
                .GetImage(size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
                .ok()?;
            let image = points(picture);
            let _ = DeleteObject(HGDIOBJ(picture.0));
            image
        }
    }

    unsafe fn points(picture: HBITMAP) -> Option<image::DynamicImage> {
        // SAFETY: the buffer holds exactly the lines that are asked for.
        unsafe {
            let mut about = BITMAP::default();
            let room = size_of::<BITMAP>() as i32;
            let into = (&raw mut about).cast();
            if GetObjectW(HGDIOBJ(picture.0), room, Some(into)) == 0 {
                return None;
            }
            let (width, height) = (about.bmWidth, about.bmHeight.abs());
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // From the top.
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
            let mut bytes = vec![0u8; width as usize * height as usize * 4];
            let screen = GetDC(None);
            let lines = GetDIBits(
                screen,
                picture,
                0,
                height,
                Some(bytes.as_mut_ptr().cast()),
                &raw mut info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(None, screen);
            if lines == 0 {
                return None;
            }
            let colors = bytes.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]);
            image::RgbImage::from_raw(width, height, colors.collect()).map(Into::into)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ffmpeg_says_about_a_film() {
        let text = "Input #0, matroska\n  Duration: 01:02:03.50, start: 0.0, bitrate: 5\n  \
            Stream #0:0(eng): Video: h264\n  Stream #0:12: Video: mjpeg (attached pic)\n";
        let (from, cover) = read_probe(text);
        assert!((from - 300.0).abs() < 0.01);
        assert_eq!(cover.as_deref(), Some("0:12"));
        let text = "Duration: 00:00:20.00, x\n Stream #0:1[0x2](und): Video: png (attached pic)";
        assert_eq!(read_probe(text), (2.0, Some("0:1".into())));
        assert_eq!(read_probe("Duration: N/A, start"), (0.0, None));
    }

    #[test]
    fn kinds() {
        assert!(kind(Path::new("a.MKV")) == Some(Kind::Video));
        assert!(kind(Path::new("a.pdf")) == Some(Kind::Pdf));
        assert!(
            kind(Path::new("a.ts")).is_none(),
            "nearly always TypeScript"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_real_film_and_a_file_that_only_looks_like_one() {
        if !has("ffmpeg") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let film = dir.path().join("a: film.mp4");
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .args(["color=red:s=320x180:d=2", "-pix_fmt", "yuv420p"])
            .arg(format!("file:{}", film.display()))
            .status();
        if !made.unwrap().success() {
            return; // Without an encoder there is nothing to test with.
        }
        let spare = dir.path().join("spare");
        let Ok(image) = draw(&film, Kind::Video, 160, &spare) else {
            panic!("no picture");
        };
        let image = image.to_rgb8();
        assert_eq!(image.dimensions(), (160, 90));
        assert!(image.get_pixel(80, 45)[0] > 200);
        std::fs::write(&film, "not a film").unwrap();
        assert!(draw(&film, Kind::Video, 160, &spare).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
