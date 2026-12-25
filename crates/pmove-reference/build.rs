use std::path::Path;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(have_reference)");

    let client = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Quake/QW/client");
    println!("cargo:rerun-if-changed={}", client.display());
    println!("cargo:rerun-if-changed=csrc/reference.c");
    if !client.join("pmove.c").exists() {
        return;
    }

    cc::Build::new()
        .include(&client)
        .file("csrc/reference.c")
        .file(client.join("pmove.c"))
        .file(client.join("pmovetst.c"))
        .file(client.join("mathlib.c"))
        .std("gnu89")
        // Fused multiply-adds would round differently from the original.
        .flag("-ffp-contract=off")
        .opt_level(2)
        .warnings(false)
        .flag("-w")
        .compile("pmove_reference");
    println!("cargo:rustc-cfg=have_reference");
}
