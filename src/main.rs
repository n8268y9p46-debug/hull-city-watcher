#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod bridge;
mod config;
mod desktop;
mod fetcher;
mod notify;
mod obfuscate;
mod ocr;
mod scheduler;
mod storage;
mod tray;
mod web;

use config::app_data_dir;
use scheduler::{AppState, spawn_scheduler};
use std::net::SocketAddr;
use tracing::{error, info};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "hull_city_watcher=info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    let headless = args.iter().any(|a| a == "--headless");
    let open_panel = !headless && args.iter().any(|a| a == "--open");

    let base_dir = app_data_dir();
    let state = AppState::new(base_dir);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("初始化 Tokio 运行时失败");

    let port = rt.block_on(async { state.config.read().await.port });

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = match rt.block_on(tokio::net::TcpListener::bind(addr)) {
        Ok(listener) => listener,
        Err(e) => {
            if open_panel
                && e.kind() == std::io::ErrorKind::AddrInUse
                && desktop::activate_existing(port)
            {
                return;
            }
            let message = format!("无法启动本地服务（{}）\n{}", addr, e);
            error!("{message}");
            if open_panel {
                desktop::show_error(&message);
            }
            return;
        }
    };

    let router = web::build_router(state.clone());
    let scheduler_state = state.clone();
    rt.spawn(async move {
        spawn_scheduler(scheduler_state);
        info!("Hull City Watcher 本地服务启动于 http://{}", addr);
        if let Err(e) = axum::serve(listener, router).await {
            error!("HTTP 服务异常: {}", e);
        }
    });

    if headless {
        info!("以无托盘 --headless 模式运行，按 Ctrl+C 退出");
        rt.block_on(async {
            let _ = tokio::signal::ctrl_c().await;
        });
    } else {
        if let Err(e) = tray::run_tray_loop(state, rt.handle().clone(), port, open_panel) {
            let message = format!("无法启动桌面窗口与托盘\n{e:#}");
            error!("{message}");
            desktop::show_error(&message);
        }
    }
}
