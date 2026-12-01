//! Browser-only glue that eframe doesn't cover.

/// Enters or leaves the browser's full screen (the whole page). Browsers
/// only allow entering right after a click or key press, which is when the
/// app calls this.
pub fn request_browser_full_screen(on: bool) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    if on {
        if let Some(root) = document.document_element() {
            let _ = root.request_fullscreen();
        }
    } else if document.fullscreen_element().is_some() {
        document.exit_fullscreen();
    }
}

/// Whether the page is in the browser's full screen (Esc leaves it without
/// telling the app).
pub fn browser_full_screen() -> bool {
    web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| d.fullscreen_element().is_some())
}
