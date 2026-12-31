//! Gives the finished .exe its icon. Without Microsoft's resource tool the
//! build still works, just with a plain icon.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico").set("ProductName", "xTool Explorer").set("FileDescription", "xTool Explorer");
        if let Err(e) = res.compile() {
            println!("cargo:warning=No icon added: {e}");
        }
    }
}
