//! Generates Cursor protobuf bindings and validates captured wire contracts.
//!
//! Copies schemas into an ASCII-only temp dir before invoking protoc. Windows
//! paths with non-ASCII characters (e.g. `软件丨工具`) otherwise reach the
//! vendored protoc binary as mojibake and fail with "directory does not exist".
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest directory"));
    let proto_dir = manifest
        .join("../protocols/cursor")
        .canonicalize()
        .unwrap_or_else(|_| manifest.join("../protocols/cursor"));
    let aiserver_proto = proto_dir.join("aiserver_v1.proto");
    let agent_proto = proto_dir.join("agent_v1.proto");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let staging = out_dir.join("cursor_protos");
    fs::create_dir_all(&staging).expect("create proto staging dir");
    for name in [
        "agent_v1.proto",
        "aiserver_v1.proto",
        "anyrun_v1.proto",
        "git_forge_v1.proto",
        "internapi_v1.proto",
        "origin_v1.proto",
    ] {
        let src = proto_dir.join(name);
        if src.is_file() {
            fs::copy(&src, staging.join(name)).unwrap_or_else(|e| {
                panic!("copy {name} into staging: {e}");
            });
        }
    }

    env::set_var(
        "PROTOC",
        protoc_bin_vendored::protoc_bin_path().expect("vendored protoc"),
    );

    let staged_agent = staging.join("agent_v1.proto");
    prost_build::Config::new()
        .compile_protos(
            &[staged_agent.as_path()],
            &[
                staging.as_path(),
                protoc_bin_vendored::include_path()
                    .expect("vendored protobuf includes")
                    .as_path(),
            ],
        )
        .expect("compile Cursor protobuf schema");

    println!("cargo:rerun-if-changed={}", agent_proto.display());
    let aiserver_source = fs::read_to_string(&aiserver_proto).expect("read aiserver_v1.proto");
    for required in [
        "message BidiAppendRequest",
        "string data = 1;",
        "BidiRequestId request_id = 2;",
        "int64 append_seqno = 3;",
        "bytes data_binary = 4;",
        "message BidiAppendResponse",
        "message CustomErrorDetails",
        "optional bool is_retryable = 4;",
        "optional bool show_request_id = 5;",
        "optional bool should_show_immediate_error = 6;",
        "message ErrorDetails",
        "ERROR_PROVIDER_ERROR = 57;",
        "CustomErrorDetails details = 2;",
        "optional bool is_expected = 3;",
    ] {
        assert!(
            aiserver_source.contains(required),
            "aiserver Bidi wire schema changed: missing {required}"
        );
    }
    // The extracted aiserver file currently contains unrelated duplicate message names, so
    // compiling that entire package would generate invalid Rust. `cursor/proto.rs` defines only
    // the validated Bidi and ErrorDetails wire subsets; agent_v1.proto remains fully generated.
    println!("cargo:rerun-if-changed={}", aiserver_proto.display());
    let _ = Path::new("."); // keep Path import used on older rustc editions tooling
}
