//! What the window needs from Windows and WebView2.
use crate::Action;
use base64::Engine as _;
use neural::engine::Result;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use tao::event_loop::EventLoopProxy;
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    core::HSTRING,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW},
        WindowsAndMessaging::*,
    },
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
/// Removes only the title bar. Windows still draws the shadow and resizes the other borders.
pub fn hide_title(hwnd: isize) {
    let hwnd = hwnd as HWND;
    // The window lives as long as the process, so the subclass is never removed.
    unsafe {
        SetWindowSubclass(hwnd, Some(frame), 1, 0);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
unsafe extern "system" fn frame(
    hwnd: HWND,
    msg: u32,
    wide: WPARAM,
    long: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg != WM_NCCALCSIZE || wide == 0 {
        return unsafe { DefSubclassProc(hwnd, msg, wide, long) };
    }
    unsafe {
        let params = long as *mut NCCALCSIZE_PARAMS;
        let top = (*params).rgrc[0].top;
        let result = DefSubclassProc(hwnd, msg, wide, long);
        // A maximized window extends past the screen by the size of its border.
        let border = if IsZoomed(hwnd) != 0 {
            let dpi = GetDpiForWindow(hwnd);
            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        } else {
            0
        };
        (*params).rgrc[0].top = top + border;
        result
    }
}
pub fn focus_existing() -> bool {
    let title = wide("Neural");
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd.is_null() {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
    true
}
pub fn open_link(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let (verb, url) = (wide("open"), wide(url));
    let none = std::ptr::null();
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            none,
            none,
            SW_SHOWNORMAL,
        );
    }
}
/// Windows shows notifications only for a registered application id.
pub fn notify(title: &str, body: &str) -> Result<()> {
    const ID: &str = "dev.neural.native";
    let mut register = neural::cli::command("reg")?;
    register.args([
        "add",
        &format!(r"HKCU\Software\Classes\AppUserModelId\{ID}"),
    ]);
    register.args(["/v", "DisplayName", "/d", "Neural", "/f"]);
    register.output()?;
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(
        "<toast><visual><binding template='ToastGeneric'><text/><text/></binding></visual></toast>",
    ))?;
    let nodes = xml.GetElementsByTagName(&HSTRING::from("text"))?;
    for (i, text) in [title, body].into_iter().enumerate() {
        nodes.Item(i as u32)?.SetInnerText(&HSTRING::from(text))?;
    }
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(ID))?.Show(&toast)?;
    Ok(())
}

/// Call a browser command of WebView2 on the window's thread.
fn devtools(
    view: &ICoreWebView2,
    method: &str,
    params: Value,
    done: impl FnOnce(Value) + 'static,
) -> bool {
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, reply| {
        done(serde_json::from_str(&reply).unwrap_or_default());
        Ok(())
    }));
    let (method, params) = (HSTRING::from(method), HSTRING::from(params.to_string()));
    unsafe { view.CallDevToolsProtocolMethod(&method, &params, &handler) }.is_ok()
}
/// The Edit menu acts on the focused field, including images on the clipboard.
pub fn edit(view: &ICoreWebView2, command: &str) {
    if ["undo", "redo", "cut", "copy", "paste", "selectAll"].contains(&command) {
        let params = json!({"type":"rawKeyDown","commands":[command]});
        devtools(view, "Input.dispatchKeyEvent", params, |_| {});
    }
}
/// Smoke test: run a script, save the page as PNG and quit.
pub fn capture(view: ICoreWebView2, script: String, file: PathBuf, events: EventLoopProxy<Action>) {
    let wait = std::env::var("NEURAL_SMOKE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2500);
    let promise = |script: &str, ms: u64| json!({"awaitPromise":true,"expression":format!("(async()=>{{await new Promise(r=>setTimeout(r,800));{script};await new Promise(r=>setTimeout(r,{ms}))}})()")});
    let next = view.clone();
    std::thread::spawn({
        let events = events.clone();
        move || {
            std::thread::sleep(Duration::from_secs(60));
            let _ = events.send_event(Action::Failed);
        }
    });
    devtools(
        &view,
        "Runtime.evaluate",
        promise(&script, wait),
        move |reply| {
            if !reply["exceptionDetails"].is_null() {
                println!("SMOKE_JS {}", reply["exceptionDetails"]);
            }
            devtools(
                &next,
                "Page.captureScreenshot",
                json!({"format":"png"}),
                move |image| {
                    let data = image["data"].as_str().unwrap_or("");
                    let png = base64::prelude::BASE64_STANDARD.decode(data);
                    let saved = png.is_ok_and(|png| std::fs::write(&file, png).is_ok());
                    println!("SMOKE_{}", if saved { "OK" } else { "FAILED" });
                    let _ = events.send_event(if saved { Action::Quit } else { Action::Failed });
                },
            );
        },
    );
}
