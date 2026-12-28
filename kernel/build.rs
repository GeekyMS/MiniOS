//! Builds what the kernel carries inside it: the programs written in Rust
//! (D85), and the memory disk (D83, D88).
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The programs in `user/`, built for the Pi.
const PROGRAMS: &[&str] = &[
    "fs",
    "librarian",
    "reader",
    // The shell and its commands (B7).
    "shell",
    "ls",
    "cat",
    "ps",
    "echo",
    // Hostile, for the tests.
    "fs_attacks",
    "bad_server",
    "stranded",
    "block_attacks",
    "shell_attacks",
    // Hostile, for B8.
    "late_server",
    "patient",
    "chatty",
    "secret",
    "peek",
    "chains",
    "deaf_server",
    "sleeper",
    "deserter",
];

fn main() {
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo"));
    println!("cargo:rerun-if-changed=kernel.ld");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        println!("cargo:rustc-link-arg-bins=-T{}/kernel.ld", here.display());
    }
    build_programs(&here.join("../user"), &out);
    build_disk(&out);
}

fn build_programs(user: &Path, out: &Path) {
    for watched in [
        "Cargo.toml",
        "Cargo.lock",
        ".cargo",
        "runtime",
        "fs",
        "librarian",
        "reader",
        "attacks",
        "shell",
        "commands",
    ] {
        println!("cargo:rerun-if-changed={}", user.join(watched).display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        user.join("../minios-fat/src").display()
    );
    let target = out.join("user");
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // A separate build with its own settings: none of the kernel's own may
    // leak in.
    let status = Command::new(cargo)
        .args(["build", "--release", "--locked", "--offline"])
        .current_dir(user)
        .env("CARGO_TARGET_DIR", &target)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status()
        .expect("cannot run cargo for the programs");
    assert!(status.success(), "the programs in user/ did not build");
    let built = target.join("aarch64-unknown-none-softfloat/release");
    for name in PROGRAMS {
        fs::copy(built.join(name), out.join(name)).expect("program missing");
    }
    // A broken copy of a real program, for the test that the loader refuses
    // it: its code part marked writable too (W^X, D85).
    let mut broken = fs::read(out.join("reader")).expect("reader missing");
    let headers = u64::from_le_bytes(broken[32..40].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(broken[56..58].try_into().unwrap()) as usize;
    let code = (0..count)
        .map(|i| headers + i * 56)
        .find(|&h| broken[h..h + 4] == [1, 0, 0, 0] && broken[h + 4] & 1 != 0)
        .expect("reader has no code part");
    broken[code + 4] |= 2;
    fs::write(out.join("writable_code"), broken).expect("cannot write");
}

/// What the memory disk holds.
fn build_disk(out: &Path) {
    let files: &[(&str, &[u8])] = &[
        ("HELLO.TXT", b"hello from the memory disk\n"),
        (
            "DOCS/NOTE.TXT",
            b"this note lives in DOCS, the only folder reader was given\n",
        ),
        ("DOCS/LONG.TXT", &[b'x'; 3000]),
        ("DOCS/EMPTY.TXT", b""),
        (
            "SECRET/KEY.TXT",
            b"only the whole-disk ticket reaches this\n",
        ),
    ];
    let image = minios_fat::make::image(2048, files);
    fs::write(out.join("disk.img"), image).expect("cannot write the disk");
}
