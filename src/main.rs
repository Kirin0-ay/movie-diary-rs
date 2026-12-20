#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod db;
mod io_port;
mod metadata;
mod models;
mod server;

use std::env;
use std::io::Cursor;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, WindowBuilder};
use wry::{WebContext, WebViewBuilder};

use crate::db::Database;
use crate::metadata::MetadataService;
use crate::server::{build_router, AppState};

#[derive(Debug)]
enum UserEvent {
    Ipc(String),
}

struct CliConfig {
    no_window: bool,
    port: u16,
    data_dir: Option<PathBuf>,
}

fn parse_cli() -> CliConfig {
    let mut cfg = CliConfig {
        no_window: false,
        port: 0,
        data_dir: None,
    };
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-window" | "--headless" => cfg.no_window = true,
            "--port" => {
                if let Some(val) = args.next() {
                    if let Ok(p) = val.parse::<u16>() {
                        cfg.port = p;
                    }
                }
            }
            "--data-dir" => {
                if let Some(val) = args.next() {
                    cfg.data_dir = Some(PathBuf::from(val));
                }
            }
            _ => {
                if let Some(val) = arg.strip_prefix("--port=") {
                    if let Ok(p) = val.parse::<u16>() {
                        cfg.port = p;
                    }
                } else if let Some(val) = arg.strip_prefix("--data-dir=") {
                    cfg.data_dir = Some(PathBuf::from(val));
                }
            }
        }
    }
    cfg
}

fn resolve_data_dir(override_dir: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = override_dir {
        return dir;
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join("data");
        }
    }
    env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("data")
}

fn discover_legacy_db(current_data_dir: &Path) -> Option<PathBuf> {
    let current_db = current_data_dir.join("medialog.db");
    let current_canonical = current_db.canonicalize().ok();

    let mut roots = Vec::new();
    if let Ok(exe) = env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            if let Some(d) = dir {
                roots.push(d.clone());
                dir = d.parent().map(Path::to_path_buf);
            }
        }
    }
    if let Ok(cwd) = env::current_dir() {
        let mut dir = Some(cwd);
        for _ in 0..4 {
            if let Some(d) = dir {
                roots.push(d.clone());
                dir = d.parent().map(Path::to_path_buf);
            }
        }
    }

    let relative_candidates = [
        PathBuf::from("data").join("medialog.db"),
        PathBuf::from("观影读记").join("data").join("medialog.db"),
        PathBuf::from("观影读记").join("medialog.db"),
    ];

    for root in roots {
        for rel in &relative_candidates {
            let candidate = root.join(rel);
            if candidate.is_file() {
                if let (Some(cur), Ok(cand)) = (&current_canonical, candidate.canonicalize()) {
                    if cur == &cand {
                        continue;
                    }
                }
                return Some(candidate);
            }
        }
    }
    None
}

fn open_data_folder(path: &Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

fn load_app_icon() -> Option<Icon> {
    const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
    let mut decoder = png::Decoder::new(Cursor::new(ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for chunk in bytes.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        _ => return None,
    };
    Icon::from_rgba(rgba, info.width, info.height).ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = parse_cli();
    let data_dir = resolve_data_dir(cfg.data_dir);
    std::fs::create_dir_all(&data_dir)?;

    let legacy_db = discover_legacy_db(&data_dir);
    let db = Arc::new(Database::new(data_dir.clone()));
    db.migrate_legacy_data(legacy_db.as_deref());
    db.init_db()?;

    let metadata = Arc::new(MetadataService::new(data_dir.clone()));

    let bind_addr = format!("127.0.0.1:{}", cfg.port);
    let std_listener = TcpListener::bind(&bind_addr)?;
    std_listener.set_nonblocking(true)?;
    let port = std_listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{port}/");

    let state = AppState {
        db,
        metadata,
        data_dir: data_dir.clone(),
    };
    let router = build_router(state);

    let server_handle = thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Failed to create Tokio runtime");
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(std_listener)
                .expect("Failed to convert TcpListener");
            let _ = axum::serve(listener, router).await;
        });
    });

    if cfg.no_window {
        println!("MediaLog RS listening on {url}");
        println!("Data directory: {}", data_dir.display());
        let _ = server_handle.join();
        return Ok(());
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let app_icon = load_app_icon();
    let mut window_builder = WindowBuilder::new()
        .with_title("观影读记 · MediaLog")
        .with_inner_size(LogicalSize::new(1280.0, 840.0))
        .with_min_inner_size(LogicalSize::new(900.0, 600.0))
        .with_decorations(false)
        .with_window_icon(app_icon.clone());
    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        window_builder = window_builder.with_taskbar_icon(app_icon);
    }
    let window = window_builder.build(&event_loop)?;

    let webview_dir = data_dir.join("webview");
    let _ = std::fs::create_dir_all(&webview_dir);
    let mut web_context = WebContext::new(Some(webview_dir));

    let _webview = WebViewBuilder::with_web_context(&mut web_context)
        .with_url(&url)
        .with_background_color((243, 238, 228, 255))
        .with_ipc_handler(move |req| {
            let body = req.body().to_string();
            let _ = proxy.send_event(UserEvent::Ipc(body));
        })
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Ipc(msg)) => match msg.trim() {
                "drag" => {
                    let _ = window.drag_window();
                }
                "minimize" => window.set_minimized(true),
                "maximize" => window.set_maximized(!window.is_maximized()),
                "close" => *control_flow = ControlFlow::Exit,
                "open-data-folder" => open_data_folder(&data_dir),
                _ => {}
            },
            _ => {}
        }
    });
}
