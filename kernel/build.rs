//! Builds what the kernel carries inside it: the programs written in Rust
//! (D85), and the memory disk (D83, D88).
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The programs in `user/`, built for the machine the kernel is for.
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
    // For the audit's fixes (D125).
    "hoarder",
];

fn main() {
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo"));
    let bare = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none");
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let pi4 = env::var_os("CARGO_FEATURE_PI4").is_some();
    let pc = arch == "x86_64";
    if pc && pi4 {
        panic!("the pi4 feature is for the Pi, not for a PC");
    }
    // Which parts this machine has (D110). `threads`: interrupts, threads
    // and typed input. `programs`: programs, the shell and disks. Both on
    // the Pi 3 and the PC, neither on the Pi 4 (D54).
    println!("cargo::rustc-check-cfg=cfg(threads)");
    println!("cargo::rustc-check-cfg=cfg(programs)");
    if bare && (pc || !pi4) {
        println!("cargo::rustc-cfg=threads");
    }
    let programs = bare && !pi4;
    if programs {
        println!("cargo::rustc-cfg=programs");
    }
    println!("cargo:rerun-if-changed=kernel.ld");
    println!("cargo:rerun-if-changed=pc.ld");
    if bare {
        let script = if pc { "pc.ld" } else { "kernel.ld" };
        println!("cargo:rustc-link-arg-bins=-T{}/{script}", here.display());
        // WHY: the PC target builds position-independent code by default,
        // which would leave addresses for the loader to fix. Fixed here.
        if pc {
            println!("cargo:rustc-link-arg-bins=--no-pie");
        }
    }
    // The Mac's tests need the Pi's programs too (`elf`, `space`).
    let target = if pc {
        "x86_64-unknown-none"
    } else {
        "aarch64-unknown-none-softfloat"
    };
    build_programs(&here.join("../user"), &out, target);
    build_disk(&out);
}

fn build_programs(user: &Path, out: &Path, target: &str) {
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
    let built_in = out.join("user");
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // WHY: `minios-fat` is outside the programs' workspace, so its absolute
    // path would end up in the programs, and through them in the kernel.
    // Written relative to the repository instead, so that builds in
    // different places give identical files (D135).
    let root = user
        .parent()
        .expect("user/ is inside the repository")
        .canonicalize()
        .expect("cannot find the repository");
    let remap = format!("--remap-path-prefix={}/=", root.display());
    let toml = remap.replace('\\', "\\\\").replace('"', "\\\"");
    let extra = format!("target.{target}.rustflags=[\"{toml}\"]");
    // A separate build with its own settings: none of the kernel's own may
    // leak in.
    let status = Command::new(cargo)
        .args([
            "build",
            "--release",
            "--locked",
            "--offline",
            "--target",
            target,
            "--config",
            &extra,
        ])
        .current_dir(user)
        .env("CARGO_TARGET_DIR", &built_in)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status()
        .expect("cannot run cargo for the programs");
    assert!(status.success(), "the programs in user/ did not build");
    let built = built_in.join(format!("{target}/release"));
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
