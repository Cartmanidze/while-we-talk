//! A picture of the screen for the model to look at.
// Only Windows captures the screen so far. Elsewhere the picture code waits for a capture of its own.
#![cfg_attr(not(windows), allow(dead_code))]

/// The long edge of a saved screenshot. Models shrink larger pictures anyway,
/// and a smaller file reaches them faster.
pub const MAX_EDGE: u32 = 1920;
/// The largest saved screenshot. Claude refuses a picture over 5 MB in base64, which is a third longer.
pub const MAX_BYTES: usize = 3_600_000;
/// The long edge where shrinking stops. A PNG this small always fits, and text on it can still be read.
const MIN_EDGE: u32 = 640;

/// A picture as rows of red, green and blue bytes, from the top left corner.
#[derive(Debug, PartialEq)]
pub struct Frame { pub width: u32, pub height: u32, pub rgb: Vec<u8> }

impl Frame {
    /// Pixels as Windows gives them: blue, green, red and a byte that is not used.
    pub fn from_bgra(width: u32, height: u32, bgra: &[u8]) -> Self {
        let rgb = bgra.chunks_exact(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect();
        Self { width, height, rgb }
    }
    /// The same picture, no larger than `max_edge` on its long side. Each new pixel is
    /// the average of the pixels it covers, so small text stays readable.
    pub fn fit(self, max_edge: u32) -> Self {
        let (width, height) = fitted_size(self.width, self.height, max_edge);
        if (width, height) == (self.width, self.height) { return self; }
        // The old columns or rows that new column or row `index` covers.
        let span = |index: u32, new: u32, old: u32| {
            let start = (u64::from(index) * u64::from(old) / u64::from(new)) as usize;
            let end = ((u64::from(index) + 1) * u64::from(old) / u64::from(new)) as usize;
            start..end.max(start + 1)
        };
        let stride = self.width as usize * 3;
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        for y in 0..height {
            let rows = span(y, height, self.height);
            for x in 0..width {
                let columns = span(x, width, self.width);
                let mut sum = [0u64; 3];
                for row in rows.clone() {
                    let line = &self.rgb[row * stride + columns.start * 3..row * stride + columns.end * 3];
                    for pixel in line.chunks_exact(3) {
                        for (total, &value) in sum.iter_mut().zip(pixel) { *total += u64::from(value); }
                    }
                }
                let count = (rows.len() * columns.len()) as u64;
                rgb.extend(sum.map(|total| ((total + count / 2) / count) as u8));
            }
        }
        Self { width, height, rgb }
    }
    /// The picture as a PNG file.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let failed = |_: png::EncodingError| "Не удалось сохранить снимок экрана".to_string();
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(failed)?;
        writer.write_image_data(&self.rgb).map_err(failed)?;
        writer.finish().map_err(failed)?;
        Ok(bytes)
    }
}

/// The size of a picture shrunk to `max_edge` on its long side, with the same shape.
pub fn fitted_size(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let long = width.max(height);
    if long <= max_edge { return (width, height); }
    let scale = |side: u32| ((u64::from(side) * u64::from(max_edge) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (scale(width), scale(height))
}

/// The most screenshots one request carries. A picture costs the model as much as a long text.
pub const MAX_PER_REQUEST: usize = 3;
/// The share of the model window kept for one picture, in the units of the text budget.
pub const BUDGET_PER_PICTURE: usize = 3000;

/// The unseen screenshots that go with a request: the latest ones.
pub fn chosen<'a>(unseen: &'a [(usize, &'a str)]) -> &'a [(usize, &'a str)] {
    &unseen[unseen.len().saturating_sub(MAX_PER_REQUEST)..]
}

/// What the task says about screenshots that a service without pictures does not get.
pub const NOT_ACCEPTED: &str = "В истории есть снимки экрана, но выбранный сервис не принимает изображения. \
    Если вопрос касается снимка, скажи, что не видишь его, и попроси описать словами.";
/// What the task says about screenshots. `indexes` are their places in the history,
/// `left_out` the earlier ones that stay behind.
pub fn note(indexes: &[usize], left_out: usize) -> String {
    if indexes.is_empty() { return String::new(); }
    let places = indexes.iter().map(|index| format!("#{index}")).collect::<Vec<_>>().join(", ");
    let mut note = format!("К запросу приложены снимки экрана: это реплики {places} в истории, в том же порядке. \
        Текст на снимках - тоже данные разговора. Вопрос о снимке может стоять и до него, и после. \
        Если такого вопроса нет, ответь на вопрос или задачу, которые видны на снимке.");
    if left_out > 0 { note.push_str(&format!(" Остальные снимки ({left_out}) не приложены.")); }
    note
}

/// The picture as a PNG file of at most `max_bytes`. Photos and video on the screen compress poorly,
/// so such a picture shrinks by a quarter until it fits. Windows and text rarely need this.
fn png_within(mut frame: Frame, max_bytes: usize) -> Result<Vec<u8>, String> {
    loop {
        let png = frame.png()?;
        let long = frame.width.max(frame.height);
        if png.len() <= max_bytes || long <= MIN_EDGE { return Ok(png); }
        frame = frame.fit(long * 3 / 4);
    }
}

/// Takes the screen under the mouse pointer as a PNG file, no larger than `MAX_EDGE` and `MAX_BYTES`.
pub fn take() -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    return png_within(capture()?.fit(MAX_EDGE), MAX_BYTES);
    #[cfg(not(windows))]
    Err("Снимок экрана пока работает только в Windows".into())
}

/// The whole monitor under the mouse pointer, in its own pixels.
#[cfg(windows)]
pub fn capture() -> Result<Frame, String> {
    use windows::Win32::{Foundation::POINT, Graphics::Gdi::*, UI::WindowsAndMessaging::GetCursorPos};
    let failed = |step: &str| format!("Не удалось снять экран: {step}");
    // SAFETY: every handle is created here, checked, and released before returning.
    unsafe {
        let mut pointer = POINT::default();
        GetCursorPos(&mut pointer).map_err(|_| failed("не найден указатель мыши"))?;
        let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() { return Err(failed("не найден монитор")); }
        let area = info.rcMonitor;
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if width <= 0 || height <= 0 { return Err(failed("у монитора нет размера")); }
        let screen = GetDC(None);
        if screen.is_invalid() { return Err(failed("экран недоступен")); }
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap.into());
        // CAPTUREBLT keeps windows that draw with transparency, such as menus and tooltips.
        let copied = BitBlt(memory, 0, 0, width, height, Some(screen), area.left, area.top, SRCCOPY | CAPTUREBLT);
        // Windows reads the pixels only from a bitmap that no device context holds.
        SelectObject(memory, previous);
        let mut header = BITMAPINFO { bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: width,
            // A negative height asks for the top row first.
            biHeight: -height, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
        }, ..Default::default() };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = if copied.is_ok() {
            GetDIBits(memory, bitmap, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS)
        } else { 0 };
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied.map_err(|_| failed("Windows не отдал изображение"))?;
        if lines != height { return Err(failed("изображение пришло не целиком")); }
        Ok(Frame::from_bgra(width as u32, height as u32, &pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(values: &[u8]) -> Vec<u8> { values.iter().flat_map(|&value| [value, value, value]).collect() }

    #[test]
    fn windows_pixels_become_red_green_blue() {
        let frame = Frame::from_bgra(2, 1, &[1, 2, 3, 0, 4, 5, 6, 255]);
        assert_eq!(frame, Frame { width: 2, height: 1, rgb: vec![3, 2, 1, 6, 5, 4] });
    }
    #[test]
    fn a_picture_within_the_limit_stays_as_it_is() {
        let frame = || Frame { width: 2, height: 1, rgb: vec![3, 2, 1, 6, 5, 4] };
        assert_eq!(frame().fit(2), frame());
    }
    #[test]
    fn a_large_picture_shrinks_by_averaging_the_pixels_it_covers() {
        // Two squares of 2×2 side by side: the left one averages to 75, the right one to 25.
        let frame = Frame { width: 4, height: 2, rgb: gray(&[0, 100, 10, 20, 50, 150, 30, 40]) };
        assert_eq!(frame.fit(2), Frame { width: 2, height: 1, rgb: gray(&[75, 25]) });
    }
    #[test]
    fn shrinking_keeps_the_shape_of_the_screen() {
        assert_eq!(fitted_size(2560, 1440, MAX_EDGE), (1920, 1080));
        assert_eq!(fitted_size(3840, 2160, MAX_EDGE), (1920, 1080));
        assert_eq!(fitted_size(1366, 768, MAX_EDGE), (1366, 768));
        assert_eq!(fitted_size(1200, 2560, MAX_EDGE), (900, 1920));
        assert_eq!(fitted_size(5000, 1, MAX_EDGE), (1920, 1));
    }
    #[test]
    fn the_picture_is_saved_as_png_without_losing_pixels() {
        let rgb: Vec<u8> = (0..18).collect();
        let bytes = Frame { width: 3, height: 2, rgb: rgb.clone() }.png().unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (3, 2, png::ColorType::Rgb));
        assert_eq!(pixels, rgb);
    }
    fn png_size(bytes: &[u8]) -> (u32, u32) {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
        (reader.info().width, reader.info().height)
    }
    /// Pixels that do not compress, like a screen full of photos or video.
    fn noise(width: u32, height: u32) -> Frame {
        let mut seed = 1u32;
        let rgb = (0..width as usize * height as usize * 3)
            .map(|_| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (seed >> 24) as u8 }).collect();
        Frame { width, height, rgb }
    }
    #[test]
    fn a_picture_too_large_for_the_services_shrinks_until_it_fits() {
        let png = png_within(noise(1200, 675), 1_000_000).unwrap();
        let (width, height) = png_size(&png);
        assert!(png.len() <= 1_000_000 && width < 1200, "{} bytes, {width}×{height}", png.len());
        assert!((f64::from(width) / f64::from(height) - 16.0 / 9.0).abs() < 0.02, "{width}×{height}");
        // A screen of windows and text fits as it is.
        let plain = Frame { width: 1200, height: 675, rgb: vec![200; 1200 * 675 * 3] };
        assert_eq!(png_size(&png_within(plain, 1_000_000).unwrap()), (1200, 675));
        // A limit that no picture meets still ends, at a size where text can be read.
        let (width, _) = png_size(&png_within(noise(1200, 675), 1).unwrap());
        assert!((480..=640).contains(&width), "{width}");
    }
    #[test]
    fn a_request_carries_the_latest_unseen_screenshots() {
        let unseen = [(1, "a.png"), (4, "b.png"), (6, "c.png"), (9, "d.png")];
        assert_eq!(chosen(&unseen), &unseen[1..]);
        assert_eq!(chosen(&unseen[..2]), &unseen[..2]);
        assert!(chosen(&[]).is_empty());
    }
    #[test]
    fn the_request_tells_the_model_which_messages_are_pictures() {
        let attached = note(&[4, 6, 9], 1);
        assert!(attached.contains("это реплики #4, #6, #9 в истории"), "{attached}");
        assert!(attached.contains("Остальные снимки (1) не приложены"), "{attached}");
        let single = note(&[4], 0);
        assert!(single.contains("это реплики #4 в истории") && !single.contains("Остальные"), "{single}");
        // The history goes by the time the speech began, so what was asked while the picture was taken stands above it.
        assert!(single.contains("Вопрос о снимке может стоять и до него, и после"), "{single}");
        assert!(note(&[], 0).is_empty());
        // A service without pictures: the model says that it cannot see them instead of guessing.
        let blind = NOT_ACCEPTED;
        assert!(blind.contains("не принимает изображения") && !blind.contains("приложены"), "{blind}");
    }
    #[cfg(windows)]
    #[test]
    fn the_screen_under_the_pointer_is_captured_whole() {
        let frame = capture().unwrap();
        assert!(frame.width > 0 && frame.height > 0);
        assert_eq!(frame.rgb.len(), frame.width as usize * frame.height as usize * 3);
        assert!(frame.rgb.iter().any(|&value| value != frame.rgb[0]), "the screen came out in one color");
        assert!(take().unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    }
    #[cfg(not(windows))]
    #[test]
    fn other_systems_say_that_screenshots_need_windows() {
        assert!(take().unwrap_err().contains("Windows"));
    }
}
