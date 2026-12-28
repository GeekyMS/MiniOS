//! Builds the PC kernel and its UEFI loader and boots them in QEMU's PC
//! (B9a, D110 to D115). Needs `qemu-system-x86_64` with its UEFI firmware,
//! and the `x86_64-unknown-none` and `x86_64-unknown-uefi` targets.
use std::fs;
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const KERNEL_TARGET: &str = "x86_64-unknown-none";
const LOADER_TARGET: &str = "x86_64-unknown-uefi";
const TIMEOUT: Duration = Duration::from_secs(60);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd:?} failed:\n{err}");
    String::from_utf8(out.stdout).unwrap()
}

/// QEMU's UEFI firmware, next to QEMU itself.
fn firmware() -> PathBuf {
    let qemu = run(Command::new("sh").args(["-c", "command -v qemu-system-x86_64"]));
    let path = Path::new(qemu.trim())
        .parent()
        .unwrap()
        .join("../share/qemu/edk2-x86_64-code.fd");
    assert!(path.exists(), "no UEFI firmware at {}", path.display());
    path
}

/// A kernel and its loader, ready to boot: a folder that QEMU shows the
/// firmware as a disk.
struct Pc {
    disk: PathBuf,
}

impl Pc {
    fn build(name: &str, args: &[&str]) -> Self {
        let dir = root().join("target/pc-tests").join(name);
        let release = args.contains(&"--release");
        let profile = if release { "release" } else { "debug" };
        // Own target directory per variant: tests run in parallel.
        run(Command::new(env!("CARGO"))
            .current_dir(root())
            .args(["build", "-q", "-p", "kernel", "--target", KERNEL_TARGET])
            .args(args)
            .arg("--target-dir")
            .arg(dir.join("kernel")));
        let kernel = dir
            .join("kernel")
            .join(KERNEL_TARGET)
            .join(profile)
            .join("kernel");
        let mut loader = Command::new(env!("CARGO"));
        loader
            .current_dir(root())
            .args(["build", "-q", "-p", "loader", "--target", LOADER_TARGET])
            .arg("--target-dir")
            .arg(dir.join("loader"))
            .env("MINIOS_KERNEL", &kernel);
        if release {
            loader.arg("--release");
        }
        run(&mut loader);
        let disk = dir.join("disk");
        fs::create_dir_all(disk.join("EFI/BOOT")).unwrap();
        fs::copy(
            dir.join("loader")
                .join(LOADER_TARGET)
                .join(profile)
                .join("loader.efi"),
            disk.join("EFI/BOOT/BOOTX64.EFI"),
        )
        .unwrap();
        Self { disk }
    }
}

/// A running QEMU PC. Killed when dropped, so a failed test leaves nothing.
struct Qemu {
    child: Child,
    serial: PathBuf,
    socket: PathBuf,
}

impl Qemu {
    fn boot(pc: &Pc) -> Self {
        Self::boot_on(pc, "max")
    }

    fn boot_on(pc: &Pc, cpu: &str) -> Self {
        Self::boot_with(pc, cpu, &[])
    }

    fn boot_with(pc: &Pc, cpu: &str, extra: &[String]) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let serial = pc.disk.with_extension(format!("{n}.serial"));
        let _ = fs::remove_file(&serial);
        // Socket paths have a small length limit, so not in `target`.
        let socket = std::env::temp_dir().join(format!("minios-pc-{}-{n}", std::process::id()));
        let child = Command::new("qemu-system-x86_64")
            .args(["-M", "q35", "-cpu", cpu, "-m", "1G"])
            .args(["-display", "none", "-monitor", "none", "-net", "none"])
            // A machine that resets itself is a failure, not a restart.
            .arg("-no-reboot")
            .arg("-chardev")
            .arg(format!(
                "socket,id=s,path={},server=on,wait=off,logfile={}",
                socket.display(),
                serial.display()
            ))
            .args(["-serial", "chardev:s"])
            .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=4"])
            .arg("-drive")
            .arg(format!(
                "if=pflash,format=raw,readonly=on,file={}",
                firmware().display()
            ))
            .arg("-drive")
            .arg(format!("format=raw,file=fat:rw:{}", pc.disk.display()))
            .args(extra)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("run qemu-system-x86_64");
        Self {
            child,
            serial,
            socket,
        }
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&fs::read(&self.serial).unwrap_or_default()).into_owned()
    }

    /// What the kernel printed: everything from the loader's first line.
    fn kernel_output(&self) -> String {
        let all = self.output();
        let from = all.find("MiniOS loader").unwrap_or(all.len());
        all[from..].to_string()
    }

    fn keyboard(&self) -> UnixStream {
        let keyboard = UnixStream::connect(&self.socket).unwrap();
        // Keep reading what comes back, or QEMU would block on it.
        let mut screen = keyboard.try_clone().unwrap();
        thread::spawn(move || io::copy(&mut screen, &mut io::sink()));
        keyboard
    }

    fn wait_for_output(&self, text: &str) {
        let start = Instant::now();
        while !self.output().contains(text) {
            assert!(
                start.elapsed() < TIMEOUT,
                "no {text:?} in {:?}",
                self.kernel_output()
            );
            assert!(
                self.child_running(),
                "QEMU ended without {text:?}: {:?}",
                self.kernel_output()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn child_running(&self) -> bool {
        // `try_wait` needs `&mut`; a zero-signal kill asks the same.
        Command::new("kill")
            .args(["-0", &self.child.id().to_string()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// The kernel's exit code (QEMU's is twice it plus one).
    fn exit_code(&mut self) -> i32 {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let code = status.code().expect("QEMU was killed");
                assert_eq!(
                    code % 2,
                    1,
                    "QEMU ended on its own: {}",
                    self.kernel_output()
                );
                return code / 2;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "still running: {}",
                self.kernel_output()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// The kernel said it stopped and then really stays stopped: no more
    /// output, and the machine neither ends nor starts again.
    fn assert_stays_stopped(&mut self) {
        let before = self.output();
        thread::sleep(Duration::from_secs(1));
        assert!(
            self.child.try_wait().unwrap().is_none(),
            "the machine ended: {}",
            self.kernel_output()
        );
        assert_eq!(self.output(), before);
    }
}

impl Drop for Qemu {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.socket);
    }
}

/// Boots a kernel that misbehaves on purpose and returns its crash report.
fn crash_report(features: &str) -> String {
    let pc = Pc::build(&features.replace(',', "-"), &["--features", features]);
    let mut q = Qemu::boot(&pc);
    q.wait_for_output("stopped\r\n");
    q.assert_stays_stopped();
    let output = q.kernel_output();
    assert!(!output.contains("SURVIVED"), "{output}");
    assert!(output.ends_with("stopped\r\n"), "{output}");
    output
}

fn check_faults(cases: &[(&str, &str)]) {
    for (features, kind) in cases {
        let report = crash_report(features);
        let expected = format!("KERNEL FAULT: {kind}\r\n");
        assert!(report.contains(&expected), "{features}: {report}");
        assert!(report.contains("  r15 "), "{report}");
    }
}

#[test]
fn the_release_kernel_starts_on_a_pc_through_uefi_and_takes_typed_keys() {
    let pc = Pc::build("release", &["--release"]);
    let q = Qemu::boot(&pc);
    q.wait_for_output("typed keys come back\r\n");
    let output = q.kernel_output();
    for line in [
        "MiniOS loader\r\n",
        "hello from MiniOS\r\n",
        "board: PC, privilege level: ring 0\r\n",
        "kernel heap 0 bytes used\r\n",
    ] {
        assert!(output.contains(line), "{line:?} in {output}");
    }
    let mut keyboard = q.keyboard();
    keyboard.write_all(b"hello pc\r\x01\x1b[A").unwrap();
    q.wait_for_output("hello pc\r\n");
    keyboard.write_all(b"second line\r").unwrap();
    q.wait_for_output("second line\r\n");
    assert!(!q.output().contains('\x01'));
}

#[test]
fn a_pc_without_the_protections_minios_needs_is_refused() {
    let pc = Pc::build("refused", &[]);
    for (cpu, why) in [
        (
            "qemu64",
            "it cannot stop the kernel from running program code (no SMEP)",
        ),
        (
            "max,smap=off",
            "it cannot stop the kernel from touching program memory (no SMAP)",
        ),
        (
            "max,nx=off",
            "it cannot stop data from running as code (no NX)",
        ),
        (
            "max,rdrand=off",
            "it has no hardware random numbers (no RDRAND)",
        ),
    ] {
        let mut q = Qemu::boot_on(&pc, cpu);
        q.wait_for_output(&format!(
            "MiniOS cannot run safely on this processor: {why}\r\n"
        ));
        q.assert_stays_stopped();
        assert!(!q.output().contains("hello from MiniOS"), "{}", q.output());
    }
}

#[test]
fn boot_leaves_the_pc_processor_in_the_promised_state() {
    let pc = Pc::build("selfcheck", &["--features", "test-selfcheck"]);
    let mut q = Qemu::boot(&pc);
    assert_eq!(q.exit_code(), 0, "{}", q.kernel_output());
    assert_eq!(
        q.output().matches("ok  ").count(),
        11,
        "{}",
        q.kernel_output()
    );
}

#[test]
fn pc_faults_are_reported_and_stop_the_kernel() {
    check_faults(&[
        ("test-fault", "floating point in the kernel"),
        ("test-bad-address", "used memory that is not there"),
        // The processor cannot even report a fault on a broken stack, so it
        // reports that, from the emergency stack.
        ("test-bad-stack", "a fault while handling a fault"),
    ]);
    assert!(crash_report("test-bad-address").contains("address   0xffffff8090000000"));
    let report = crash_report("test-panic");
    assert!(report.contains("KERNEL PANIC: "), "{report}");
    assert!(report.contains("deliberate test crash"), "{report}");
}

#[test]
fn the_pc_kernel_cannot_change_its_code_or_run_its_data() {
    check_faults(&[
        ("test-write-code", "wrote to read-only memory"),
        ("test-write-constant", "wrote to read-only memory"),
        ("test-run-data", "tried to run something that is not code"),
        ("test-null", "used memory that is not there"),
    ]);
}

#[test]
fn running_off_a_pc_stack_or_heap_is_caught() {
    check_faults(&[
        ("test-stack-overflow", "ran off a stack or the heap"),
        ("test-heap-overflow", "ran off a stack or the heap"),
        ("test-thread-overflow", "ran off a stack or the heap"),
    ]);
    let report = crash_report("test-thread-overflow");
    let number = |label: &str| {
        let hex = report.split(label).nth(1).unwrap().trim_start();
        u64::from_str_radix(&hex[2..18], 16).unwrap()
    };
    // Stopped right below its own 32 KB stack, not after running through
    // another thread's.
    let used = number("\r\nstack ") - number("  address ");
    assert!((16 << 10..48 << 10).contains(&used), "{used}: {report}");
    let report = crash_report("test-thread-panic");
    assert!(report.contains("deliberate thread crash"), "{report}");
}

#[test]
fn release_crash_reports_on_a_pc_give_nothing_away() {
    let fault = crash_report("test-bad-address,test-release-report");
    assert!(
        fault.ends_with("\r\nKERNEL FAULT: used memory that is not there\r\nstopped\r\n"),
        "{fault}"
    );
}

#[test]
fn pc_interrupts_leave_every_register_intact() {
    let pc = Pc::build("registers", &["--features", "test-registers"]);
    let mut q = Qemu::boot(&pc);
    assert_eq!(q.exit_code(), 0, "{}", q.kernel_output());
}

#[test]
fn pc_threads_share_the_processor_and_keep_out_of_each_others_way() {
    let pc = Pc::build("threads", &["--features", "test-threads"]);
    let mut q = Qemu::boot(&pc);
    // The kernel keeps time.
    q.wait_for_output("up 1 s");
    let start = Instant::now();
    q.wait_for_output("up 4 s");
    let took = start.elapsed().as_secs_f64();
    assert!((2.5..3.5).contains(&took), "3 s took {took} s");
    assert_eq!(q.exit_code(), 0, "{}", q.kernel_output());
    assert_eq!(
        q.output().matches("ok  ").count(),
        9,
        "{}",
        q.kernel_output()
    );
}

#[test]
fn pc_kernel_memory_is_wiped_refused_and_big_enough() {
    let pc = Pc::build("memory", &["--features", "test-memory"]);
    // Junk in memory from 16 to 32 MB, as if left over from another
    // system. (Below that the firmware works, and leaves its own.)
    let junk = pc.disk.with_extension("junk");
    fs::write(&junk, vec![0xaa; 16 << 20]).unwrap();
    let loader = format!("loader,file={},addr=0x1000000,force-raw=on", junk.display());
    let mut q = Qemu::boot_with(&pc, "max", &["-device".into(), loader]);
    assert_eq!(q.exit_code(), 0, "{}", q.kernel_output());
    assert_eq!(
        q.output().matches("ok  ").count(),
        7,
        "{}",
        q.kernel_output()
    );
}

#[test]
fn a_flood_of_input_cannot_stall_the_pc_kernel() {
    let pc = Pc::build("flood", &[]);
    let q = Qemu::boot(&pc);
    q.wait_for_output("typed keys come back\r\n");
    let mut keyboard = q.keyboard();
    keyboard.set_write_timeout(Some(TIMEOUT)).unwrap();
    let junk: Vec<u8> = (0..=255).cycle().take(64 << 10).collect();
    keyboard
        .write_all(&junk)
        .expect("the kernel stopped taking input");
    keyboard.write_all(b"\rstill alive\r").unwrap();
    q.wait_for_output("still alive\r\n");
    assert!(!q.output().contains("[lost "), "input was dropped");
}

/// The loader needs `unsafe` to talk to the firmware, and only there.
#[test]
fn the_loader_keeps_unsafe_to_its_firmware_module() {
    let src = root().join("loader/src");
    let main = fs::read_to_string(src.join("main.rs")).unwrap();
    assert!(main.contains("#![deny(unsafe_code)]"));
    let allowed: Vec<_> = main
        .lines()
        .zip(main.lines().skip(1))
        .filter(|(line, _)| line.contains("allow(unsafe_code)"))
        .map(|(_, next)| next.trim())
        .collect();
    assert_eq!(allowed, ["mod firmware;", "#[unsafe(no_mangle)]"]);
    let plan = fs::read_to_string(src.join("plan.rs")).unwrap();
    assert!(!plan.contains("unsafe"));
}
