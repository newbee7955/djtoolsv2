fn main() {
    println!("cargo:rerun-if-changed=window.rc");
    println!("cargo:rerun-if-changed=../../apps/resources/doujiao.ico");
    embed_resource::compile("window.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Windows SDK could not embed the Doujiao app icon");
}
