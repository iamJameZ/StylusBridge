//! Gives the program its icon and its details in Windows' properties.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico").set("ProductName", "Excalidraw RS").set("FileDescription", "Excalidraw RS");
    if let Err(e) = r.compile() {
        println!("cargo::warning=no icon for the program: {e}");
    }
}
