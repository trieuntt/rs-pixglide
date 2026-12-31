fn main() {
    println!("cargo:rerun-if-changed=../../assets/photos.rc");
    println!("cargo:rerun-if-changed=../../assets/photos.ico");
    println!("cargo:rerun-if-changed=../../assets/photos.manifest");
    embed_resource::compile("../../assets/photos.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
