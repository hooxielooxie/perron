//! Notifications on macOS and Linux, through the small tools both systems bring for it.

use std::path::Path;

use crate::win;

/// Shows a notification. Failing to is not worth telling anyone.
pub fn show(title: &str, text: &str) {
    let args = if cfg!(target_os = "macos") {
        // The texts are arguments, not a part of the script, so nothing in them is run.
        let script = "display notification (item 2 of argv) with title (item 1 of argv)";
        vec!["-e", "on run argv", "-e", script, "-e", "end run", "--", title, text]
    } else {
        vec!["--app-name=Perron", "--icon=perron", "--", title, text]
    };
    let program = if cfg!(target_os = "macos") { "/usr/bin/osascript" } else { "notify-send" };
    let args: Vec<_> = args.into_iter().map(Into::into).collect();
    let _ = win::spawn_detached(Path::new(program), &args, None);
}
