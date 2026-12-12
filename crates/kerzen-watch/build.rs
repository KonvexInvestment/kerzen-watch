fn main() {
    println!("cargo:rerun-if-changed=kerzen-watch.rc");
    println!("cargo:rerun-if-changed=assets/kerzen-watch.ico");
    #[cfg(windows)]
    embed_resource::compile("kerzen-watch.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("Windows-Icon konnte nicht eingebettet werden");
}
