//! A thin frame in the profile's color around each Claude window, so that windows which look the
//! same can be told apart at a glance.

use std::collections::HashMap;

use crate::config::Config;
use crate::win;

/// Windows framed so far, and the color each one wears.
#[derive(Default)]
pub struct Frames {
    worn: HashMap<isize, String>,
}

impl Frames {
    /// Frames new windows, follows changed colors and takes the frames off once they are turned off.
    pub fn follow(&mut self, config: &Config) {
        if !config.color_frames {
            self.take_off();
            return;
        }
        let owners: Vec<(u32, &str)> = config
            .profiles
            .iter()
            .filter_map(|p| Some((win::pid_for_data_dir(&p.data_path())?, p.color.as_str())))
            .collect();
        let windows = win::app_windows();
        self.worn.retain(|hwnd, _| windows.iter().any(|w| w.hwnd == *hwnd));
        for window in windows {
            let Some((_, color)) = owners.iter().find(|(pid, _)| *pid == window.pid) else { continue };
            if self.worn.get(&window.hwnd).is_none_or(|worn| worn != color) {
                win::paint_frame(window.hwnd, rgb(color));
                self.worn.insert(window.hwnd, (*color).to_owned());
            }
        }
    }

    fn take_off(&mut self) {
        for (hwnd, _) in self.worn.drain() {
            win::paint_frame(hwnd, None);
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        self.take_off();
    }
}

/// Reads `#rrggbb`.
fn rgb(color: &str) -> Option<[u8; 3]> {
    let digits = color.strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii())?;
    let part = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_code_gives_its_three_parts() {
        assert_eq!(rgb("#12a594"), Some([0x12, 0xa5, 0x94]));
        for bad in ["", "#12a59", "12a594", "#12a59z", "#ёжик"] {
            assert_eq!(rgb(bad), None, "{bad}");
        }
    }
}
