//! Files shared with other programs, through the system clipboard and by dragging.

use pro_file_files::{Failure, path_of, token_of};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;
use tauri::WebviewWindow;
use tauri::async_runtime::spawn_blocking;

/// What travels between the window and this side.
#[derive(Default, Serialize, Deserialize)]
pub struct Held {
    paths: Vec<String>,
    cut: bool,
}

#[derive(Default, Clone, PartialEq)]
struct Files {
    paths: Vec<PathBuf>,
    cut: bool,
}

type Reply<T> = Result<T, Failure>;

fn failure(e: impl std::fmt::Display) -> Failure {
    Failure::new(pro_file_files::Code::Other, std::path::Path::new(""), e)
}

fn real(tokens: &[String]) -> Reply<Vec<PathBuf>> {
    tokens.iter().map(|t| path_of(t)).collect()
}

#[tauri::command]
pub async fn clipboard_write(window: WebviewWindow, held: Held) -> Reply<()> {
    let files = Files {
        paths: real(&held.paths)?,
        cut: held.cut,
    };
    let (done, wait) = mpsc::channel();
    window
        .run_on_main_thread(move || {
            let _ = done.send(system::write(files));
        })
        .map_err(failure)?;
    spawn_blocking(move || wait.recv())
        .await
        .map_err(failure)?
        .map_err(failure)?
        .map_err(failure)
}

#[tauri::command]
pub async fn clipboard_read(window: WebviewWindow) -> Reply<Held> {
    let (done, wait) = mpsc::channel();
    window
        .run_on_main_thread(move || system::read(done))
        .map_err(failure)?;
    // The program that owns the clipboard may hang; then there is nothing to paste.
    let files = spawn_blocking(move || wait.recv_timeout(Duration::from_secs(4)))
        .await
        .map_err(failure)?
        .unwrap_or_default();
    Ok(Held {
        paths: files.paths.iter().map(|p| token_of(p)).collect(),
        cut: files.cut,
    })
}

/// Hands a drag that left the window over to the system. Answers when it has ended.
#[tauri::command]
pub async fn drag_out(window: WebviewWindow, paths: Vec<String>) -> Reply<()> {
    let paths = real(&paths)?;
    let (done, wait) = mpsc::channel();
    let source = window.clone();
    window
        .run_on_main_thread(move || {
            let ended = done.clone();
            let started = system::drag(&source, paths, move || {
                let _ = ended.send(Ok(()));
            });
            if let Err(e) = started {
                let _ = done.send(Err(e));
            }
        })
        .map_err(failure)?;
    match spawn_blocking(move || wait.recv()).await.map_err(failure)? {
        Ok(Err(e)) => Err(failure(e)),
        _ => Ok(()),
    }
}

const PICTURE: &[u8] = include_bytes!("../icons/32x32.png");

/// Other programs always get a copy; none of them may take the original away.
fn begin(
    #[cfg(target_os = "linux")] source: &gtk::ApplicationWindow,
    #[cfg(not(target_os = "linux"))] source: &WebviewWindow,
    paths: Vec<PathBuf>,
    ended: impl Fn() + Send + 'static,
) -> Result<(), String> {
    drag::start_drag(
        source,
        drag::DragItem::Files(paths),
        drag::Image::Raw(PICTURE.to_vec()),
        move |_, _| ended(),
        drag::Options::default(),
    )
    .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
mod system {
    use super::Files;
    use gtk::gio::prelude::FileExt;
    use gtk::glib::translate::{ToGlibPtr, ToGlibPtrMut};
    use gtk::prelude::{IsA, SeatExt, WidgetExt};
    use gtk::{Clipboard, TargetEntry, TargetFlags, gdk, gio, glib};
    use std::path::PathBuf;
    use std::sync::mpsc::Sender;
    use tauri::WebviewWindow;

    const GNOME: &str = "x-special/gnome-copied-files";
    const URIS: &str = "text/uri-list";
    const KDE_CUT: &str = "application/x-kde-cutselection";

    fn clipboard() -> Clipboard {
        Clipboard::get(&gdk::SELECTION_CLIPBOARD)
    }

    /// The same formats as the file managers of GNOME and KDE, and text for editors.
    pub fn write(files: Files) -> Result<(), String> {
        let clipboard = clipboard();
        if files.paths.is_empty() {
            clipboard.clear();
            return Ok(());
        }
        let uris = files
            .paths
            .iter()
            .map(|p| glib::filename_to_uri(p, None).map(String::from))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let text: Vec<_> = files.paths.iter().map(|p| p.to_string_lossy()).collect();
        let text = text.join("\n");
        let word = if files.cut { "cut" } else { "copy" };
        let gnome = format!("{word}\n{}", uris.join("\n"));
        let list: String = uris.iter().map(|u| format!("{u}\r\n")).collect();
        let targets: Vec<_> = [
            GNOME,
            URIS,
            KDE_CUT,
            "UTF8_STRING",
            "text/plain;charset=utf-8",
        ]
        .iter()
        .zip(0..)
        .map(|(name, i)| TargetEntry::new(name, TargetFlags::empty(), i))
        .collect();
        let set = clipboard.set_with_data(&targets, move |_, data, wanted| {
            let bytes = match wanted {
                0 => gnome.as_bytes(),
                1 => list.as_bytes(),
                2 if files.cut => b"1",
                2 => b"0",
                _ => {
                    data.set_text(&text);
                    return;
                }
            };
            data.set(&data.target(), 8, bytes);
        });
        set.then_some(())
            .ok_or_else(|| "the clipboard is not available".to_owned())
    }

    /// Never waits here: the owner may be this very program.
    pub fn read(done: Sender<Files>) {
        clipboard().request_contents(&gdk::Atom::intern(GNOME), move |clipboard, data| {
            let files = from_gnome(&String::from_utf8_lossy(&data.data()));
            if !files.paths.is_empty() {
                let _ = done.send(files);
                return;
            }
            clipboard.request_contents(&gdk::Atom::intern(URIS), move |clipboard, data| {
                let list = String::from_utf8_lossy(&data.data()).into_owned();
                let paths = local(list.lines());
                clipboard.request_contents(&gdk::Atom::intern(KDE_CUT), move |_, data| {
                    let cut = data.data().first() == Some(&b'1');
                    let _ = done.send(Files { paths, cut });
                });
            });
        });
    }

    fn from_gnome(text: &str) -> Files {
        let mut lines = text.lines();
        let cut = lines.next() == Some("cut");
        Files {
            paths: local(lines),
            cut,
        }
    }

    /// Servers opened in the desktop have a path too, so their files count.
    fn local<'a>(uris: impl Iterator<Item = &'a str>) -> Vec<PathBuf> {
        uris.map(|u| u.trim_matches(['\r', '\0', ' ']))
            .filter(|u| u.contains(":/") && !u.starts_with('#'))
            .filter_map(|u| gio::File::for_uri(u).path())
            .collect()
    }

    pub fn drag(
        window: &WebviewWindow,
        paths: Vec<PathBuf>,
        ended: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        let page = window.clone();
        super::begin(
            &window.gtk_window().map_err(|e| e.to_string())?,
            paths,
            move || {
                let _ = page.with_webview(|view| let_go(&view.inner()));
                ended();
            },
        )
    }

    /// The system kept the release of the button for itself. Without one, the page
    /// takes the button as still pressed and loses the next click.
    fn let_go(page: &impl IsA<gtk::Widget>) {
        let (Some(window), Some(pointer)) = (
            page.window(),
            gdk::Display::default()
                .and_then(|d| d.default_seat())
                .and_then(|s| s.pointer()),
        ) else {
            return;
        };
        let mut event = gdk::Event::new(gdk::EventType::ButtonRelease);
        event.set_device(Some(&pointer));
        // SAFETY: an event made with this type is a `GdkEventButton`. It owns its
        // window, so it gets a reference of its own.
        unsafe {
            let raw: *mut gdk::ffi::GdkEvent = event.to_glib_none_mut().0;
            let button = raw.cast::<gdk::ffi::GdkEventButton>();
            (*button).window = window.to_glib_full();
            (*button).send_event = 1;
            (*button).x = -1.0;
            (*button).y = -1.0;
            (*button).state = gdk::ffi::GDK_BUTTON1_MASK;
            (*button).button = 1;
        }
        page.event(&event);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_what_other_file_managers_write() {
            let files = from_gnome("cut\nfile:///home/a/%D8%A7%20b.txt\nfile:///tmp/c%23d");
            assert!(files.cut);
            assert_eq!(
                files.paths,
                [PathBuf::from("/home/a/ا b.txt"), PathBuf::from("/tmp/c#d")]
            );
            assert!(!from_gnome("copy\nfile:///a").cut);
            assert!(from_gnome("some text\nmore").paths.is_empty());
            assert!(from_gnome("").paths.is_empty());
            assert_eq!(
                local("# note\r\nfile:///a\r\nhttps://example.org/x\r\n".lines()),
                [PathBuf::from("/a")]
            );
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::Files;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::mpsc::Sender;
    use tauri::WebviewWindow;

    /// These systems have no common mark for "cut", so it is remembered here.
    static CUT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub fn write(files: Files) -> Result<(), String> {
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        if files.paths.is_empty() {
            clipboard.clear().map_err(|e| e.to_string())?;
        } else {
            clipboard
                .set()
                .file_list(&files.paths)
                .map_err(|e| e.to_string())?;
        }
        *CUT.lock().unwrap() = if files.cut { files.paths } else { Vec::new() };
        Ok(())
    }

    pub fn read(done: Sender<Files>) {
        let paths = arboard::Clipboard::new()
            .and_then(|mut c| c.get().file_list())
            .unwrap_or_default();
        let cut = !paths.is_empty() && *CUT.lock().unwrap() == paths;
        let _ = done.send(Files { paths, cut });
    }

    pub use super::begin as drag;
}
