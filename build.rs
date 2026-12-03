fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "Hull City Watcher");
        res.set("FileDescription", "赫尔城中文站 新闻与比赛日后台助手");
        res.set("CompanyName", "Hull City CN");
        if let Err(e) = res.compile() {
            panic!("Failed to compile Windows icon resource: {}", e);
        }
    }
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");
    println!("cargo:rerun-if-changed=assets/tray_32x32.rgba");
}
