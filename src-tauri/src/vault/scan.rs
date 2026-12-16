//! Reading a setup QR out of a picture of one.
//!
//! Issuers show a QR code and most of them show nothing else — no secret to
//! type, no link to copy. On a phone you point a camera at it; on a computer
//! the equivalent is a screenshot, and until now that screenshot was a dead
//! end. This turns it back into an `otpauth://` link, which the importer
//! already knows what to do with.
//!
//! **Every QR in the picture, not the first.** A screenshot of an issuer's
//! setup page can have the account's QR and a store badge on it, and a page
//! of printed backup codes can have several. Each decoded square becomes one
//! line, which is exactly the file-of-links form [`super::import::read`]
//! already reads — so a picture with two accounts in it imports two accounts,
//! and a picture with a QR that is not an `otpauth://` link at all is
//! rejected downstream by the parser rather than by a special case here.
//!
//! A Google Authenticator export QR works the same way and needs nothing
//! extra: it decodes to an `otpauth-migration://` link, and the importer
//! takes the whole batch out of it.
//!
//! Nothing here logs what it decoded. A decoded QR is a secret.

use std::path::Path;

use super::VaultResult;

/// Extensions treated as pictures rather than as text.
///
/// Matched on the name rather than sniffed, because this decides which of two
/// readers to hand a file to and the wrong guess is a confusing error either
/// way. A `.txt` holding PNG bytes is not a case worth carrying code for.
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// Whether this path should be read as a picture.
pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .is_some_and(|extension| PICTURES.contains(&extension.as_str()))
}

/// Every QR code in one greyscale picture.
///
/// The decode itself, with no opinion about where the pixels came from — a
/// file somebody saved or a capture of their screen both end up here.
fn codes_in(picture: &image::GrayImage) -> Vec<String> {
    /*
      Handed over pixel by pixel rather than through `rqrr`'s `image` feature.

      That feature exists to implement one trait for `image::ImageBuffer`, and
      turning it on ties the two crates' versions together — `rqrr` would
      bring its own `image`, and a mismatch would be a type error in a
      dependency rather than in code anybody here can fix. The closure costs a
      bounds check per pixel, once, when somebody scans.
    */
    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        picture.get_pixel(x as u32, y as u32).0[0]
    });

    let mut found = Vec::new();
    for grid in prepared.detect_grids() {
        // A grid that will not decode is a damaged or partly covered square,
        // which is ordinary in a screenshot with something overlapping it.
        // The others in the same picture are still worth having.
        if let Ok((_, text)) = grid.decode() {
            let text = text.trim().to_string();
            if !text.is_empty() && !found.contains(&text) {
                found.push(text);
            }
        }
    }
    found
}

/// Every QR code in the picture, one per line.
pub fn read(path: &Path) -> VaultResult<String> {
    let picture = image::open(path)
        .map_err(|_| "That picture could not be opened. PNG, JPEG and WebP are what this reads.".to_string())?
        .to_luma8();

    let found = codes_in(&picture);
    if found.is_empty() {
        return Err("No QR code was found in that picture. A tighter crop, or a larger screenshot, usually does it.".into());
    }
    Ok(found.join("\n"))
}

/// Every QR code inside one rectangle of the desktop, one per line.
///
/// The rectangle is in **physical** pixels, which is what a capture is in.
/// Converting from the logical coordinates a window reports is the caller's
/// job, because only the caller knows which window and therefore which scale
/// factor applies — getting that wrong on a Retina display scans a quarter of
/// what the person framed, which looks exactly like a QR that will not read.
pub fn region(x: i32, y: i32, width: u32, height: u32) -> VaultResult<String> {
    if width < 16 || height < 16 {
        return Err("That area is too small to hold a QR code.".into());
    }

    let monitors = xcap::Monitor::all()
        .map_err(|_| "This computer's screens could not be read.".to_string())?;

    // The screen the rectangle's middle sits on. A viewfinder straddling two
    // monitors is read from the one holding most of it, which is the one the
    // person is looking at.
    let (middle_x, middle_y) = (x + width as i32 / 2, y + height as i32 / 2);
    let monitor = monitors
        .into_iter()
        .find(|monitor| {
            let (Ok(mx), Ok(my), Ok(mw), Ok(mh)) = (
                monitor.x(),
                monitor.y(),
                monitor.width(),
                monitor.height(),
            ) else {
                return false;
            };
            middle_x >= mx
                && middle_y >= my
                && middle_x < mx + mw as i32
                && middle_y < my + mh as i32
        })
        .ok_or("That area is not on any screen.")?;

    let origin = (
        monitor.x().unwrap_or(0),
        monitor.y().unwrap_or(0),
    );
    let picture = monitor
        .capture_image()
        .map_err(|_| "That screen could not be read. On macOS, Figylo needs permission to record the screen.".to_string())?;

    // Clamped to the capture rather than trusted: a window can be dragged
    // partly off a screen, and cropping past the edge would panic.
    let left = (x - origin.0).max(0) as u32;
    let top = (y - origin.1).max(0) as u32;
    if left >= picture.width() || top >= picture.height() {
        return Err("That area is off the edge of the screen.".into());
    }
    let crop_w = width.min(picture.width() - left);
    let crop_h = height.min(picture.height() - top);

    let cropped = image::imageops::crop_imm(&picture, left, top, crop_w, crop_h).to_image();
    let found = codes_in(&image::DynamicImage::ImageRgba8(cropped).to_luma8());

    if found.is_empty() {
        return Err("No QR code in the frame. Move it over the code, or make it bigger.".into());
    }
    Ok(found.join("\n"))
}

/// Every QR code on every screen, one per line.
///
/// # What this does to a desktop
///
/// It photographs all of it. A screen capture catches whatever is in front of
/// somebody — their mail, their messages, a colleague's shared window — and
/// although nothing here keeps the picture past the function call, that is a
/// promise in code rather than a property of the thing. So the capture
/// happens on a button press and never on a timer, the pixels are turned to
/// greyscale, scanned and dropped, and **only decoded QR text is returned**.
/// A screen with no QR on it produces an error message and nothing else.
///
/// # Threads
///
/// Safe to call from a worker, and it has to be: it sleeps and then does real
/// work. `Monitor::all`, the geometry accessors and `capture_image` all go
/// through CoreGraphics, which does not care which thread it is on.
///
/// `Monitor::friendly_name` is the exception and is never called here. It
/// reaches for `NSScreen` behind a `MainThreadMarker::new_unchecked()` — a
/// promise to the compiler that nothing checks — so off the main thread it
/// does not return an error, it traps and takes the app with it.
///
/// # Why every monitor
///
/// The setup page is as likely to be on the second screen as the first, and
/// asking somebody which monitor their browser is on is asking them to answer
/// a question the computer can.
///
/// macOS will ask for Screen Recording the first time, and until it is
/// granted the capture comes back empty rather than failing — which is why
/// the message names that as the likely reason.
pub fn screen() -> VaultResult<String> {
    let monitors = xcap::Monitor::all()
        .map_err(|_| "This computer's screens could not be read.".to_string())?;

    if monitors.is_empty() {
        return Err("No screen was found to scan.".into());
    }

    let mut found: Vec<String> = Vec::new();
    for monitor in monitors {
        let Ok(picture) = monitor.capture_image() else {
            // One screen refusing is not the others failing — a locked or
            // asleep display is ordinary on a laptop with a dock.
            continue;
        };

        for text in codes_in(&image::DynamicImage::ImageRgba8(picture).to_luma8()) {
            if !found.contains(&text) {
                found.push(text);
            }
        }
    }

    if found.is_empty() {
        return Err(
            "No QR code was found on screen. Make sure it is visible and not covered by this window — and on macOS, that Figylo is allowed to record the screen in System Settings → Privacy & Security."
                .into(),
        );
    }
    Ok(found.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Writes a QR of `text` to a temporary PNG, so the decoder is tested
    /// against a real picture rather than against a fixture nobody can
    /// regenerate. `qrcode` is already a dependency, for the export side.
    fn picture(name: &str, texts: &[&str]) -> PathBuf {
        use image::{GrayImage, Luma};

        // Each code rendered into its own band of one tall image, which is
        // also how a screenshot with two QRs on it arrives.
        let squares: Vec<GrayImage> = texts
            .iter()
            .map(|text| {
                qrcode::QrCode::new(text.as_bytes())
                    .unwrap()
                    .render::<Luma<u8>>()
                    .module_dimensions(6, 6)
                    .quiet_zone(true)
                    .build()
            })
            .collect();

        let width = squares.iter().map(|one| one.width()).max().unwrap();
        let height: u32 = squares.iter().map(|one| one.height()).sum::<u32>() + 48;
        let mut canvas = GrayImage::from_pixel(width + 48, height + 48, Luma([255]));

        let mut top = 24;
        for square in &squares {
            for (x, y, pixel) in square.enumerate_pixels() {
                canvas.put_pixel(x + 24, y + top, *pixel);
            }
            top += square.height();
        }

        let path = std::env::temp_dir().join(format!("figyauth-scan-{name}.png"));
        canvas.save(&path).unwrap();
        path
    }

    const LINK: &str =
        "otpauth://totp/Acme:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=Acme";

    #[test]
    fn a_screenshot_of_a_setup_qr_reads() {
        let path = picture("one", &[LINK]);
        assert_eq!(read(&path).unwrap(), LINK);
        let _ = std::fs::remove_file(path);
    }

    /// The whole reason this returns lines rather than one string: the
    /// importer already reads a file of links, so a picture with two codes on
    /// it is two accounts without a second code path.
    #[test]
    fn two_codes_in_one_picture_come_back_as_two_lines() {
        let second = "otpauth://totp/Acme:aws@acme.test?secret=KRSXG5CTMVRXEZLU&issuer=Acme";
        let path = picture("two", &[LINK, second]);

        let text = read(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2, "got: {text}");
        assert!(lines.contains(&LINK));
        assert!(lines.contains(&second));

        let _ = std::fs::remove_file(path);
    }

    /// What this is for, end to end: a picture goes in, accounts come out of
    /// the importer that already exists.
    #[test]
    fn what_it_decodes_is_what_the_importer_reads() {
        let path = picture("import", &[LINK]);
        let found = crate::vault::import::read(&read(&path).unwrap()).unwrap();

        assert_eq!(found.entries.len(), 1);
        assert_eq!(found.entries[0].issuer, "Acme");
        assert_eq!(found.entries[0].secret, "JBSWY3DPEHPK3PXP");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_picture_with_no_qr_in_it_says_so_without_quoting_anything() {
        let path = std::env::temp_dir().join("figyauth-scan-blank.png");
        image::GrayImage::from_pixel(200, 200, image::Luma([255u8]))
            .save(&path)
            .unwrap();

        let message = match read(&path) {
            Err(message) => message,
            Ok(text) => panic!("expected nothing to be found, got {text:?}"),
        };
        assert!(message.contains("No QR code was found"), "{message}");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_file_that_is_not_a_picture_says_so() {
        let path = std::env::temp_dir().join("figyauth-scan-notapicture.png");
        std::fs::write(&path, b"this is not a PNG").unwrap();

        let message = match read(&path) {
            Err(message) => message,
            Ok(text) => panic!("expected a refusal, got {text:?}"),
        };
        assert!(message.contains("could not be opened"), "{message}");

        let _ = std::fs::remove_file(path);
    }

    /// The decode is shared between the file reader and the screen scanner,
    /// so this is the piece that has to hold for both.
    #[test]
    fn the_decoder_finds_every_code_in_a_buffer() {
        use image::GenericImageView;

        let path = picture("buffer", &[LINK]);
        let opened = image::open(&path).unwrap();
        assert!(opened.dimensions().0 > 0);

        let found = codes_in(&opened.to_luma8());
        assert_eq!(found, vec![LINK.to_string()]);

        let _ = std::fs::remove_file(path);
    }

    /// The size floor, which is the one branch of `region` that can be
    /// reached without a desktop to photograph.
    #[test]
    fn a_frame_too_small_to_hold_a_code_says_so_before_capturing() {
        let message = region(0, 0, 8, 8).unwrap_err();
        assert!(message.contains("too small"), "{message}");

        let message = region(0, 0, 400, 4).unwrap_err();
        assert!(message.contains("too small"), "{message}");
    }

    /// A frame nowhere near a screen must be a sentence, not a panic from
    /// cropping past the edge of a capture.
    #[test]
    fn a_frame_off_every_screen_is_a_message_rather_than_a_crash() {
        if let Err(message) = region(-900_000, -900_000, 300, 300) {
            assert!(
                message.contains("not on any screen")
                    || message.contains("could not be read")
                    || message.contains("off the edge"),
                "{message}"
            );
        }
    }

    #[test]
    fn the_decoder_finds_nothing_in_a_blank_buffer() {
        let blank = image::GrayImage::from_pixel(120, 120, image::Luma([255u8]));
        assert!(codes_in(&blank).is_empty());
    }

    /// A screen with no QR on it must come back as a message, never as an
    /// empty success that the importer would then refuse in its own words.
    #[test]
    fn an_empty_scan_names_the_permission_people_actually_hit() {
        // Headless CI has no monitors and a developer's screen has no QR on
        // it; both land here, and both should say the same useful thing.
        if let Err(message) = screen() {
            assert!(
                message.contains("No QR code was found on screen")
                    || message.contains("could not be read")
                    || message.contains("No screen was found"),
                "{message}"
            );
        }
    }

    #[test]
    fn only_picture_extensions_go_to_the_decoder() {
        for name in ["a.png", "a.PNG", "a.jpg", "a.jpeg", "a.webp", "a.Jpeg"] {
            assert!(is_picture(Path::new(name)), "{name}");
        }
        for name in ["a.json", "a.txt", "a", "a.png.txt", "a.gif", "a.pdf"] {
            assert!(!is_picture(Path::new(name)), "{name}");
        }
    }
}
