//! Embeds the project icon in the Windows executables.
fn main() {
    println!("cargo:rerun-if-changed=../build/icon.png");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let icon = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon.ico");
    image::open("../build/icon.png")
        .unwrap()
        .thumbnail(256, 256)
        .save(&icon)
        .unwrap();
    winresource::WindowsResource::new()
        .set_icon(icon.to_str().unwrap())
        .compile()
        .unwrap();
}
