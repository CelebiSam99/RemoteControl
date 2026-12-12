fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").map(|v| v == "windows").unwrap_or(false) {
        // Manifest (DPI farkındalığı, yönetici izni istememe) ve sürüm bilgisi gömülür.
        // Kaynak derleyicisi yoksa derleme başarısız olmaz (manifest_optional).
        embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
}
