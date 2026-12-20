fn main() {
    println!("cargo:rerun-if-changed=../resources/doujiao.rc");
    println!("cargo:rerun-if-changed=../resources/doujiao.ico");
    embed_resource::compile("../resources/doujiao.rc", embed_resource::NONE)
        .manifest_required()
        .expect("Windows SDK could not embed the Doujiao app icon");
}
