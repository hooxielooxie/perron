//! Notifications of the system, for what is worth knowing while Perron is out of sight.

use std::sync::Mutex;
use std::{fs, thread};

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;

use crate::config::perron_dir;
use crate::desktop::OnlyOne;
use crate::setup;

/// The name Windows knows Perron's notifications by.
pub const APP_ID: &str = "Perron";

/// Shows a notification; clicking it shows Perron. Failing to is not worth telling anyone.
pub fn show(title: &str, text: &str) {
    #[cfg(debug_assertions)]
    if let Some(script) = std::env::var_os("PERRON_SCRIPT") {
        return write_down(script.as_ref(), title, text);
    }
    let xml = toast(title, text);
    // Windows' service may take its time.
    thread::spawn(move || register().map_err(windows::core::Error::from).and_then(|()| pop_up(&xml)));
}

/// A scripted run bothers nobody: what it would show goes to its log.
#[cfg(debug_assertions)]
fn write_down(script: &std::path::Path, title: &str, text: &str) {
    if let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(script.with_extension("log")) {
        let _ = std::io::Write::write_all(&mut log, format!("notification: {title} | {text}\n").as_bytes());
    }
}

/// Gives the notifications Perron's name and icon.
fn register() -> std::io::Result<()> {
    let icon = perron_dir().join("perron.png");
    if !icon.exists() {
        fs::write(&icon, include_bytes!("../assets/perron.png"))?;
    }
    let (key, _) = setup::hkcu().create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))?;
    key.set_value("DisplayName", &"Perron")?;
    key.set_value("IconUri", &icon.as_os_str())
}

fn pop_up(xml: &str) -> windows::core::Result<()> {
    /// Windows reports a click only to a notification that is still held. The last few are enough:
    /// nobody goes back to older ones.
    static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());

    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.Activated(&TypedEventHandler::new(|_, _| {
        // Asks for the window as a second start of Perron does.
        OnlyOne::claim(true);
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)?;
    let mut shown = SHOWN.lock().expect("no panics while held");
    if shown.len() == 8 {
        shown.remove(0);
    }
    shown.push(toast);
    Ok(())
}

fn toast(title: &str, text: &str) -> String {
    let safe = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let text = if text.is_empty() { String::new() } else { format!("<text>{}</text>", safe(text)) };
    let title = safe(title);
    format!(r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text>{text}</binding></visual></toast>"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_can_hold_any_character() {
        assert!(toast("R&D <1>", "").contains("<text>R&amp;D &lt;1&gt;</text></binding>"));
        assert!(toast("a", "b").contains("<text>a</text><text>b</text>"));
        let read = XmlDocument::new().and_then(|document| document.LoadXml(&HSTRING::from(toast("“R&D” <1>", "«б»"))));
        assert!(read.is_ok());
    }
}
