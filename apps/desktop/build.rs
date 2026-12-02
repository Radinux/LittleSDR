// The app's version (the one the Android app carries, LittleSDR's own) for "À propos"
fn main() {
    let gradle = concat!(env!("CARGO_MANIFEST_DIR"), "/../android/app/build.gradle.kts");
    println!("cargo:rerun-if-changed={gradle}");
    let v = std::fs::read_to_string(gradle)
        .ok()
        .and_then(|t| t.lines().find(|l| l.trim_start().starts_with("versionName")).and_then(|l| l.split('"').nth(1)).map(String::from))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=LITTLESDR_APP_VERSION={v}");
}
