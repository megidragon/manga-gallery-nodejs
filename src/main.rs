// Desktop app: no console window, the gallery runs in its own window.
#![windows_subsystem = "windows"]

mod backend;
mod config;

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::platform::windows::IconExtWindows;
use tao::window::{Icon, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

fn main() {
    let state: backend::Shared = Arc::new(RwLock::new(config::Config::load()));

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Manga Gallery")
        .with_inner_size(LogicalSize::new(1280.0, 860.0))
        .with_window_icon(Icon::from_resource(1, None).ok())
        .build(&event_loop)
        .expect("could not create window");

    // Keep WebView2 data out of the exe's folder.
    let data_dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("manga-gallery");
    load_webview2_loader(&data_dir);
    let mut context = WebContext::new(Some(data_dir));
    let _webview = WebViewBuilder::new_with_web_context(&mut context)
        // The UI is served through the private `app://` protocol, handled
        // in-process: no port is opened, so no network access is needed.
        .with_asynchronous_custom_protocol("app".into(), move |_id, request, responder| {
            let state = state.clone();
            // File reads can be slow (big folders, network drives): keep them
            // off the UI thread.
            std::thread::spawn(move || responder.respond(backend::handle(&state, &request)));
        })
        .with_url("app://localhost/")
        .build(&window)
        .expect("could not create webview (is the WebView2 runtime installed?)");

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *control_flow = ControlFlow::Exit;
        }
    });
}

/// WebView2Loader.dll is embedded in the executable (and delay-loaded, see
/// build.rs). Extract it to the data folder and load it by full path so the
/// delayed import resolves to it; this keeps the app a single .exe.
#[cfg(target_env = "gnu")]
fn load_webview2_loader(data_dir: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;

    const LOADER: &[u8] = include_bytes!("../assets/WebView2Loader.dll");

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    }

    let path = data_dir.join("WebView2Loader.dll");
    if std::fs::read(&path).map_or(true, |existing| existing != LOADER) {
        std::fs::create_dir_all(data_dir).expect("could not create data folder");
        std::fs::write(&path, LOADER).expect("could not extract WebView2Loader.dll");
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    assert!(!handle.is_null(), "could not load WebView2Loader.dll");
}

#[cfg(not(target_env = "gnu"))]
fn load_webview2_loader(_data_dir: &std::path::Path) {}
