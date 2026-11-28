fn main() {
    // The native feed and its chat pane can render in the same Windows UI callback.
    // MSVC otherwise reserves only 1 MiB for the executable's main thread.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=nexmind-desktop=/STACK:8388608");
    }
}
