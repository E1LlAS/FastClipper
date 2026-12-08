fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico");
        r.set("ProductName", "FastClipper");
        r.set("FileDescription", "FastClipper");
        let _ = r.compile();
    }
}
