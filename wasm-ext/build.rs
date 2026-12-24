use std::{env, fs, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_ARCH")
        .unwrap()
        .starts_with("wasm")
    {
        return;
    }
    println!("cargo:rerun-if-changed=lua");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let api = fs::read_to_string("lua/api.lua")
        .unwrap()
        .replace("\r\n", "\n");
    let data = api
        .bytes()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        out.join("api.inc"),
        format!("static const char api_source[] = {{{data},0}};"),
    )
    .unwrap();
    let mut cc = cc::Build::new();
    cc.include(out)
        .include("lua/vendor")
        .file("lua/native.c")
        .warnings(false)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .flag_if_supported("-std=c11")
        .flag_if_supported("/std:c11");
    let mut files: Vec<_> = fs::read_dir("lua/vendor")
        .unwrap()
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "c"))
        .collect();
    files.sort();
    cc.files(files).compile("oreo_lua54");
}
