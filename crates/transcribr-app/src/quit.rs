//! Quitting on macOS. ⌘Q, Quit in the Dock and a script's `quit` end the
//! app without closing its window, so nothing gets to ask about unsaved
//! work. macOS asks the app's delegate first, if it has an answer; Tauri's
//! has none, so this gives it one.

use std::sync::OnceLock;

use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use tauri::AppHandle;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// `NSApplicationTerminateReply`.
const CANCEL: usize = 0;
const NOW: usize = 1;

type ShouldTerminate = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize;

extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    match APP.get() {
        Some(app) if crate::ask_first(app) => CANCEL,
        _ => NOW,
    }
}

/// Has the app refuse to quit while there is unsaved work, and ask about
/// it. To be called on the main thread, once the app has started.
pub fn install(app: &AppHandle) {
    if APP.set(app.clone()).is_err() {
        return;
    }
    // SAFETY: on the main thread, with the types AppKit documents for
    // these methods; `applicationShouldTerminate:` takes an object and
    // returns an unsigned integer ("Q@:@"), as `ShouldTerminate` does.
    unsafe {
        let ns_app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let delegate: Option<Retained<AnyObject>> = msg_send![&*ns_app, delegate];
        let Some(delegate) = delegate else { return };
        let class = std::ptr::from_ref(delegate.class()).cast_mut();
        let method = std::mem::transmute::<ShouldTerminate, Imp>(should_terminate);
        // Leaves the method alone should Tauri come to have its own.
        let _ = class_addMethod(
            class,
            sel!(applicationShouldTerminate:),
            method,
            c"Q@:@".as_ptr(),
        );
        // Set again, so that AppKit sees what it now answers to.
        let _: () = msg_send![&*ns_app, setDelegate: &*delegate];
    }
}
