//! Puts the app icon into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon/branchfile.rc");
    println!("cargo:rerun-if-changed=assets/icon/branchfile.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/icon/branchfile.rc", embed_resource::NONE)
            .manifest_required()
            .expect("the icon needs the Windows SDK resource compiler");
    }
}
