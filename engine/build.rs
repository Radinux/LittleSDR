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

/// The engine's version, "majeure.ajouts.corrections": its generation (the crate's major: 1
/// the beta, 2 stable), then the features added to it and the fixes made,
/// counted from its commits at each build (LITTLESDR_ADDITIONS; "+" while changes are not yet
/// committed), and the commit it is built from (LITTLESDR_COMMIT). Each commit's kind: its
/// "Moteur: ajout|correction|entretien" trailer, else history.tsv (the commits before the
/// trailers), else its subject. Maintenance counts for neither. In the LittleSDR repo: the
/// engine's own history up to its import as engine/ (merge 1b5f7e5), then the commits touching
/// engine/ since; in a copy of the engine alone, all the commits there.
fn commit() {
    let dir = env!("CARGO_MANIFEST_DIR");
    println!("cargo:rerun-if-changed=history.tsv");
    println!("cargo:rerun-if-changed=VERSION");
    let git = |args: &[&str]| {
        std::process::Command::new("git").args(args).current_dir(dir).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    const IMPORT: &str = "1b5f7e5a17376f4ad0bad0bac0dc8e9b6f7a26df";
    let hash = git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_default().trim().to_string();
    // history.tsv by commit, and by subject: in the engine's own repository (split from
    // LittleSDR) the same commits have other hashes
    let mut known = std::collections::HashMap::<String, String>::new();
    for l in std::fs::read_to_string(format!("{dir}/history.tsv")).unwrap_or_default().lines().filter(|l| !l.starts_with('#')) {
        let mut f = l.splitn(3, '\t');
        if let (Some(h), Some(k), Some(subject)) = (f.next(), f.next(), f.next()) {
            known.insert(h.to_string(), k.to_string());
            known.insert(subject.to_lowercase(), k.to_string());
        }
    }
    let fmt = "--format=%h%x09%(trailers:key=Moteur,valueonly,separator=%x20)%x09%s";
    let logs: Vec<String> = if git(&["merge-base", "--is-ancestor", IMPORT, "HEAD"]).is_some() {
        [git(&["log", fmt, &format!("{IMPORT}..HEAD"), "--", "."]), git(&["log", fmt, &format!("{IMPORT}^2")])].into_iter().flatten().collect()
    } else {
        git(&["log", fmt, "HEAD"]).into_iter().collect()
    };
    let (mut adds, mut fixes, mut any) = (0u32, 0u32, false);
    for l in logs.iter().flat_map(|s| s.lines()) {
        let mut f = l.splitn(3, '\t');
        let (h, trailer, subject) = (f.next().unwrap_or(""), f.next().unwrap_or("").trim().to_lowercase(), f.next().unwrap_or("").to_lowercase());
        if h.is_empty() {
            continue;
        }
        any = true;
        let kind = if !trailer.is_empty() {
            trailer
        } else if let Some(k) = known.get(h).or_else(|| known.get(&subject)) {
            k.clone()
        } else if ["clippy", "readme", " doc"].iter().any(|w| subject.contains(w)) {
            "entretien".into()
        } else if ["correction", "corrige", "répar", "bug", "fix", "au lieu d", "plus de "].iter().any(|w| subject.contains(w)) {
            "correction".into()
        } else {
            "ajout".into()
        };
        match kind.as_str() {
            k if k.starts_with("correction") => fixes += 1,
            k if k.starts_with("entretien") => {}
            _ => adds += 1,
        }
    }
    let dirty = git(&["status", "--porcelain", "--untracked-files=no", "--", "."]).is_some_and(|s| !s.trim().is_empty());
    let major = env!("CARGO_PKG_VERSION_MAJOR");
    // A build without the history (a Flatpak, a source archive) is told its version
    println!("cargo:rerun-if-env-changed=LITTLESDR_VERSION");
    let given = std::env::var("LITTLESDR_VERSION").ok().filter(|v| !v.trim().is_empty());
    let counted = given.or_else(|| any.then(|| format!("{major}.{adds}.{fixes}")));
    // The engine's own repository: each update from LittleSDR bundles many changes in one
    // commit and writes the version counted there in VERSION
    let in_littlesdr = git(&["merge-base", "--is-ancestor", IMPORT, "HEAD"]).is_some();
    let written = std::fs::read_to_string(format!("{dir}/VERSION")).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let version = match (in_littlesdr, written, counted) {
        (false, Some(v), _) | (true, _, Some(v)) | (false, None, Some(v)) => format!("{v}{}", if dirty { "+" } else { "" }),
        _ => String::new(),
    };
    println!("cargo:rustc-env=LITTLESDR_COMMIT={hash}");
    println!("cargo:rustc-env=LITTLESDR_ADDITIONS={version}");
    if let Some(g) = git(&["rev-parse", "--git-dir"]) {
        let g = std::path::Path::new(dir).join(g.trim());
        println!("cargo:rerun-if-changed={}", g.join("HEAD").display());
        println!("cargo:rerun-if-changed={}", g.join("refs/heads").display());
        println!("cargo:rerun-if-changed={}", g.join("index").display());
    }
}
