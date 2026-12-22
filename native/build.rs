fn main() {
    println!("cargo:rerun-if-changed=resources/doujiao.rc");
    println!("cargo:rerun-if-changed=resources/doujiao.ico");
    println!("cargo:rerun-if-changed=../release-version.txt");
    let version = include_str!("../release-version.txt").trim();
    let parts: Vec<u16> = version
        .split('.')
        .map(|part| part.parse().expect("invalid Windows version component"))
        .collect();
    assert_eq!(parts.len(), 3, "expected a stable major.minor.patch version");
    let resource = include_str!("resources/doujiao.rc")
        .replace("DJ_VERSION_TUPLE", &format!("{},0", version.replace('.', ",")))
        .replace("DJ_VERSION_TEXT", version);
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("doujiao.rc");
    std::fs::write(&out, resource).expect("could not prepare Windows version resource");
    embed_resource::compile(out, embed_resource::NONE)
        .manifest_required()
        .expect("Windows SDK could not embed the Doujiao app icon");
}
