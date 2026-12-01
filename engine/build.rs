// AAC decoders. FAAD2 (DAB+): the system's on the desktop, the static build of
// scripts/build-android-aac.sh on Android. libxaac (xHE-AAC, DRM): third_party/libxaac/build
// (build-<target> on Android) or LIBXAAC_DIR. Without one, the engine still builds and that
// audio stays silent.
fn main() {
    shaders();
    commit();
    println!("cargo:rerun-if-changed=csrc/xaac_shim.c");
    println!("cargo:rerun-if-env-changed=LIBXAAC_DIR");
    println!("cargo:rerun-if-env-changed=FAAD2_DIR");
    println!("cargo:rerun-if-changed=third_party/faad2");
    println!("cargo:rerun-if-changed=third_party/libxaac/build");
    println!("cargo::rustc-check-cfg=cfg(xaac)");
    println!("cargo::rustc-check-cfg=cfg(faad)");
    let target = std::env::var("TARGET").unwrap_or_default();
    let android = target.contains("android");
    let manifest = env!("CARGO_MANIFEST_DIR");
    // FAAD2: the system's on the desktop; on Android a build for the target, if present
    if !android {
        println!("cargo:rustc-cfg=faad");
    } else if let Ok(d) = std::env::var("FAAD2_DIR").map(|d| format!("{d}/{target}")).or_else(|_| Ok::<_, ()>(format!("{manifest}/third_party/faad2/{target}"))) {
        if std::path::Path::new(&format!("{d}/libfaad.a")).exists() {
            println!("cargo:rustc-link-search=native={d}");
            println!("cargo:rustc-link-lib=static=faad");
            println!("cargo:rustc-cfg=faad");
        } else {
            println!("cargo:warning=FAAD2 not built for {target}: DAB+ audio disabled");
        }
    }
    // librtlsdr for Android: the app's prebuilt one (kit/jniLibs/<abi>)
    if android {
        let abi = if target.starts_with("aarch64") { "arm64-v8a" } else { "x86_64" };
        let d = std::env::var("RTLSDR_LIB_DIR").unwrap_or_else(|_| format!("{manifest}/../kit/jniLibs/{abi}"));
        println!("cargo:rustc-link-search=native={d}");
    }
    let dir = std::env::var("LIBXAAC_DIR").unwrap_or_else(|_| format!("{manifest}/third_party/libxaac"));
    let lib = if android { format!("{dir}/build-{target}/libxaacdec.a") } else { format!("{dir}/build/libxaacdec.a") };
    if !std::path::Path::new(&lib).exists() {
        println!("cargo:warning=libxaac not found ({lib}): DRM xHE-AAC audio disabled");
        return;
    }
    cc::Build::new().file("csrc/xaac_shim.c").include(format!("{dir}/common")).include(format!("{dir}/decoder")).warnings(false).compile("xaac_shim");
    println!("cargo:rustc-link-search=native={}", std::path::Path::new(&lib).parent().unwrap().display());
    println!("cargo:rustc-link-lib=static=xaacdec");
    println!("cargo:rustc-link-lib=m");
    println!("cargo:rustc-cfg=xaac");
}

/// Android: the renderer's GLSL shaders to SPIR-V with the NDK's glslc
fn shaders() {
    if !std::env::var("TARGET").unwrap_or_default().contains("android") {
        return;
    }
    println!("cargo:rerun-if-changed=shaders");
    let ndk = std::env::var("ANDROID_NDK_HOME").or_else(|_| std::env::var("ANDROID_NDK_ROOT")).or_else(|_| std::env::var("CARGO_NDK_ANDROID_NDK")).expect("ANDROID_NDK_HOME");
    let glslc = format!("{ndk}/shader-tools/linux-x86_64/glslc");
    let out = std::env::var("OUT_DIR").unwrap();
    for sh in ["waterfall.vert", "waterfall.frag", "spectrum.vert", "spectrum.frag"] {
        let st = std::process::Command::new(&glslc)
            .args(["-O", "--target-env=vulkan1.0", "-o", &format!("{out}/{}.spv", sh.replace('.', "_")), &format!("shaders/{sh}")])
            .status()
            .expect("glslc");
        assert!(st.success(), "glslc {sh}");
    }
}

/// The engine's version: the number of additions made to it (its commits), counted from git at
/// each build (LITTLESDR_ADDITIONS, "+" while changes are not yet committed), and the commit it
/// is built from (LITTLESDR_COMMIT). In the LittleSDR repo: the 43 commits of its own history
/// up to its import as engine/ (merge 1b5f7e5), then those touching engine/ since. Elsewhere
/// (a copy of it alone): all the commits there.
fn commit() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let git = |args: &[&str]| {
        std::process::Command::new("git").args(args).current_dir(dir).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    const IMPORT: &str = "1b5f7e5a17376f4ad0bad0bac0dc8e9b6f7a26df";
    const BEFORE_IMPORT: u32 = 43;
    let hash = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_default();
    let count = |range: &str| git(&["rev-list", "--count", range, "--", "."]).and_then(|n| n.parse::<u32>().ok());
    let additions = if git(&["merge-base", "--is-ancestor", IMPORT, "HEAD"]).is_some() {
        count(&format!("{IMPORT}..HEAD")).map(|n| n + BEFORE_IMPORT)
    } else {
        count("HEAD")
    };
    let dirty = git(&["status", "--porcelain", "--", "."]).is_some_and(|s| !s.is_empty());
    let version = additions.map(|n| format!("{n}{}", if dirty { "+" } else { "" })).unwrap_or_default();
    println!("cargo:rustc-env=LITTLESDR_COMMIT={hash}");
    println!("cargo:rustc-env=LITTLESDR_ADDITIONS={version}");
    if let Some(g) = git(&["rev-parse", "--git-dir"]) {
        let g = std::path::Path::new(dir).join(g);
        println!("cargo:rerun-if-changed={}", g.join("HEAD").display());
        println!("cargo:rerun-if-changed={}", g.join("refs/heads").display());
        println!("cargo:rerun-if-changed={}", g.join("index").display());
    }
}
