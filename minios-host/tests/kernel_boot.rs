//! Builds the kernel and boots it in QEMU. Needs `qemu-system-aarch64`, the
//! `aarch64-unknown-none-softfloat` target and the `llvm-tools` component.
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

const TARGET: &str = "aarch64-unknown-none-softfloat";
const TIMEOUT: Duration = Duration::from_secs(30);
/// `hlt #0xf000`, the instruction that calls out to QEMU.
const SEMIHOSTING_CALL: u32 = 0xd45e_0000;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd:?} failed:\n{err}");
    String::from_utf8(out.stdout).unwrap()
}

fn llvm_tool(name: &str) -> PathBuf {
    let sysroot = run(Command::new("rustc").args(["--print", "sysroot"]));
    let hosts = Path::new(sysroot.trim()).join("lib/rustlib");
    fs::read_dir(hosts)
        .unwrap()
        .map(|d| d.unwrap().path().join("bin").join(name))
        .find(|p| p.exists())
        .expect("run `rustup component add llvm-tools`")
}

fn cargo_build(name: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO"));
    // Own target directory per variant: tests run in parallel.
    cmd.current_dir(root())
        .args(["build", "-q", "-p", "kernel", "--target", TARGET])
        .args(args)
        .arg("--target-dir")
        .arg(root().join("target/kernel-tests").join(name));
    cmd
}

struct Kernel {
    elf: PathBuf,
    image: PathBuf,
}

impl Kernel {
    fn build(name: &str, args: &[&str]) -> Self {
        run(&mut cargo_build(name, args));
        let profile = if args.contains(&"--release") {
            "release"
        } else {
            "debug"
        };
        let elf = root()
            .join("target/kernel-tests")
            .join(name)
            .join(TARGET)
            .join(profile)
            .join("kernel");
        let image = elf.with_extension("img");
        run(Command::new(llvm_tool("llvm-objcopy"))
            .args(["-O", "binary"])
            .arg(&elf)
            .arg(&image));
        Self { elf, image }
    }

    /// The two-instruction loop where stopped cores sit.
    fn park_loop(&self) -> std::ops::Range<u64> {
        let symbols = run(Command::new(llvm_tool("llvm-nm")).arg(&self.elf));
        let line = symbols.lines().find(|l| l.ends_with(" __park")).unwrap();
        let start = u64::from_str_radix(line.split(' ').next().unwrap(), 16).unwrap();
        start..start + 8
    }

    fn semihosting_calls(&self) -> usize {
        fs::read(&self.image)
            .unwrap()
            .chunks_exact(4)
            .filter(|w| u32::from_le_bytes((*w).try_into().unwrap()) == SEMIHOSTING_CALL)
            .count()
    }
}

/// A running QEMU. Killed when dropped, so a failed test leaves nothing.
struct Qemu {
    child: Child,
    monitor: ChildStdin,
    replies: Receiver<String>,
    serial: PathBuf,
}

impl Qemu {
    fn boot(machine: &str, kernel: &Path) -> Self {
        let serial = kernel.with_extension(format!("{machine}.serial"));
        let _ = fs::remove_file(&serial);
        let mut child = Command::new("qemu-system-aarch64")
            .args(["-M", machine, "-display", "none", "-monitor", "stdio"])
            .arg("-semihosting")
            .arg("-serial")
            .arg(format!("file:{}", serial.display()))
            .arg("-kernel")
            .arg(kernel)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("run qemu-system-aarch64");
        let monitor = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, replies) = channel();
        thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            monitor,
            replies,
            serial,
        }
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&fs::read(&self.serial).unwrap_or_default()).into_owned()
    }

    fn wait_for_output(&self, text: &str) {
        let start = Instant::now();
        while !self.output().contains(text) {
            assert!(
                start.elapsed() < TIMEOUT,
                "no {text:?} in {:?}",
                self.output()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// The address each of the four cores is executing at.
    fn core_positions(&mut self) -> Vec<u64> {
        writeln!(self.monitor, "info registers -a").unwrap();
        let mut found = Vec::new();
        while found.len() < 4 {
            let line = self.replies.recv_timeout(TIMEOUT).expect("QEMU reply");
            if let Some(hex) = line.trim_start().strip_prefix("PC=") {
                found.push(u64::from_str_radix(&hex[..16], 16).unwrap());
            }
        }
        found
    }

    /// Waits for the given cores to be in the park loop, then checks several
    /// times that they stay there and nothing more is printed.
    fn assert_stopped(&mut self, cores: std::ops::Range<usize>, kernel: &Kernel) {
        let park = kernel.park_loop();
        let parked = |pcs: &[u64]| pcs[cores.clone()].iter().all(|pc| park.contains(pc));
        let start = Instant::now();
        loop {
            let pcs = self.core_positions();
            if parked(&pcs) {
                break;
            }
            assert!(start.elapsed() < TIMEOUT, "cores not stopped: {pcs:x?}");
        }
        let before = self.output();
        for _ in 0..10 {
            thread::sleep(Duration::from_millis(20));
            let pcs = self.core_positions();
            assert!(parked(&pcs), "a stopped core moved: {pcs:x?}");
        }
        assert_eq!(self.output(), before);
    }

    fn exit_code(&mut self) -> i32 {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().expect("QEMU was killed");
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "kernel never left QEMU: {:?}",
                self.output()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Qemu {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_release_kernel_boots_on_a_pi_3_and_stops() {
    let k = Kernel::build("pi3", &["--release"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("nothing left to do");
    assert!(q.output().starts_with("hello from MiniOS\r\n"));
    assert!(q.output().contains("Raspberry Pi 3, privilege level: EL1"));
    q.assert_stopped(0..1, &k);
    // The firmware (here QEMU's) holds the other cores outside the kernel.
    let pcs = q.core_positions();
    assert!(pcs[1..].iter().all(|&pc| pc < 0x8_0000), "{pcs:x?}");

    assert_eq!(k.semihosting_calls(), 0, "debug exit in a release kernel");
}

#[test]
fn the_release_kernel_boots_on_a_pi_4_and_stops() {
    let k = Kernel::build("pi4", &["--release", "--features", "pi4"]);
    let mut q = Qemu::boot("raspi4b", &k.image);
    q.wait_for_output("nothing left to do");
    assert!(q.output().contains("Raspberry Pi 4, privilege level: EL1"));
    q.assert_stopped(0..1, &k);
    assert_eq!(k.semihosting_calls(), 0, "debug exit in a release kernel");
}

#[test]
fn a_kernel_for_the_wrong_board_stops_silently() {
    let k = Kernel::build("wrong-board", &["--features", "pi4"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.assert_stopped(0..1, &k);
    assert_eq!(q.output(), "");

    // On a Pi 4 the Pi 3's serial port address is ordinary memory, so
    // without the check this kernel would run on and leave QEMU.
    let k = Kernel::build("wrong-board-pi3", &["--features", "test-selfcheck"]);
    let mut q = Qemu::boot("raspi4b", &k.image);
    q.assert_stopped(0..1, &k);
}

#[test]
fn other_cores_sent_into_the_kernel_stop_and_do_not_disturb_core_0() {
    let k = Kernel::build("cores", &["--features", "test-cores"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("nothing left to do");
    q.assert_stopped(0..4, &k);
    assert_eq!(q.output().matches("hello").count(), 1, "{}", q.output());
}

#[test]
fn all_cores_stop_when_booted_at_an_unexpected_privilege_level() {
    // Given an ELF file, QEMU starts all four cores in the kernel at EL3,
    // skipping the firmware. Cores 1-3 must park, and core 0 must refuse.
    let k = Kernel::build("wrong-level", &[]);
    let mut q = Qemu::boot("raspi3b", &k.elf);
    q.assert_stopped(0..4, &k);
    assert_eq!(q.output(), "");
}

#[test]
fn boot_leaves_the_processor_in_the_promised_state() {
    let k = Kernel::build("selfcheck", &["--features", "test-selfcheck"]);
    assert!(k.semihosting_calls() > 0, "the release check finds nothing");
    let mut q = Qemu::boot("raspi3b", &k.image);
    assert_eq!(q.exit_code(), 0, "{}", q.output());
    assert_eq!(q.output().matches("ok  ").count(), 4, "{}", q.output());
}

#[test]
fn a_crash_prints_the_error_and_stops_for_good() {
    let k = Kernel::build("panic", &["--features", "test-panic"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("stopped");
    assert!(q.output().contains("KERNEL PANIC"));
    assert!(q.output().contains("deliberate test crash"));
    q.assert_stopped(0..1, &k);
}

#[test]
fn floating_point_in_the_kernel_is_stopped_by_the_processor() {
    let k = Kernel::build("fault", &["--features", "test-fault"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("EL1\r\n");
    q.assert_stopped(0..1, &k);
    assert!(!q.output().contains("NOT stopped"), "{}", q.output());
}

#[test]
fn a_release_kernel_with_test_features_does_not_compile() {
    let out = cargo_build("forbidden", &["--release", "--features", "test-selfcheck"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("must not be used in a release build"), "{err}");
}

#[test]
fn only_the_hardware_modules_may_use_unsafe() {
    let mut allowed = Vec::new();
    let mut dirs = vec![root().join("kernel/src")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                if line.contains("allow(unsafe_code)") {
                    allowed.push(lines[i + 1].to_string());
                }
            }
        }
    }
    allowed.sort();
    assert_eq!(allowed, ["mod arch;", "mod board;"]);
    let main = fs::read_to_string(root().join("kernel/src/main.rs")).unwrap();
    assert!(main.contains("#![deny(unsafe_code)]"));
}
