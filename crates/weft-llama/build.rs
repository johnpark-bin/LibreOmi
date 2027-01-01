use std::env;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    let macos_exports = manifest_dir.join("exports_macos.txt");
    let unix_exports = manifest_dir.join("exports.map");
    println!("cargo:rerun-if-changed={}", macos_exports.display());
    println!("cargo:rerun-if-changed={}", unix_exports.display());

    // sherpa-onnx·LiteRT-LM·타 네이티브 라이브러리와 GGML/llama 심볼이 충돌하지 않도록 C ABI 세 개만 노출한다.
    match target_os.as_str() {
        "macos" => {
            println!(
                "cargo:rustc-cdylib-link-arg=-Wl,-exported_symbols_list,{}",
                macos_exports.display()
            );
        }
        "android" | "linux" => {
            println!(
                "cargo:rustc-cdylib-link-arg=-Wl,--version-script={}",
                unix_exports.display()
            );
            println!("cargo:rustc-cdylib-link-arg=-Wl,--exclude-libs,ALL");
        }
        _ => {}
    }
}
