use crate::desktop::{Panel, install_activation_hook, show_error};
use crate::scheduler::AppState;
use crate::storage::reports_dir;
use anyhow::Result;
use std::sync::Arc;
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
};
use tokio::runtime::Handle;
use tracing::{error, info};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

/// Load the embedded 32x32 Hull City CN emblem RGBA bytes for the Windows system tray icon.
fn build_hull_icon() -> Icon {
    const TRAY_RGBA: &[u8] = include_bytes!("../assets/tray_32x32.rgba");
    Icon::from_rgba(TRAY_RGBA.to_vec(), 32, 32).expect("failed to build tray icon")
}

#[derive(Clone)]
enum DesktopEvent {
    OpenPanel,
    Menu(MenuEvent),
}

pub fn run_tray_loop(
    state: Arc<AppState>,
    rt_handle: Handle,
    port: u16,
    open_on_start: bool,
) -> Result<()> {
    let mut builder = EventLoopBuilder::with_user_event();
    let set_activation_proxy = install_activation_hook(&mut builder, DesktopEvent::OpenPanel);
    let event_loop = builder.build();
    let proxy = event_loop.create_proxy();
    set_activation_proxy(proxy.clone());
    let mut panel = Panel::new(&event_loop, port)?;

    let menu = Menu::new();
    let item_open = MenuItem::new("打开控制面板", true, None);
    let item_daily = MenuItem::new("立即抓取今日新闻", true, None);
    let item_pre = MenuItem::new("立即抓取赛前信息", true, None);
    let item_post = MenuItem::new("立即抓取最近赛后", true, None);
    let item_dir = MenuItem::new("打开本地报告文件夹", true, None);
    let item_quit = MenuItem::new("退出 Hull City Watcher", true, None);

    let _ = menu.append(&item_open);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_daily);
    let _ = menu.append(&item_pre);
    let _ = menu.append(&item_post);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&item_dir);
    let _ = menu.append(&item_quit);

    let id_open = item_open.id().clone();
    let id_daily = item_daily.id().clone();
    let id_pre = item_pre.id().clone();
    let id_post = item_post.id().clone();
    let id_dir = item_dir.id().clone();
    let id_quit = item_quit.id().clone();

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = menu_proxy.send_event(DesktopEvent::Menu(event));
    }));
    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = tray_proxy.send_event(DesktopEvent::OpenPanel);
        }
    }));

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Hull City Watcher — 赫尔城新闻与比赛日后台助手")
        .with_icon(build_hull_icon())
        .build()?;
    info!("系统托盘已就绪");

    if open_on_start {
        let _ = proxy.send_event(DesktopEvent::OpenPanel);
    }

    event_loop.run(move |event, _, control_flow| {
        let _keep_tray_alive = &tray_icon;
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(DesktopEvent::OpenPanel) => open_panel(&mut panel),
            Event::UserEvent(DesktopEvent::Menu(event)) => {
                if event.id == id_open {
                    open_panel(&mut panel);
                } else if event.id == id_daily {
                    let st = state.clone();
                    rt_handle.spawn(async move {
                        let _ = st.run_daily_news_manual().await;
                    });
                } else if event.id == id_pre {
                    let st = state.clone();
                    rt_handle.spawn(async move {
                        let sc = match st.schedule_cache.read().await.clone() {
                            Some(s) => Some(s),
                            None => st.refresh_schedule().await.ok(),
                        };
                        if let Some(m) = sc.and_then(|s| s.upcoming.into_iter().next()) {
                            let _ = st.run_prematch_manual(&m).await;
                        }
                    });
                } else if event.id == id_post {
                    let st = state.clone();
                    rt_handle.spawn(async move {
                        let sc = match st.schedule_cache.read().await.clone() {
                            Some(s) => Some(s),
                            None => st.refresh_schedule().await.ok(),
                        };
                        if let Some(m) = sc.and_then(|s| s.recent.into_iter().find(|x| x.completed))
                        {
                            let _ = st.run_postmatch_manual(&m).await;
                        }
                    });
                } else if event.id == id_dir {
                    let dir = reports_dir(&state.base_dir);
                    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                } else if event.id == id_quit {
                    info!("用户从托盘退出程序");
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } if window_id == panel.window().id() => panel.window().set_visible(false),
            _ => {}
        }
    });
}

fn open_panel(panel: &mut Panel) {
    if let Err(e) = panel.show() {
        error!("打开控制面板失败: {e:#}");
        show_error(&format!("{e:#}"));
    }
}
