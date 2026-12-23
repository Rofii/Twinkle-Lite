fn main() {
    println!("cargo:rerun-if-changed=resources.rc");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    println!("cargo:rerun-if-changed=assets/twinkle.ico");
    embed_resource::compile("resources.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("embed Windows resources");
}
