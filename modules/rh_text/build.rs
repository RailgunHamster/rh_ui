use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let target_family = env::var("CARGO_CFG_TARGET_FAMILY").unwrap_or_default();
    if target_family == "wasm" {
        println!("cargo:rerun-if-changed=build.rs");
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let tp_root = manifest_dir.join("third_party");
    println!("cargo:rerun-if-changed=third_party/msdfgen");
    let msdf_root = tp_root.join("msdfgen");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    println!("cargo:rerun-if-changed=src/msdfgen_bridge.cpp");

    // clang-cl derives anonymous-namespace names from the C++ source name.
    let bridge = PathBuf::from("src").join("msdfgen_bridge.cpp");
    let bridge = if cfg!(windows) && env::current_dir().is_ok_and(|cwd| cwd == manifest_dir) {
        bridge
    } else {
        manifest_dir.join(bridge)
    };
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .include(&msdf_root)
        .include(&tp_root)
        .define("MSDFGEN_USE_CPP11", None)
        .file(bridge)
        .warnings(false);

    let mut files: Vec<PathBuf> = fs::read_dir(msdf_root.join("core"))
        .expect("read third_party/msdfgen/core")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("cpp"))
        .collect();
    files.sort();
    for f in files {
        build.file(f);
    }

    if target_env == "msvc" {
        build.flag("/std:c++17").flag("/EHsc");
    } else {
        build.flag("-std=c++17");
    }
    if target_os == "android" {
        build.cpp_link_stdlib("c++_static");
    }

    build.compile("rh_msdfgen_core");

    if target_os == "android" {
        println!("cargo:rustc-link-lib=c++abi");
    }
}
