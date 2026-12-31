fn main() {
    let proto_root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../proto");
    let schema = proto_root.join("bcep/v1/compiler.proto");
    let protoc = protoc_bin_vendored::protoc_bin_path().expect("vendored protoc is available");
    // Cargo build scripts are isolated processes; setting PROTOC here selects
    // the pinned vendored compiler without changing the user's environment.
    unsafe { std::env::set_var("PROTOC", protoc); }

    tonic_build::configure()
        .build_server(true)
        .build_client(true)
        .compile_protos(&[schema], &[proto_root])
        .expect("BCEP protobuf schema must compile");
    println!("cargo:rerun-if-changed=../../proto/bcep/v1/compiler.proto");
}
