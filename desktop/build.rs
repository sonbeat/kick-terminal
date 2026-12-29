fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "KICK Terminal").set("FileDescription", "KICK Terminal").set("CompanyName", "KICK");
        res.compile().expect("embed icon");
    }
}
