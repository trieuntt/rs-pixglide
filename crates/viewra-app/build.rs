fn main() {
    println!("cargo:rerun-if-changed=../../assets/viewra.rc");
    println!("cargo:rerun-if-changed=../../assets/viewra.ico");
    println!("cargo:rerun-if-changed=../../assets/viewra.manifest");
    embed_resource::compile("../../assets/viewra.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
