//! The answer in a window of its own, above all programs.

use crate::window_appearance;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::Manager;

pub const LABEL: &str = "answer";
/// Sizes are in logical pixels.
pub const SMALLEST: (u32, u32) = (260, 150);
const FIRST: (u32, u32) = (400, 460);
/// The colour of the page, so that the window is not white before the page has loaded.
const BACKGROUND: tauri::window::Color = tauri::window::Color(32, 53, 51, 255);

/// Where the window stands: its corner in pixels of the screens and its size in logical pixels, so that on a screen of another
/// scale it keeps its look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place { pub x: i32, pub y: i32, pub width: u32, pub height: u32 }

/// A screen without its taskbar, in its own pixels.
#[derive(Clone, Copy, Debug)]
pub struct Screen { pub x: i32, pub y: i32, pub width: u32, pub height: u32, pub scale: f64 }

/// How much of the bar at the top has to be on a screen: the window is moved by it.
const BAR: (u32, u32) = (80, 32);
/// The gap at the right and at the bottom of the first place. There the window covers neither the button that starts a talk nor
/// the buttons a program for calls keeps along its lower edge.
const GAP: (u32, u32) = (24, 72);

impl Screen {
    fn logical(&self, pixels: u32) -> u32 { (f64::from(pixels) / self.scale) as u32 }
    fn pixels(&self, logical: u32) -> i64 { (f64::from(logical) * self.scale).round() as i64 }
    /// The bar of the window is within reach on this screen.
    fn reaches(&self, place: &Place) -> bool {
        let (left, top) = (i64::from(place.x), i64::from(place.y));
        let (right, bottom) = (i64::from(self.x) + i64::from(self.width), i64::from(self.y) + i64::from(self.height));
        let seen = (left + self.pixels(place.width)).min(right) - left.max(self.x.into());
        // Around a window there is an invisible edge of a few pixels.
        seen >= self.pixels(BAR.0) && top >= i64::from(self.y) - 8 && top + self.pixels(BAR.1) <= bottom
    }
}

/// The saved place while the window can be reached there, otherwise the first place on the screen `main`, where the app is.
pub fn place_on(saved: Option<Place>, screens: &[Screen], main: usize) -> Place {
    let saved = saved.map(|place| Place { width: place.width.max(SMALLEST.0), height: place.height.max(SMALLEST.1), ..place });
    if let Some(place) = saved {
        if let Some(screen) = screens.iter().find(|screen| screen.reaches(&place)) {
            return Place { width: place.width.min(screen.logical(screen.width)), height: place.height.min(screen.logical(screen.height)), ..place };
        }
    }
    let wanted = saved.unwrap_or(Place { x: 0, y: 0, width: FIRST.0, height: FIRST.1 });
    let Some(screen) = screens.get(main).or(screens.first()) else { return wanted; };
    let width = wanted.width.min(screen.logical(screen.width).saturating_sub(2 * GAP.0));
    let height = wanted.height.min(screen.logical(screen.height).saturating_sub(GAP.0 + GAP.1));
    let x = i64::from(screen.x) + i64::from(screen.width) - screen.pixels(width + GAP.0);
    let y = i64::from(screen.y) + i64::from(screen.height) - screen.pixels(height + GAP.1);
    Place { x: x as i32, y: y as i32, width, height }
}

/// Opens the window, or says why Windows did not let it look as it should: then there is no window. `look` tells in the last
/// moment whether to hide it from capture and its opacity, or why it should not appear any more.
pub async fn open(app: &tauri::AppHandle, saved: Option<Place>, look: impl FnOnce() -> Result<(bool, u8), String> + Send + 'static) -> Result<(), String> {
    let logical = |size: (u32, u32)| (f64::from(size.0), f64::from(size.1));
    let window = tauri::WebviewWindowBuilder::new(app, LABEL, tauri::WebviewUrl::App("answer.html".into()))
        .title("While We Talk - ответ").background_color(BACKGROUND)
        .visible(false).focused(false).always_on_top(true).skip_taskbar(true)
        .decorations(false).maximizable(false).minimizable(false)
        .min_inner_size(logical(SMALLEST).0, logical(SMALLEST).1).inner_size(logical(FIRST).0, logical(FIRST).1)
        .build().map_err(|error| format!("Не удалось открыть окно ответа: {error}"))?;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let hidden = window.clone();
    let shown = match window.run_on_main_thread(move || {
        let _ = sender.send(look().and_then(|(hide, opacity)| {
            put_in_place(&hidden, saved).map_err(|error| format!("Не удалось поставить окно ответа на место: {error}"))?;
            window_appearance::show_in_background(&hidden, hide, opacity)
        }));
    }) {
        Ok(()) => receiver.await.unwrap_or_else(|_| Err("Окно закрывается".into())),
        Err(error) => Err(error.to_string()),
    };
    if shown.is_err() { close(app).await; }
    shown
}

/// Closes the window and waits until it is gone: only then can the next one be opened.
pub async fn close(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else { return; };
    let _ = window.destroy();
    for _ in 0..200 {
        if app.get_webview_window(LABEL).is_none() { return; }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn put_in_place(window: &tauri::WebviewWindow, saved: Option<Place>) -> tauri::Result<()> {
    let monitors = window.available_monitors()?;
    let screens: Vec<Screen> = monitors.iter().map(|monitor| {
        let area = monitor.work_area();
        Screen { x: area.position.x, y: area.position.y, width: area.size.width, height: area.size.height, scale: monitor.scale_factor() }
    }).collect();
    let of_app = window.get_webview_window("main").and_then(|main| main.current_monitor().ok().flatten());
    let main = of_app.and_then(|of_app| monitors.iter().position(|monitor| monitor.position() == of_app.position())).unwrap_or(0);
    let place = place_on(saved, &screens, main);
    // First the screen, then the size: it is counted by the scale of the screen the window is on.
    window.set_position(tauri::PhysicalPosition::new(place.x, place.y))?;
    #[cfg(windows)]
    {
        // Windows counts the smallest size together with the invisible edge around the window.
        let (outer, inner, scale) = (window.outer_size()?, window.inner_size()?, window.scale_factor()?);
        let smallest = |logical: u32, outer: u32, inner: u32| f64::from(logical) + f64::from(outer.saturating_sub(inner)) / scale;
        window.set_min_size(Some(tauri::LogicalSize::new(
            smallest(SMALLEST.0, outer.width, inner.width), smallest(SMALLEST.1, outer.height, inner.height))))?;
    }
    window.set_size(tauri::LogicalSize::new(place.width, place.height))
}

/// Where the person sees the window now. None: it is not on the screen, and Windows keeps such a window anywhere.
pub fn place_of(window: &tauri::Window) -> Option<Place> {
    if !window.is_visible().ok()? || window.is_minimized().ok()? { return None; }
    let (corner, scale) = (window.outer_position().ok()?, window.scale_factor().ok()?);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    Some(Place { x: corner.x, y: corner.y, width: size.width.round() as u32, height: size.height.round() as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A laptop at 125% with its taskbar, and a second monitor at 100% to the left of it.
    const LAPTOP: Screen = Screen { x: 0, y: 0, width: 1920, height: 1140, scale: 1.25 };
    const LEFT: Screen = Screen { x: -2560, y: -200, width: 2560, height: 1400, scale: 1.0 };
    fn saved(x: i32, y: i32) -> Option<Place> { Some(Place { x, y, width: 500, height: 300 }) }

    #[test]
    fn the_window_first_appears_in_the_lower_right_corner_of_the_screen_of_the_app() {
        // 400 x 460 at 125% takes 500 x 575; 24 and 72 of the edges take 30 and 90.
        assert_eq!(place_on(None, &[LAPTOP], 0), Place { x: 1390, y: 475, width: 400, height: 460 });
        assert_eq!(place_on(None, &[LAPTOP, LEFT], 1), Place { x: -424, y: 668, width: 400, height: 460 });
    }
    #[test]
    fn a_small_screen_gets_a_smaller_window() {
        let small = Screen { x: 0, y: 0, width: 420, height: 400, scale: 1.0 };
        assert_eq!(place_on(None, &[small], 0), Place { x: 24, y: 24, width: 372, height: 304 });
    }
    #[test]
    fn the_window_comes_back_to_the_place_it_was_left_in() {
        for (x, y) in [(0, 0), (700, 1000), (-300, 40), (1800, 500), (-8, -1), (-2000, -200), (-2700, 900)] {
            assert_eq!(place_on(saved(x, y), &[LAPTOP, LEFT], 0), saved(x, y).unwrap(), "{x} {y}");
        }
    }
    #[test]
    fn a_window_that_nobody_could_reach_goes_to_its_first_place() {
        // The left monitor is gone; the bar is above the screen, below it, past the right and the left edge.
        for (x, y) in [(-2000, 0), (700, -60), (700, 1130), (1900, 500), (-600, 500)] {
            // 500 x 300 at 125% takes 625 x 375, and the edges take 30 and 90.
            assert_eq!(place_on(saved(x, y), &[LAPTOP], 0), Place { x: 1920 - 625 - 30, y: 1140 - 375 - 90, width: 500, height: 300 }, "{x} {y}");
        }
    }
    #[test]
    fn a_size_nobody_could_use_is_corrected() {
        let place = |width, height| {
            let place = place_on(Some(Place { x: 100, y: 100, width, height }), &[LAPTOP], 0);
            (place.x, place.y, place.width, place.height)
        };
        assert_eq!(place(0, 20), (100, 100, 260, 150));
        // The whole laptop is 1536 x 912 logical pixels.
        assert_eq!(place(4000, 3000), (100, 100, 1536, 912));
    }
    #[test]
    fn without_a_word_about_the_screens_the_window_still_opens() {
        assert_eq!(place_on(saved(700, 500), &[], 0), saved(700, 500).unwrap());
        assert_eq!(place_on(None, &[], 0), Place { x: 0, y: 0, width: 400, height: 460 });
    }
    #[test]
    fn numbers_from_a_damaged_file_do_no_harm() {
        let damaged = Place { x: i32::MAX, y: i32::MIN, width: u32::MAX, height: u32::MAX };
        let place = place_on(Some(damaged), &[LAPTOP], 0);
        assert!(place.x >= 0 && place.y >= 0 && place.width <= 1536 && place.height <= 912, "{place:?}");
    }
}
