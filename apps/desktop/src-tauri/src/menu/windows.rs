//! Copy and Paste of the menu on Windows. The webview is Tauri's and is reached through its handle alone, so this is
//! here and not in `kyra-os`, which knows no Tauri.

use tauri::{AppHandle, Manager, Runtime};
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows_core::HSTRING;

/// As on Linux. WebView2 has no call for an edit, but its DevTools protocol takes one with a key, so no key is
/// pressed and nothing reaches the terminal as Ctrl+C would.
pub(super) fn edit<R: Runtime>(app: &AppHandle<R>, command: &'static str) {
    let method = HSTRING::from("Input.dispatchKeyEvent");
    // A key event that is no key: only the editing command it carries does something.
    let parameters = serde_json::json!({ "type": "keyDown", "commands": [command] }).to_string();
    let parameters = HSTRING::from(parameters);
    for window in app.webview_windows().values() {
        let (method, parameters) = (method.clone(), parameters.clone());
        let done = window.with_webview(move |webview| {
            // What WebView2 answers later, such as that it refused the command.
            let handler =
                CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |answered, _| {
                    if let Err(error) = answered {
                        eprintln!("kyra: cannot {command}: {error}");
                    }
                    Ok(())
                }));
            // SAFETY: a call on the webview's own thread, where `with_webview` runs this, with two strings that live
            // through it.
            let asked = unsafe {
                webview.controller().CoreWebView2().and_then(|webview| {
                    webview.CallDevToolsProtocolMethod(&method, &parameters, &handler)
                })
            };
            if let Err(error) = asked {
                eprintln!("kyra: cannot {command}: {error}");
            }
        });
        if let Err(error) = done {
            eprintln!("kyra: cannot {command}: {error}");
        }
    }
}
