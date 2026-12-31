//! Windows pop-ups. They work with the window minimised.

/// Show a pop-up. `urgent` ones stay on screen longer.
#[cfg(windows)]
pub fn show(title: &str, text: &str, urgent: bool) -> Result<(), String> {
    use tauri_winrt_notification::{Duration, Toast};
    // Windows only shows pop-ups from an app it knows. PowerShell is always
    // known, so this needs no installer; its name appears on the pop-up.
    Toast::new(Toast::POWERSHELL_APP_ID)
        .title(title)
        .text1(text)
        .duration(if urgent { Duration::Long } else { Duration::Short })
        .show()
        .map_err(|e| format!("Windows didn't show the pop-up: {e}"))
}

#[cfg(not(windows))]
pub fn show(title: &str, text: &str, _urgent: bool) -> Result<(), String> {
    println!("[pop-up] {title}: {text}");
    Ok(())
}
