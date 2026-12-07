fn main() {
    // minimumSystemVersion is 13.0, but Core Audio process taps (AudioHardwareCreateProcessTap)
    // exist only from 14.2. Weak-link CoreAudio so the app launches on 13.x; minutae-audio
    // only calls tap APIs after checking the OS version (ScreenCaptureKit is used before 14.4).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,CoreAudio");
        // whisper.cpp's Metal code uses `@available`. With a deployment target of 13.0 that
        // calls `___isPlatformVersionAtLeast` from clang's runtime, which rustc doesn't link.
        let out = std::process::Command::new("xcrun")
            .args(["clang", "--print-resource-dir"])
            .output()
            .expect("run xcrun clang");
        let dir = String::from_utf8(out.stdout).expect("clang resource dir is UTF-8");
        println!(
            "cargo:rustc-link-arg={}/lib/darwin/libclang_rt.osx.a",
            dir.trim()
        );
    }
    tauri_build::build()
}
