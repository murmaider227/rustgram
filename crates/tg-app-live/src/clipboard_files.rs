//! Files and pictures in the system's clipboard.

use std::path::PathBuf;

use image::{ImageFormat, RgbaImage};

/// Files copied in a file manager, else a picture as PNG. Blocks: the program that owns the clipboard
/// is asked for it.
#[must_use]
pub fn read() -> (Vec<PathBuf>, Option<Vec<u8>>) {
    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            tracing::warn!(%error, "Clipboard not available");
            return (Vec::new(), None);
        }
    };
    let files = clipboard.get().file_list().unwrap_or_default();
    if !files.is_empty() {
        return (files, None);
    }
    let picture = clipboard.get_image().ok().and_then(|image| {
        let (width, height) = (
            u32::try_from(image.width).ok()?,
            u32::try_from(image.height).ok()?,
        );
        png(width, height, image.bytes.into_owned())
    });
    (files, picture)
}

fn png(width: u32, height: u32, rgba: Vec<u8>) -> Option<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    RgbaImage::from_raw(width, height, rgba)?
        .write_to(&mut png, ImageFormat::Png)
        .ok()?;
    Some(png.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes the clipboard of the desktop it runs on, so it runs only when it is asked for:
    /// `xvfb-run -a cargo test -p tg-app-live clipboard_files -- --ignored`.
    #[test]
    #[ignore = "uses the clipboard of the desktop"]
    fn files_come_before_a_picture_and_a_picture_is_a_png() {
        let mut owner = arboard::Clipboard::new().expect("clipboard");
        owner
            .set_image(arboard::ImageData {
                width: 2,
                height: 1,
                bytes: vec![255, 0, 0, 255, 0, 0, 255, 255].into(),
            })
            .expect("picture");
        let (files, picture) = read();
        assert!(files.is_empty());
        let picture = image::load_from_memory(&picture.expect("a picture")).expect("png");
        assert_eq!(
            picture.to_rgba8().into_raw(),
            [255, 0, 0, 255, 0, 0, 255, 255]
        );

        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("with space.txt");
        std::fs::write(&path, b"a").expect("file");
        owner.set().file_list(&[&path]).expect("files");
        assert_eq!(read(), (vec![path], None));

        owner.set_text("only text").expect("text");
        assert_eq!(read(), (Vec::new(), None));
    }
}
