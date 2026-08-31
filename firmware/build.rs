fn main() {
    // both board targets use esp-idf-sys; embuild wires up the linker args
    #[cfg(any(feature = "board-cyd", feature = "board-qemu"))]
    embuild::espidf::sysenv::output();

    // Compile Lua 5.4 when the `lua` feature is active
    #[cfg(feature = "lua")]
    build_lua();
}

#[cfg(feature = "lua")]
fn build_lua() {
    let lua_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("vendor")
        .join("lua-5.4")
        .join("src");

    // All Lua library source files — exclude lua.c (standalone interpreter)
    // and luac.c (standalone compiler). We only need the library.
    let lua_sources: Vec<std::path::PathBuf> = std::fs::read_dir(&lua_dir)
        .expect("failed to read vendor/lua-5.4/src/")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.extension().map(|ext| ext == "c").unwrap_or(false)
                && p.file_stem().map(|s| s != "lua" && s != "luac").unwrap_or(false)
        })
        .collect();

    assert!(
        !lua_sources.is_empty(),
        "no Lua .c files found in {}",
        lua_dir.display()
    );

    println!(
        "[build.rs] compiling Lua 5.4: {} source files",
        lua_sources.len()
    );

    let mut build = cc::Build::new();
    build
        .files(&lua_sources)
        .include(&lua_dir)
        .warnings(false) // Lua source is noisy; suppress to keep build output clean
        .flag_if_supported("-DLUA_COMPAT_5_3"); // backward compat with 5.3 APIs

    // Cross-compile target handling
    let target = std::env::var("TARGET").unwrap_or_default();

    if target.contains("xtensa") {
        // ESP32 cross-compile: use the xtensa-esp32-elf-gcc compiler
        // explicitly so the `cc` crate doesn't default to the host compiler.
        build.compiler("xtensa-esp32-elf-gcc");
        // Tell cc the actual target so it passes the right flags
        build.target(&target);
    } else if target.contains("linux") {
        build.flag("-DLUA_USE_LINUX");
    }

    build.compile("lua");

    // Tell cargo to re-run if any Lua source changes
    println!("cargo:rerun-if-changed=vendor/lua-5.4/src/");
}
