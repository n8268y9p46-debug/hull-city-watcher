use anyhow::{Context, Result};
use reqwest::Url;
use std::{ptr::null_mut, thread, time::Duration};
use tao::{
    dpi::LogicalSize,
    event_loop::{EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    platform::windows::{EventLoopBuilderExtWindows, IconExtWindows, WindowBuilderExtWindows},
    window::{Icon, Window, WindowBuilder},
};
use windows_sys::Win32::UI::{
    Shell::ShellExecuteW,
    WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, MB_ICONERROR, MB_OK, MSG,
        MessageBoxW, PostMessageW, RegisterWindowMessageW, SW_SHOWNORMAL,
    },
};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const TITLE: &str = "Hull City Watcher — 赫尔城新闻与比赛日助手";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn window_class(port: u16) -> String {
    format!("HullCityWatcherPanel-{port}")
}

fn activation_message() -> u32 {
    let name = wide("HullCityWatcher.ActivatePanel");
    unsafe { RegisterWindowMessageW(name.as_ptr()) }
}

pub fn activate_existing(port: u16) -> bool {
    let class = wide(&window_class(port));
    let message = activation_message();
    if message == 0 {
        return false;
    }

    // The first instance may have bound its HTTP listener before creating the window.
    for _ in 0..15 {
        unsafe {
            let window = FindWindowW(class.as_ptr(), std::ptr::null());
            if !window.is_null() {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                if pid != 0 {
                    AllowSetForegroundWindow(pid);
                }
                return PostMessageW(window, message, 0, 0) != 0;
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

pub fn install_activation_hook<T: Clone + 'static>(
    builder: &mut EventLoopBuilder<T>,
    event: T,
) -> impl FnOnce(EventLoopProxy<T>) + use<T> {
    let message = activation_message();
    let proxy = std::rc::Rc::new(std::cell::OnceCell::<EventLoopProxy<T>>::new());
    let hook_proxy = proxy.clone();
    builder.with_msg_hook(move |raw| {
        let msg = unsafe { &*raw.cast::<MSG>() };
        if message == 0 || msg.message != message {
            return false;
        }
        if let Some(proxy) = hook_proxy.get() {
            let _ = proxy.send_event(event.clone());
        }
        true
    });
    move |sender| {
        let _ = proxy.set(sender);
    }
}

pub fn show_error(message: &str) {
    let title = wide("Hull City Watcher");
    let message = wide(message);
    unsafe {
        MessageBoxW(
            null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
}

pub struct Panel {
    webview: Option<WebView>,
    window: Window,
    url: String,
}

impl Panel {
    pub fn new<T>(event_loop: &EventLoopWindowTarget<T>, port: u16) -> Result<Self> {
        let icon = Icon::from_resource(1, None).ok();
        let window = WindowBuilder::new()
            .with_title(TITLE)
            .with_window_classname(window_class(port))
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(LogicalSize::new(1360, 850))
            .with_min_inner_size(LogicalSize::new(600, 450))
            .with_visible(false)
            .build(event_loop)?;
        Ok(Self {
            webview: None,
            window,
            url: format!("http://127.0.0.1:{port}/"),
        })
    }

    pub fn show(&mut self) -> Result<()> {
        if self.webview.is_none() {
            let profile = std::env::var_os("LOCALAPPDATA")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("Hull City Watcher")
                .join("WebView2");
            let mut context = WebContext::new(Some(profile));
            let origin = Url::parse(&self.url)?.origin();
            let webview = WebViewBuilder::new_with_web_context(&mut context)
                .with_url(&self.url)
                .with_background_color((16, 18, 22, 255))
                .with_clipboard(true)
                .with_devtools(false)
                .with_navigation_handler(move |url| {
                    Url::parse(&url).is_ok_and(|url| url.origin() == origin)
                })
                .with_new_window_req_handler(|url, _| {
                    open_article(&url);
                    NewWindowResponse::Deny
                })
                .build(&self.window)
                .context("无法加载控制面板，请检查 Microsoft Edge WebView2 Runtime 是否可用")?;
            self.webview = Some(webview);
        }
        self.window.set_visible(true);
        if self.window.is_minimized() {
            self.window.set_minimized(false);
        }
        self.window.set_focus();
        Ok(())
    }

    pub fn window(&self) -> &Window {
        &self.window
    }
}

fn open_article(url: &str) {
    let Ok(url) = Url::parse(url) else { return };
    if matches!(url.scheme(), "http" | "https") {
        let verb = wide("open");
        let target = wide(url.as_str());
        unsafe {
            ShellExecuteW(
                null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}
