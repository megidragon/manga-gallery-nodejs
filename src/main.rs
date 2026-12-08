// Desktop app: no console window, the gallery runs in its own window.
#![windows_subsystem = "windows"]

mod server;

use std::net::TcpListener;
use std::path::PathBuf;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::platform::windows::IconExtWindows;
use tao::window::{Icon, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

const DEFAULT_PORT: u16 = 3000;

fn main() {
    // Same port as the original Node server (override with PORT). If it is
    // busy, fall back to any free port: the window does not care which one.
    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let listener = TcpListener::bind(("0.0.0.0", port))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .expect("could not bind a TCP port");
    let port = listener.local_addr().expect("local addr").port();
    let url = format!("http://localhost:{port}");

    std::thread::spawn(move || server::run(listener));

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
        .with_url(&url)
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
