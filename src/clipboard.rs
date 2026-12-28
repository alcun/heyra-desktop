//! What was on the clipboard before a paste, so it can be put back: files, formatted
//! text, plain text or a picture. The first that's there, in the order people would miss it.

use std::path::PathBuf;

use arboard::{Clipboard, Get, ImageData, Set};

/// Linux has two clipboards, the copied one and the selected one; elsewhere there's one.
#[cfg(target_os = "linux")]
pub type Which = arboard::LinuxClipboardKind;
#[cfg(not(target_os = "linux"))]
pub type Which = ();

pub enum Kept {
    Files(Vec<PathBuf>),
    Formatted { html: String, text: Option<String> },
    Text(String),
    Picture(ImageData<'static>),
}

#[cfg(target_os = "linux")]
fn get(clipboard: &mut Clipboard, which: Which) -> Get<'_> {
    use arboard::GetExtLinux;
    clipboard.get().clipboard(which)
}

#[cfg(not(target_os = "linux"))]
fn get(clipboard: &mut Clipboard, _: Which) -> Get<'_> {
    clipboard.get()
}

/// Kept out of clipboard history where the system has one: it's there already.
#[cfg(target_os = "linux")]
fn set(clipboard: &mut Clipboard, which: Which) -> Set<'_> {
    use arboard::SetExtLinux;
    clipboard.set().clipboard(which).exclude_from_history()
}

#[cfg(windows)]
fn set(clipboard: &mut Clipboard, _: Which) -> Set<'_> {
    use arboard::SetExtWindows;
    clipboard.set().exclude_from_monitoring()
}

#[cfg(target_os = "macos")]
fn set(clipboard: &mut Clipboard, _: Which) -> Set<'_> {
    clipboard.set()
}

/// Take a copy of what's there now.
pub fn keep(clipboard: &mut Clipboard, which: Which) -> Option<Kept> {
    if let Some(files) = get(clipboard, which).file_list().ok().filter(|f| !f.is_empty()) {
        return Some(Kept::Files(files));
    }
    let text = get(clipboard, which).text().ok().filter(|t| !t.is_empty());
    // A picture copied in a browser comes with HTML too, but no text: keep the picture.
    if text.is_none() {
        if let Ok(picture) = get(clipboard, which).image() {
            return Some(Kept::Picture(picture));
        }
    }
    match get(clipboard, which).html().ok().filter(|h| !h.is_empty()) {
        Some(html) => Some(Kept::Formatted { html, text }),
        None => text.map(Kept::Text),
    }
}

/// Put it back.
pub fn put_back(clipboard: &mut Clipboard, which: Which, kept: Option<Kept>) {
    let set = set(clipboard, which);
    let done = match kept {
        None => return,
        Some(Kept::Files(files)) => set.file_list(&files),
        Some(Kept::Formatted { html, text }) => set.html(html, text),
        Some(Kept::Text(text)) => set.text(text),
        Some(Kept::Picture(picture)) => set.image(picture),
    };
    if let Err(e) = done {
        crate::store::log(&format!("couldn't put the clipboard back: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    const WHICH: Which = arboard::LinuxClipboardKind::Clipboard;
    #[cfg(not(target_os = "linux"))]
    const WHICH: Which = ();

    /// Uses the real clipboard, so only when asked: cargo test -- --ignored
    #[test]
    #[ignore]
    fn puts_back_every_kind() {
        let mut c = Clipboard::new().expect("a clipboard");
        let before = keep(&mut c, WHICH);
        // What a paste does: keep, replace with the take, put back.
        let paste = |c: &mut Clipboard| {
            let kept = keep(c, WHICH);
            c.set_text("a take").unwrap();
            put_back(c, WHICH, kept);
        };

        c.set_text("plain").unwrap();
        paste(&mut c);
        assert_eq!(c.get_text().unwrap(), "plain");

        c.set_html("<b>bold</b>", Some("bold")).unwrap();
        paste(&mut c);
        assert!(c.get().html().unwrap().contains("<b>bold</b>"));
        assert_eq!(c.get_text().unwrap(), "bold");

        let pixels = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        c.set_image(ImageData { width: 2, height: 2, bytes: pixels.to_vec().into() }).unwrap();
        paste(&mut c);
        let picture = c.get_image().unwrap();
        assert_eq!((picture.width, picture.height), (2, 2));
        assert_eq!(&picture.bytes[..], &pixels[..]);

        let file = std::env::temp_dir().join("heyra-clipboard-test.txt");
        std::fs::write(&file, "x").unwrap();
        c.set().file_list(&[&file]).unwrap();
        paste(&mut c);
        let files = c.get().file_list().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name(), file.file_name());
        let _ = std::fs::remove_file(&file);

        put_back(&mut c, WHICH, before);
    }
}
