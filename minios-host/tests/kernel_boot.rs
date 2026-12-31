//! Builds the kernel and boots it in QEMU. Needs `qemu-system-aarch64`, the
//! `aarch64-unknown-none-softfloat` target and the `llvm-tools` component.
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

const TARGET: &str = "aarch64-unknown-none-softfloat";
const TIMEOUT: Duration = Duration::from_secs(30);
/// What the shell shows when it waits for a command (B7).
const PROMPT: &str = "minios> ";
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

/// The kernel is at its physical address until the MMU is on, and far above
/// it afterwards.
fn physical(address: u64) -> u64 {
    address & ((1 << 39) - 1)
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
        let start = physical(u64::from_str_radix(line.split(' ').next().unwrap(), 16).unwrap());
        start..start + 8
    }

    fn semihosting_calls(&self) -> usize {
        fs::read(&self.image)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|w| u32::from_le_bytes(**w) == SEMIHOSTING_CALL)
            .count()
    }
}

/// A running QEMU. Killed when dropped, so a failed test leaves nothing.
/// Everything the kernel prints is logged to `serial`; `socket` is for typing.
struct Qemu {
    child: Child,
    monitor: ChildStdin,
    replies: Receiver<String>,
    serial: PathBuf,
    socket: PathBuf,
}

impl Qemu {
    fn boot(machine: &str, kernel: &Path) -> Self {
        Self::boot_with(machine, kernel, &[])
    }

    fn boot_with(machine: &str, kernel: &Path, extra: &[String]) -> Self {
        // Each boot its own log, as tests may boot one kernel at once.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let serial = kernel.with_extension(format!("{machine}-{n}.serial"));
        let _ = fs::remove_file(&serial);
        // Socket paths have a small length limit, so not in `target`.
        let socket = std::env::temp_dir().join(format!("minios-{}-{n}", std::process::id()));
        let mut child = Command::new("qemu-system-aarch64")
            .args(["-M", machine, "-display", "none", "-monitor", "stdio"])
            .arg("-semihosting")
            .arg("-chardev")
            .arg(format!(
                "socket,id=s,path={},server=on,wait=off,logfile={}",
                socket.display(),
                serial.display()
            ))
            .args(["-serial", "chardev:s"])
            .arg("-kernel")
            .arg(kernel)
            .args(extra)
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
            socket,
        }
    }

    fn output(&self) -> String {
        String::from_utf8_lossy(&fs::read(&self.serial).unwrap_or_default()).into_owned()
    }

    /// Connects to the serial port, like plugging in the cable.
    fn keyboard(&self) -> UnixStream {
        let keyboard = UnixStream::connect(&self.socket).unwrap();
        // Keep reading what comes back, or QEMU would block on it.
        let mut screen = keyboard.try_clone().unwrap();
        thread::spawn(move || io::copy(&mut screen, &mut io::sink()));
        keyboard
    }

    fn wait_for_output(&self, text: &str) {
        self.wait_for_output_after(0, text);
    }

    /// Waits for `text` past byte `from` of the output. Returns where it
    /// starts.
    fn wait_for_output_after(&self, from: usize, text: &str) -> usize {
        let start = Instant::now();
        loop {
            let output = self.output();
            if let Some(at) = output.get(from..).and_then(|o| o.find(text)) {
                return from + at;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "no {text:?} in {:?}",
                output.get(from..).unwrap_or_default()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Types a line into the shell (D94), waits for `until` and then for
    /// the prompt after it, and returns what was shown meanwhile.
    fn command(&self, keyboard: &mut UnixStream, line: &str, until: &str) -> String {
        let before = self.output().len();
        keyboard.write_all(format!("{line}\r").as_bytes()).unwrap();
        let at = self.wait_for_output_after(before, until);
        let end = self.wait_for_output_after(at, PROMPT);
        self.output()[before..end].to_string()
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
    /// times that they stay there.
    fn assert_stopped(&mut self, cores: std::ops::Range<usize>, kernel: &Kernel) {
        let park = kernel.park_loop();
        let parked = |pcs: &[u64]| {
            pcs[cores.clone()]
                .iter()
                .all(|pc| park.contains(&physical(*pc)))
        };
        let start = Instant::now();
        loop {
            let pcs = self.core_positions();
            if parked(&pcs) {
                break;
            }
            assert!(start.elapsed() < TIMEOUT, "cores not stopped: {pcs:x?}");
        }
        for _ in 0..10 {
            thread::sleep(Duration::from_millis(20));
            let pcs = self.core_positions();
            assert!(parked(&pcs), "a stopped core moved: {pcs:x?}");
        }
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
        keep_if_failing(&self.serial);
        let _ = fs::remove_file(&self.socket);
    }
}

/// QEMU arguments that put `image` in the Pi's SD card slot.
fn sd_card(image: &Path) -> [String; 2] {
    [
        "-drive".into(),
        format!("if=sd,format=raw,file={}", image.display()),
    ]
}

/// A failing test's whole serial output is kept, so that a failure seen
/// once can still be explained (D125). The next run would overwrite it.
fn keep_if_failing(serial: &Path) {
    if !thread::panicking() {
        return;
    }
    let test = thread::current()
        .name()
        .unwrap_or("test")
        .replace("::", "-");
    let when = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let dir = root().join("target/failed-boots");
    let kept = dir.join(format!("{test}-{when}.log"));
    if fs::create_dir_all(&dir).is_ok() && fs::copy(serial, &kept).is_ok() {
        eprintln!("whole serial output kept in {}", kept.display());
    }
}

/// Boots a kernel that misbehaves on purpose and returns its crash report.
fn crash_report(features: &str) -> String {
    let k = Kernel::build(&features.replace(',', "-"), &["--features", features]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("stopped\r\n");
    q.assert_stopped(0..1, &k);
    let output = q.output();
    assert!(!output.contains("SURVIVED"), "{output}");
    assert!(output.ends_with("stopped\r\n"), "{output}");
    output
}

#[test]
fn the_release_kernel_boots_on_a_pi_3_into_the_shell() {
    let k = Kernel::build("pi3", &["--release"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output(PROMPT);

    assert!(q.output().starts_with("hello from MiniOS\r\n"));
    assert!(q.output().contains("Raspberry Pi 3, privilege level: EL1"));
    for line in [
        "[hello] hello from a program",
        "[hello] it got 8 KB more memory and used it",
        "program hello ended: exited with code 0",
        // Release builds do not say where (D52).
        "program intruder ended: touched kernel memory",
        "[launcher] the intruder I started was stopped, as it should be",
        "program launcher ended: exited with code 0",
        // Booted without a card, which is fine (D89).
        "SD card: not used: no card found",
        "MiniOS shell. Type help to see the commands.",
    ] {
        assert!(q.output().contains(&format!("\r\n{line}\r\n")), "{line}");
    }

    // Commands typed into the shell, each given only what its line names
    // (D95).
    let mut keyboard = q.keyboard();
    let help = q.command(&mut keyboard, "help", "Ctrl-C stops a command.");
    for line in [
        "  ls disk:folder",
        "  cat disk:file",
        "  ps ",
        "  echo text",
    ] {
        assert!(help.contains(line), "{help}");
    }
    let ls = q.command(&mut keyboard, "ls mem:", "program ls ended");
    for line in [
        "[ls] DOCS/",
        "[ls] SECRET/",
        "[ls] HELLO.TXT           27 bytes",
        "program ls ended: exited with code 0",
    ] {
        assert!(ls.contains(&format!("\r\n{line}\r\n")), "{line}\n{ls}");
    }
    let note = "[cat] this note lives in DOCS, the only folder reader was given";
    let cat = q.command(&mut keyboard, "cat mem:DOCS/NOTE.TXT", "program cat ended");
    assert!(cat.contains(&format!("\r\n{note}\r\n")), "{cat}");
    let ls = q.command(&mut keyboard, "ls mem:DOCS", "program ls ended");
    assert!(
        !ls.contains("SECRET") && ls.contains("[ls] NOTE.TXT"),
        "{ls}"
    );
    let echo = q.command(&mut keyboard, "echo hello   there", "program echo ended");
    assert!(echo.contains("\r\n[echo] hello   there\r\n"), "{echo}");
    // Without a card, and wrong lines, the shell says why.
    let none = q.command(&mut keyboard, "ls card:", PROMPT);
    assert!(none.contains("ls: no such disk here"), "{none}");
    let folder = q.command(&mut keyboard, "cat mem:DOCS", PROMPT);
    assert!(
        folder.contains("cat: that is a folder, not a file"),
        "{folder}"
    );
    let missing = q.command(&mut keyboard, "cat mem:NOPE.TXT", PROMPT);
    assert!(missing.contains("cat: not found"), "{missing}");
    let unknown = q.command(&mut keyboard, "rm mem:HELLO.TXT", PROMPT);
    assert!(unknown.contains("unknown command: rm"), "{unknown}");
    // The program list: names, no addresses (D97).
    let ps = q.command(&mut keyboard, "ps", "program ps ended");
    for name in ["  fs ", "  shell ", "  ps "] {
        assert!(ps.contains(name), "{name}\n{ps}");
    }
    assert!(!ps.contains("0x"), "{ps}");
    // Waiting programs are woken, not checking in a loop (D101): three idle
    // seconds cost the shell and the file system almost nothing.
    thread::sleep(Duration::from_secs(3));
    let later = q.command(&mut keyboard, "ps", "program ps ended");
    for name in ["fs", "shell"] {
        let used = cpu_ms(&later, name) - cpu_ms(&ps, name);
        assert!(
            used <= 30,
            "{name} used {used} ms while idle\n{ps}\n{later}"
        );
    }

    // The firmware (here QEMU's) holds the other cores outside the kernel.
    let pcs = q.core_positions();
    assert!(pcs[1..].iter().all(|&pc| pc < 0x8_0000), "{pcs:x?}");

    assert_eq!(k.semihosting_calls(), 0, "debug exit in a release kernel");
    let image = fs::read(&k.image).unwrap();
    for detail in ["syndrome", "KERNEL PANIC:"] {
        let found = image.windows(detail.len()).any(|w| w == detail.as_bytes());
        assert!(!found, "{detail:?} in a release kernel");
    }
}

#[test]
fn the_release_kernel_boots_on_a_pi_4_and_stops() {
    let k = Kernel::build("pi4", &["--release", "--features", "pi4"]);
    let mut q = Qemu::boot("raspi4b", &k.image);
    q.wait_for_output("no interrupts on this board yet, stopping");
    assert!(q.output().contains("Raspberry Pi 4, privilege level: EL1"));
    q.assert_stopped(0..1, &k);
    assert_eq!(k.semihosting_calls(), 0, "debug exit in a release kernel");
}

#[test]
fn typed_keys_echo_but_control_codes_do_not() {
    let k = Kernel::build("typing", &[]);
    let q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output(PROMPT);
    let before = q.output().len();
    let mut keyboard = q.keyboard();
    // ESC [2J would clear the screen of whoever is watching.
    keyboard.write_all(b"hello\x1b[2J\x00\xff!").unwrap();
    q.wait_for_output_after(before, "!");
    assert_eq!(&q.output()[before..], "hello!");
    let said = q.command(&mut keyboard, "", PROMPT);
    assert!(said.contains("unknown command: hello!"), "{said}");
}

#[test]
fn a_flood_of_input_cannot_crash_or_stall_the_kernel() {
    let k = Kernel::build("flood", &[]);
    let q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output(PROMPT);
    let mut keyboard = q.keyboard();
    // Every byte value, 256 KB of it. QEMU takes bytes only as fast as the
    // kernel reads them, so a stalled kernel fails the write.
    // WHY: a set amount rather than a set time: with other tests running,
    // QEMU gets less of the Mac and takes less in the same time.
    keyboard.set_write_timeout(Some(TIMEOUT)).unwrap();
    let junk: Vec<u8> = (0..=255).cycle().take(1 << 18).collect();
    keyboard
        .write_all(&junk)
        .expect("the kernel stopped taking input");
    // Hung up for good: QEMU takes one connection at a time.
    keyboard.shutdown(std::net::Shutdown::Both).unwrap();

    let mut keyboard = q.keyboard();
    let start = Instant::now();
    while !q.output().contains("[echo] still alive") {
        assert!(start.elapsed() < TIMEOUT, "no answer after the flood");
        // Retried, because the buffer may still be full the first time.
        keyboard.write_all(b"\recho still alive\r").unwrap();
        thread::sleep(Duration::from_millis(200));
    }
    let output = q.output();
    assert!(!output.contains("KERNEL"), "crashed");
    // Input is held in QEMU while the buffer is full, not dropped (D101).
    assert!(!output.contains("[lost "), "input was dropped");
    // Backspace only moves the cursor back.
    let clean = |b: u8| matches!(b, b'\r' | b'\n' | 0x08 | b' '..=b'~');
    assert!(output.bytes().all(clean), "control codes got out");
}

/// The processor time `ps` shows for the program called `name`.
fn cpu_ms(ps: &str, name: &str) -> u64 {
    let line = ps
        .lines()
        .find(|l| l.split_whitespace().nth(2) == Some(name))
        .unwrap_or_else(|| panic!("no {name} in\n{ps}"));
    let words: Vec<&str> = line.split_whitespace().collect();
    words[words.len() - 2].parse().unwrap()
}

/// The shell stops a command on Ctrl-C (D98), and a command cannot reach
/// the keyboard or anything else it was not given (D94 to D97).
#[test]
fn ctrl_c_stops_a_command_and_commands_cannot_reach_the_keyboard() {
    let k = Kernel::build("shell", &["--features", "test-shell"]);
    let q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output(PROMPT);
    let mut keyboard = q.keyboard();
    let before = q.output().len();
    keyboard.write_all(b"spin\r").unwrap();
    q.wait_for_output_after(before, "spin\r\n");
    thread::sleep(Duration::from_millis(500));
    // Keys typed while it runs are not for the next line.
    keyboard.write_all(b"ps\r").unwrap();
    thread::sleep(Duration::from_millis(200));
    assert!(!q.output()[before..].contains("program spin ended"));
    let stopped = q.command(&mut keyboard, "\x03", "program spin ended");
    assert!(
        stopped.contains("^C\r\nprogram spin ended: stopped by its starter\r\n"),
        "{stopped}"
    );
    assert!(!q.output()[before..].contains("program ps ended"));

    let attacks = q.command(
        &mut keyboard,
        "shell_attacks hello there",
        "program shell_attacks ended",
    );
    assert!(
        attacks.contains("program shell_attacks ended: exited with code 0"),
        "{attacks}"
    );
    // Nothing it started is left running.
    let ps = q.command(&mut keyboard, "ps", "program ps ended");
    assert!(!ps.contains("spin") && !ps.contains("attacks"), "{ps}");

    // Test builds without a card serve `card:` with a file system that
    // never answers. The shell gives up after 5 s and carries on (D106).
    let start = Instant::now();
    let stuck = q.command(&mut keyboard, "ls card:", PROMPT);
    assert!(
        stuck.contains("ls: that disk's file system did not answer in time"),
        "{stuck}"
    );
    assert!(start.elapsed() >= Duration::from_secs(5), "{stuck}");
    let echo = q.command(&mut keyboard, "echo still here", "program echo ended");
    assert!(echo.contains("[echo] still here"), "{echo}");
    assert!(!q.output().contains("KERNEL"), "{}", q.output());
}

/// What is typed may be a password: once the shell drops a line, no copy
/// of it is left anywhere in memory (D94). The test kernel scans all memory
/// in use for the marker `PW7351QX`.
#[test]
fn a_dropped_line_leaves_no_copy_in_memory() {
    let k = Kernel::build("shell", &["--features", "test-shell"]);
    let q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output(PROMPT);
    q.wait_for_output("key scan: clean");
    let mut keyboard = q.keyboard();
    let before = q.output().len();
    keyboard.write_all(b"PW7351QX").unwrap();
    // Found while it is still on the line: the scan can see it.
    q.wait_for_output_after(before, "key scan: found in program memory");
    let typed = q.output().len();
    keyboard.write_all(b"\x03").unwrap();
    q.wait_for_output_after(typed, "key scan: clean");
}

/// The real shell, started without its keyboard ticket, ends at once. The
/// kernel starts it again three times, then gives up (D99).
#[test]
fn the_real_shell_is_restarted_three_times_then_given_up_on() {
    let k = Kernel::build("shell-restart", &["--features", "test-shell-restart"]);
    let q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("shell ended 3 times within a minute: not starting it again");
    let output = q.output();
    assert_eq!(
        output.matches("starting a fresh shell").count(),
        3,
        "{output}"
    );
    assert_eq!(
        output
            .matches("program shell ended: exited with code 1")
            .count(),
        4,
        "{output}"
    );
    assert!(!output.contains("KERNEL"), "{output}");
}

/// Checks that each misbehaviour gets the report it should.
fn check_faults(cases: &[(&str, &str)]) {
    for (features, kind) in cases {
        let report = crash_report(features);
        let expected = format!("KERNEL FAULT: {kind}\r\n");
        assert!(report.contains(&expected), "{features}: {report}");
        assert!(report.contains("  x30 "), "{report}");
    }
}

#[test]
fn faults_are_reported_and_stop_the_kernel() {
    check_faults(&[
        ("test-fault", "floating point in the kernel"),
        ("test-bad-address", "used memory that is not there"),
        // Reported from the emergency stack, as the normal one is gone.
        ("test-bad-stack", "used memory that is not there"),
    ]);
    assert!(crash_report("test-bad-address").contains("address   0xffffff8090000000"));
}

#[test]
fn the_kernel_cannot_change_its_code_or_run_its_data() {
    check_faults(&[
        ("test-write-code", "wrote to read-only memory"),
        ("test-write-constant", "wrote to read-only memory"),
        ("test-run-data", "tried to run something that is not code"),
    ]);
}

#[test]
fn memory_the_kernel_does_not_need_is_out_of_reach() {
    check_faults(&[
        ("test-null", "used memory that is not there"),
        ("test-dma", "used memory that is not there"),
        ("test-stack-overflow", "ran off a stack or the heap"),
        ("test-heap-overflow", "ran off a stack or the heap"),
    ]);
}

#[test]
fn kernel_memory_is_wiped_refused_and_big_enough() {
    let k = Kernel::build("memory", &["--features", "test-memory"]);
    // Junk in all memory the kernel image does not occupy, as if left over
    // from another system.
    let junk = k.image.with_extension("junk");
    let image_end = 0x8_0000 + fs::metadata(&k.image).unwrap().len();
    let from = image_end.next_multiple_of(4096);
    fs::write(&junk, vec![0xaa; (0x50_0000 - from) as usize]).unwrap();
    let loader = format!("loader,file={},addr={from:#x},force-raw=on", junk.display());
    let mut q = Qemu::boot_with("raspi3b", &k.image, &["-device".into(), loader]);
    assert_eq!(q.exit_code(), 0, "{}", q.output());
    assert_eq!(q.output().matches("ok  ").count(), 7, "{}", q.output());
}

#[test]
fn threads_share_the_processor_and_keep_out_of_each_others_way() {
    let k = Kernel::build("threads", &["--features", "test-threads"]);
    let mut q = Qemu::boot_with("raspi3b", &k.image, &instruction_clock());
    assert_eq!(q.exit_code(), 0, "{}", q.output());
    assert_eq!(q.output().matches("ok  ").count(), 9, "{}", q.output());
}

/// The thread checks' time limits measure the scheduler, so QEMU's clock
/// moves with the instructions run (D137): a host that pauses QEMU makes
/// the run slower, not the threads late. Each instruction counts 2 ns.
fn instruction_clock() -> [String; 2] {
    ["-icount".into(), "shift=1,sleep=off".into()]
}

/// The kernel's clock, set from the hardware timer, keeps real time. On the
/// host's clock, as `instruction_clock` does not follow it.
#[test]
fn the_kernel_keeps_real_time() {
    let k = Kernel::build("threads", &["--features", "test-threads"]);
    let q = Qemu::boot("raspi3b", &k.image);
    q.wait_for_output("up 1 s");
    let start = Instant::now();
    q.wait_for_output("up 4 s");
    let took = start.elapsed().as_secs_f64();
    assert!((2.5..3.5).contains(&took), "3 s took {took} s");
}

#[test]
fn a_crash_in_one_thread_stops_the_machine() {
    let report = crash_report("test-thread-panic");
    assert!(report.contains("deliberate thread crash"), "{report}");

    check_faults(&[("test-thread-overflow", "ran off a stack or the heap")]);
    let report = crash_report("test-thread-overflow");
    let number = |label: &str| {
        let hex = report.split(label).nth(1).unwrap().trim_start();
        u64::from_str_radix(&hex[2..18], 16).unwrap()
    };
    // Stopped right below its own 32 KB stack, not after running through
    // another thread's.
    let used = number("\r\nstack ") - number("  address ");
    assert!((16 << 10..48 << 10).contains(&used), "{used}: {report}");
}

fn of_all<'a>(endings: &[(&str, &'a str)], name: &str) -> Vec<&'a str> {
    endings
        .iter()
        .filter(|e| e.0 == name)
        .map(|e| e.1)
        .collect()
}

#[test]
fn hostile_programs_are_ended_and_the_kernel_carries_on() {
    let k = Kernel::build("programs", &["--features", "test-programs"]);
    // Junk in the first program memory, as if left over from another system.
    let junk = k.image.with_extension("junk");
    fs::write(&junk, vec![0xaa; 1 << 20]).unwrap();
    let loader = format!("loader,file={},addr=0x2000000,force-raw=on", junk.display());
    let card = k.image.with_extension("card");
    minios_fat::make::demo_card(&card).unwrap();
    let mut extra = vec!["-device".into(), loader];
    extra.extend(sd_card(&card));
    let mut q = Qemu::boot_with("raspi3b", &k.image, &extra);
    assert_eq!(q.exit_code(), 0, "{}", q.output());
    let output = q.output();
    assert_eq!(output.matches("ok  ").count(), 19, "{output}");
    assert!(
        output
            .contains("ok   a program that keeps crashing is restarted 3 times, then given up on")
    );
    // The files demo (D100): a folder ticket and nothing more.
    for line in [
        "[librarian] the disk holds: DOCS, SECRET, HELLO.TXT",
        "[reader] this note lives in DOCS, the only folder reader was given",
        "[reader] ../SECRET/KEY.TXT: refused, cannot climb out",
        "[reader] SECRET/KEY.TXT: not found from here",
        "program reader ended: exited with code 0",
        "program librarian ended: exited with code 0",
        "starting a fresh read_kernel",
        "read_kernel ended 3 times within a minute: not starting it again",
    ] {
        assert!(output.contains(&format!("\r\n{line}\r\n")), "{line}");
    }
    assert!(output.contains("ok   the SD card's data section is found"));
    assert!(output.contains("ok   a program file with writable code is refused"));
    // A starter's programs end before it does (D76).
    let spin_ended = output.find("program spin ended").unwrap();
    let starter_ended = output.find("program orphan_maker ended").unwrap();
    assert!(spin_ended < starter_ended, "{output}");
    let crashed = output.split("\r\n").any(|l| l.starts_with("KERNEL"));
    assert!(!crashed, "{output}");

    // How each program ended, without the debug details: before the B8
    // checks, whose random chains start a varying number of programs, and
    // in them.
    let ending = |l: &'static str| {
        let (name, why) = l.strip_prefix("program ")?.split_once(" ended: ")?;
        Some((name, why.split(" (at ").next().unwrap()))
    };
    let b8 = output.find("chains seed:").expect("no B8 checks");
    let output: &'static str = output.leak();
    let endings: Vec<(&str, &str)> = output[..b8].split("\r\n").filter_map(ending).collect();
    let b8_endings: Vec<(&str, &str)> = output[b8..].split("\r\n").filter_map(ending).collect();
    assert!(
        b8_endings.contains(&("chains", "exited with code 0")),
        "{output}"
    );
    let before_chains: Vec<(&str, &str)> = output[..b8]
        .rsplit_once("program memory is wiped")
        .unwrap()
        .1
        .split("\r\n")
        .filter_map(ending)
        .collect();
    let mut expected_b8 = vec![
        ("patient", "exited with code 0"),
        ("late_server", "exited with code 0"),
        ("hello", "exited with code 0"),
        ("chatty", "exited with code 0"),
        ("sleeper", "its starter ended"),
        ("deserter", "exited with code 0"),
        ("peek", "touched memory that is not its own"),
        ("peek", "touched memory that is not its own"),
        ("peek", "touched memory that is not its own"),
        ("secret", "exited with code 0"),
    ];
    let mut got = before_chains.clone();
    got.sort();
    expected_b8.sort();
    assert_eq!(got, expected_b8, "{output}");
    let forbidden = "used a forbidden instruction";
    // Two rounds of attacks, then four starts by the keeper (D99).
    assert_eq!(
        of_all(&endings, "read_kernel"),
        ["touched kernel memory"; 6]
    );
    let expected = [
        ("write_kernel", "touched kernel memory"),
        ("run_kernel", "tried to run kernel code"),
        ("read_nothing", "touched memory that is not its own"),
        ("write_code", "wrote to read-only memory"),
        ("run_data", "tried to run something that is not code"),
        ("run_stack", "tried to run something that is not code"),
        ("overflow_stack", "ran off its stack"),
        ("mask_interrupts", forbidden),
        ("read_system_register", forbidden),
        ("change_page_tables", forbidden),
        ("call_el2", forbidden),
        ("call_el3", forbidden),
        ("return_to_kernel", forbidden),
        ("wait_for_interrupt", forbidden),
        ("flush_caches", forbidden),
        ("zero_cache_line", forbidden),
        ("read_clock", forbidden),
        ("read_cycle_counter", forbidden),
        ("use_floating_point", "used floating point"),
        ("breakpoint", "breakpoint"),
        ("misaligned_jump", "misaligned code address"),
        ("bad_requests", "exited with code 0"),
        ("spoof", "exited with code 0"),
        ("fuzz", "exited with code 0"),
        ("no_tickets", "exited with code 0"),
        ("parent", "exited with code 0"),
        // Started by `parent`, without and with its print ticket.
        ("child_no_print", "exited with code 7"),
        ("child_print", "exited with code 8"),
        ("orphan_maker", "exited with code 0"),
        ("recycler", "exited with code 20"),
        // Every check passed: the exit code is the first that failed.
        ("fs_attacks", "exited with code 0"),
        ("stranded", "exited with code 0"),
        // It crashes on purpose, holding a caller.
        ("bad_server", "touched memory that is not its own"),
    ];
    let of = |name: &str| -> Vec<&str> {
        endings
            .iter()
            .filter(|e| e.0 == name)
            .map(|e| e.1)
            .collect()
    };
    for (name, why) in expected {
        // Two rounds of attacks.
        assert_eq!(of(name), [why, why], "{name}");
    }
    assert_eq!(of("registers"), ["exited with code 0"; 4]);
    // Two at once each round, sharing the card.
    assert_eq!(of("block_attacks"), ["exited with code 0"; 4]);
    // Started by `orphan_maker`, and ended with it. The other copy of `spin`
    // runs until the end.
    assert_eq!(of("spin"), ["its starter ended"; 2]);
    // Each round: the first copy starts seven before its borrowed memory runs
    // out, and those can start none.
    let bombs = of("bomb");
    assert_eq!(bombs.len(), 16, "{bombs:?}");
    assert_eq!(
        bombs.iter().filter(|b| **b == "exited with code 7").count(),
        2
    );
    assert_eq!(
        bombs.iter().filter(|b| **b == "exited with code 0").count(),
        14
    );
    // 64 pages, less code, stack and page tables: 52, or less if a part
    // crosses into a second table.
    let greedy: Vec<&str> = endings
        .iter()
        .filter(|e| e.0 == "greedy")
        .map(|e| e.1)
        .collect();
    assert_eq!(greedy.len(), 2);
    for why in greedy {
        let pages: u32 = why
            .strip_prefix("exited with code ")
            .unwrap()
            .parse()
            .unwrap();
        assert!((50..=52).contains(&pages), "{why}");
    }
    // 8 started by the kernel, 20 per round by `recycler`.
    assert_eq!(
        endings.iter().filter(|e| e.0 == "quiet").count(),
        8 + 2 * 20
    );
    // Run once, first: found nothing left in its memory.
    let snoop = endings.iter().filter(|e| e.0 == "snoop");
    assert_eq!(
        snoop.collect::<Vec<_>>(),
        [&("snoop", "exited with code 0")]
    );
    let naps = endings
        .iter()
        .filter(|e| *e == &("nap", "exited with code 0"));
    assert_eq!(naps.count(), 64);
    // As many as the kernel allowed at once (D125), all ended cleanly.
    let hoarders: Vec<_> = endings.iter().filter(|e| e.0 == "hoarder").collect();
    assert!(hoarders.len() >= 200, "{}", hoarders.len());
    assert!(hoarders.iter().all(|e| e.1 == "exited with code 0"));
    // Two rounds; then the quiet ones, the naps, the hoarders, snoop, the
    // files demo's two and the keeper's read_kernel.
    assert_eq!(
        endings.len(),
        2 * (expected.len() + 1 + 2 + 2 + 1 + 8 + 20)
            + 8
            + 64
            + hoarders.len()
            + 1
            + 2
            + 6
            + expected_b8.len(),
        "{output}"
    );

    // The spoofed lines are tagged, and the control sequence is gone.
    let lines: Vec<&str> = output.split("\r\n").collect();
    assert!(!lines.contains(&"KERNEL PANIC: fake"));
    assert_eq!(
        lines
            .iter()
            .filter(|l| **l == "[spoof] KERNEL PANIC: fake")
            .count(),
        2
    );
    let fake = "[spoof] ?[2Jprogram spoof ended: exited with code 0";
    assert_eq!(lines.iter().filter(|l| **l == fake).count(), 2);
    assert!(!output.contains('\x1b'));
}

#[test]
fn the_kernel_cannot_see_program_memory() {
    check_faults(&[
        // At the program's own address, as when serving it.
        ("test-peek-program", "used memory that is not there"),
        // At the kernel's address for the memory programs get.
        ("test-peek-pool", "used memory that is not there"),
    ]);
}

/// Every use of `unsafe` in the real kernel. Adding one means changing this
/// list, and first being sure there is no way without it (D59).
#[test]
fn no_new_unsafe_has_crept_in() {
    let expected = [
        // Shared by both processors.
        ("arch/lock.rs", 2),
        // B9c: a read-only view of the firmware's tables (D130).
        ("arch/memory.rs", 10),
        ("board/mmio.rs", 2),
        // The Pi.
        ("arch/aarch64/mod.rs", 18),
        ("arch/aarch64/programs.rs", 2),
        ("arch/aarch64/timer.rs", 3),
        // The PC (B9). B9b: entering a program, and reading the flags. B9c:
        // writing the IOMMU's tables out of the caches (D131), and 32-bit
        // ports for PCI devices (D130).
        ("arch/x86_64/cpu.rs", 6),
        ("arch/x86_64/descriptors.rs", 2),
        ("arch/x86_64/mod.rs", 19),
        ("arch/x86_64/programs.rs", 2),
        ("arch/x86_64/timer.rs", 1),
        ("board/pc/port.rs", 4),
    ];
    let src = root().join("kernel/src");
    let mut dirs = vec![src.clone()];
    let mut found = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let name = path.strip_prefix(&src).unwrap().display().to_string();
            // Never part of a real kernel.
            if name.ends_with(".s") || name.ends_with("/sabotage.rs") || name.ends_with("/qemu.rs")
            {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let count = text
                .lines()
                .map(|l| l.split("//").next().unwrap())
                .flat_map(|l| l.split(|c: char| !c.is_alphanumeric() && c != '_'))
                .filter(|w| *w == "unsafe")
                .count();
            if count > 0 {
                found.push((name, count));
            }
        }
    }
    found.sort();
    let mut expected = expected.map(|(n, c)| (n.to_string(), c));
    expected.sort();
    assert_eq!(found, expected);
}

#[test]
fn release_crash_reports_give_nothing_away() {
    let fault = crash_report("test-bad-address,test-release-report");
    assert!(
        fault.ends_with("\r\nKERNEL FAULT: used memory that is not there\r\nstopped\r\n"),
        "{fault}"
    );
    let panic = crash_report("test-panic,test-release-report");
    assert!(
        panic.ends_with("\r\nKERNEL PANIC\r\nstopped\r\n"),
        "{panic}"
    );
}

#[test]
fn calling_a_higher_privilege_level_stops_the_core() {
    for features in ["test-hvc", "test-smc"] {
        let k = Kernel::build(features, &["--features", features]);
        let mut q = Qemu::boot("raspi3b", &k.image);
        q.wait_for_output("EL1\r\n");
        q.assert_stopped(0..1, &k);
        assert!(!q.output().contains("SURVIVED"), "{}", q.output());
    }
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
    q.assert_stopped(1..4, &k);
    q.wait_for_output(PROMPT);
    let mut keyboard = q.keyboard();
    q.command(&mut keyboard, "echo still here", "[echo] still here");
    assert_eq!(
        q.output().matches("hello from MiniOS").count(),
        1,
        "{}",
        q.output()
    );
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
    assert_eq!(q.output().matches("ok  ").count(), 9, "{}", q.output());
}

#[test]
fn interrupts_leave_every_register_intact() {
    let k = Kernel::build("registers", &["--features", "test-registers"]);
    let mut q = Qemu::boot("raspi3b", &k.image);
    assert_eq!(q.exit_code(), 0, "{}", q.output());
}

#[test]
fn a_crash_prints_the_error_and_stops_for_good() {
    let report = crash_report("test-panic");
    assert!(report.contains("KERNEL PANIC: "), "{report}");
    assert!(report.contains("deliberate test crash"), "{report}");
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

/// Programs need `unsafe` only in the runtime's request module (D88). The
/// ones that are not attacks forbid it, as does the disk reader.
#[test]
fn programs_and_the_disk_reader_forbid_unsafe() {
    for file in [
        "user/fs/src/main.rs",
        "user/librarian/src/main.rs",
        "user/reader/src/main.rs",
        "user/shell/src/main.rs",
        "user/commands/src/lib.rs",
        "user/commands/src/bin/ls.rs",
        "user/commands/src/bin/cat.rs",
        "user/commands/src/bin/ps.rs",
        "user/commands/src/bin/echo.rs",
        "minios-fat/src/lib.rs",
    ] {
        let text = fs::read_to_string(root().join(file)).unwrap();
        assert!(text.contains("#![forbid(unsafe_code)]"), "{file}");
    }
    let runtime = fs::read_to_string(root().join("user/runtime/src/lib.rs")).unwrap();
    assert_eq!(
        runtime.matches("unsafe {").count(),
        2,
        "new unsafe in the runtime"
    );
}

#[test]
fn the_sd_card_is_read_and_bad_cards_change_nothing_else() {
    use minios_fat::make::{self, BOOT_START, CARD_BYTES, DATA_START, FAT32, SECTION};
    let k = Kernel::build("pi3", &["--release"]);
    let card_blocks = (CARD_BYTES / 512) as u32;
    let boot = make::image(SECTION, &[("CONFIG.TXT", b"kernel=kernel8.img\n")]);
    let data = make::image(SECTION, &[("DOCS/NOTE.TXT", b"on a bad card\n")]);
    let good = [(FAT32, BOOT_START, SECTION), (FAT32, DATA_START, SECTION)];
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    let mut random = |bytes: &mut [u8]| {
        for b in bytes {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = x as u8;
        }
    };
    let mut garbage = data.clone();
    random(&mut garbage);
    // A real start block, then damaged tables and folders.
    let mut damaged = data.clone();
    random(&mut damaged[512..]);
    let mut bad_flag = make::partition_table(&good);
    bad_flag[446 + 16] = 0x12;

    let reading = "SD card: reading its data section (2048 blocks from block 4096)";
    // Name, partition table, data section, card size, lines expected.
    type Case<'a> = (&'a str, [u8; 512], &'a [u8], u64, Vec<&'a str>);
    let cases: Vec<Case> = vec![
        (
            "old",
            make::partition_table(&good),
            &data,
            1 << 30,
            vec!["SD card: not used: an old card, before SDHC"],
        ),
        (
            "blank",
            [0; 512],
            &data,
            CARD_BYTES,
            vec!["SD card: not used: no partition table"],
        ),
        (
            "flag",
            bad_flag,
            &data,
            CARD_BYTES,
            vec!["SD card: not used: a damaged partition table"],
        ),
        (
            "nodata",
            make::partition_table(&good[..1]),
            &data,
            CARD_BYTES,
            vec!["SD card: not used: no data section"],
        ),
        (
            "linux",
            make::partition_table(&[good[0], (0x83, DATA_START, SECTION)]),
            &data,
            CARD_BYTES,
            vec!["SD card: not used: the data section is not FAT32"],
        ),
        (
            "overlap",
            make::partition_table(&[good[0], (FAT32, BOOT_START + 100, SECTION)]),
            &data,
            CARD_BYTES,
            vec!["SD card: not used: the data section overlaps another"],
        ),
        (
            "outside",
            make::partition_table(&[good[0], (FAT32, card_blocks - 10, SECTION)]),
            &data,
            CARD_BYTES,
            vec!["SD card: not used: the data section is outside the card"],
        ),
        (
            "garbage",
            make::partition_table(&good),
            &garbage,
            CARD_BYTES,
            vec![
                reading,
                // The card's file system could make nothing of it.
                "program fs ended: exited with code 2",
                "ls: that disk's file system has ended",
            ],
        ),
        (
            "damaged",
            make::partition_table(&good),
            &damaged,
            CARD_BYTES,
            vec![reading],
        ),
    ];
    // One at a time: many QEMUs at once slow the other tests down enough to
    // fail them.
    for (name, table, section, size, lines) in &cases {
        let card = k.image.with_extension(format!("{name}.card"));
        make::write_card(&card, table, &[(BOOT_START, &boot), (DATA_START, section)]).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&card)
            .unwrap()
            .set_len(*size)
            .unwrap();
        let q = Qemu::boot_with("raspi3b", &k.image, &sd_card(&card));
        q.wait_for_output(PROMPT);
        let mut keyboard = q.keyboard();
        // The memory disk works whatever the card does (D89).
        q.command(&mut keyboard, "cat mem:DOCS/NOTE.TXT", "program cat ended");
        q.command(&mut keyboard, "ls card:", PROMPT);
        let output = q.output();
        let memory = "[cat] this note lives in DOCS, the only folder reader was given";
        for line in lines.iter().chain([&memory]) {
            assert!(
                output.contains(&format!("\r\n{line}\r\n")),
                "{name}: {line}\n{output}"
            );
        }
        assert!(!output.contains("KERNEL"), "{name}\n{output}");
        // The boot section is never listed.
        assert!(!output.contains("CONFIG"), "{name}\n{output}");
    }

    // The demo card: its data section, read through its own file system.
    let card = k.image.with_extension("demo.card");
    make::demo_card(&card).unwrap();
    let q = Qemu::boot_with("raspi3b", &k.image, &sd_card(&card));
    q.wait_for_output(PROMPT);
    let mut keyboard = q.keyboard();
    q.command(&mut keyboard, "ls card:", "program ls ended");
    q.command(&mut keyboard, "cat card:DOCS/NOTE.TXT", "program cat ended");
    q.command(
        &mut keyboard,
        "cat card:SECRET/KEY.TXT",
        "program cat ended",
    );
    let output = q.output();
    for line in [
        reading,
        "[ls] DOCS/",
        "[ls] SECRET/",
        "[ls] README.TXT          21 bytes",
        "[cat] this note lives on the SD card, in DOCS",
    ] {
        assert!(
            output.contains(&format!("\r\n{line}\r\n")),
            "{line}\n{output}"
        );
    }
    assert!(!output.contains("CONFIG"), "{output}");
}
