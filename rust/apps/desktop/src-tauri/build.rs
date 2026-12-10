fn main() {
    // Vulkan 版: vulkan-1.dll（Vulkan のドライバーと一緒に入る）を、起動時ではなく初めて使うときに読む（遅延読み込み）。
    // ふつうに読むと、Vulkan のドライバーが無い PC では exe が起動しない（0xC0000135）。遅延読み込みなら、無い PC では
    // whisper.cpp（ggml）が Vulkan を登録するところで読み込みに失敗し、ggml の catch(...) がそれを受けて Vulkan を外し、
    // CPU で文字起こしする。whisper.cpp は /EH の指定なしでビルドされ、その既定では catch(...) が Windows の構造化例外
    // （遅延読み込みの失敗）も受ける（MSVC の /EH の説明）。
    if std::env::var_os("CARGO_FEATURE_VULKAN").is_some()
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    tauri_build::build();
}
