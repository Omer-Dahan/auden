//! Embeds the application icon in the Windows executable, where GPUI loads resource 1.

fn main() {
    println!("cargo:rerun-if-changed=auden.rc");
    println!("cargo:rerun-if-changed=../../assets/brand/icons/auden.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        embed_resource::compile("auden.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("the icon resource must compile");
    }
}
