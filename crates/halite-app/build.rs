//! Compiles the Slint UI.

fn main() {
    // Debug builds keep the element names and types the UI tests look up (Slint's
    // ElementHandle API needs them); release builds leave them out.
    let debug = std::env::var("PROFILE").is_ok_and(|p| p != "release");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug);
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles");
}
