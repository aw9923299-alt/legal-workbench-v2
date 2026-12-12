fn main() {
    println!("cargo:rerun-if-changed=src/native.m");
    println!("cargo:rerun-if-changed=src/document.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/native.m")
            .file("src/document.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-Wno-deprecated-declarations")
            .compile("lw_native");
        for n in [
            "Foundation",
            "Security",
            "AppKit",
            "UserNotifications",
            "PDFKit",
            "Vision",
            "CoreML",
            "QuartzCore",
            "CoreGraphics",
            "ImageIO",
            "LocalAuthentication",
        ] {
            println!("cargo:rustc-link-lib=framework={n}")
        }
    }
}
