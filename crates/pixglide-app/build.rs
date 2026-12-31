fn main() {
    println!("cargo:rerun-if-changed=../../assets/pixglide.rc");
    println!("cargo:rerun-if-changed=../../assets/pixglide.ico");
    println!("cargo:rerun-if-changed=../../assets/pixglide.manifest");
    embed_resource::compile("../../assets/pixglide.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
