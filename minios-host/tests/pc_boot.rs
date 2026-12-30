//! Builds the PC kernel and its UEFI loader and boots them in QEMU's PC
//! (B9a and B9b, D110 to D123). Needs `qemu-system-x86_64` with its UEFI firmware,
//! and the `x86_64-unknown-none` and `x86_64-unknown-uefi` targets.
use std::fs;
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const KERNEL_TARGET: &str = "x86_64-unknown-none";
const LOADER_TARGET: &str = "x86_64-unknown-uefi";
const TIMEOUT: Duration = Duration::from_secs(60);
const PROMPT: &str = "minios> ";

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
    /// QEMU's own controls: how the PS/2 keyboard is typed on and the
    /// screen is saved. It takes one connection at a time, so one is kept.
    monitor: PathBuf,
    controls: OnceLock<UnixStream>,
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
        let monitor = socket.with_extension("monitor");
        let child = Command::new("qemu-system-x86_64")
            .args(["-M", "q35", "-cpu", cpu, "-m", "1G"])
            .args(["-display", "none", "-net", "none"])
            .arg("-monitor")
            .arg(format!("unix:{},server=on,wait=off", monitor.display()))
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
            monitor,
            controls: OnceLock::new(),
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

    fn controls(&self) -> &UnixStream {
        self.controls.get_or_init(|| {
            let controls = UnixStream::connect(&self.monitor).unwrap();
            let mut answers = controls.try_clone().unwrap();
            thread::spawn(move || io::copy(&mut answers, &mut io::sink()));
            controls
        })
    }

    /// Types `text` on the PS/2 keyboard, one key at a time. `^` before a
    /// letter holds Ctrl.
    fn type_keys(&self, text: &str) {
        let mut controls = self.controls();
        let mut ctrl = false;
        for c in text.chars() {
            if c == '^' {
                ctrl = true;
                continue;
            }
            let key = match c {
                'a'..='z' | '0'..='9' => c.to_string(),
                'A'..='Z' => format!("shift-{}", c.to_ascii_lowercase()),
                ' ' => "spc".into(),
                '!' => "shift-1".into(),
                ':' => "shift-semicolon".into(),
                '\r' => "ret".into(),
                '\u{8}' => "backspace".into(),
                '\u{1}' => "caps_lock".into(),
                _ => panic!("no key for {c:?}"),
            };
            let key = if std::mem::take(&mut ctrl) {
                format!("ctrl-{key}")
            } else {
                key
            };
            writeln!(controls, "sendkey {key}").unwrap();
            // WHY: QEMU queues keys, but a real typist's pace keeps this
            // like a keyboard and not a flood.
            thread::sleep(Duration::from_millis(30));
        }
    }

    /// What the screen shows, read back letter by letter against
    /// MiniOS's own font: one string per row, without trailing blanks. A
    /// cell that is no letter at all reads as `\u{fffd}`.
    fn screen(&self) -> Vec<String> {
        // WHY: next to the sockets, since the monitor cuts a name at its
        // first blank and the project's folder has one.
        let file = self.socket.with_extension("ppm");
        let _ = fs::remove_file(&file);
        writeln!(self.controls(), "screendump {}", file.display()).unwrap();
        let start = Instant::now();
        let picture = loop {
            // Complete once the size stops changing and matches its header.
            if let Ok(p) = fs::read(&file)
                && let Some(picture) = Picture::parse(&p)
            {
                break picture;
            }
            assert!(start.elapsed() < TIMEOUT, "no screen saved");
            thread::sleep(Duration::from_millis(50));
        };
        picture.text()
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
            assert!(
                self.child_running(),
                "QEMU ended without {text:?}: {:?}",
                self.kernel_output()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Types a line into the shell over the serial line, waits for `until`
    /// and then for the prompt after it, and returns what was shown
    /// meanwhile.
    fn command(&self, keyboard: &mut UnixStream, line: &str, until: &str) -> String {
        let before = self.output().len();
        keyboard.write_all(format!("{line}\r").as_bytes()).unwrap();
        let at = self.wait_for_output_after(before, until);
        let end = self.wait_for_output_after(at, PROMPT);
        self.output()[before..end].to_string()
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
        keep_if_failing(&self.serial);
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_file(&self.monitor);
        let _ = fs::remove_file(self.socket.with_extension("ppm"));
    }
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

#[path = "../../kernel/src/font.rs"]
#[allow(dead_code)]
mod font;

/// A saved screen: QEMU saves it as a PPM picture, 3 bytes a pixel.
struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn parse(file: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(file.get(..20)?).into_owned();
        let mut words = text.split_ascii_whitespace();
        assert_eq!(words.next()?, "P6");
        let width: usize = words.next()?.parse().ok()?;
        let height: usize = words.next()?.parse().ok()?;
        let max = words.next()?;
        // The header ends with one blank after the largest value.
        let header = text.find(max)? + max.len() + 1;
        let pixels = file.get(header..)?.to_vec();
        (pixels.len() == width * height * 3).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    fn lit(&self, x: usize, y: usize) -> bool {
        self.pixels[(y * self.width + x) * 3] > 0x60
    }

    fn text(&self) -> Vec<String> {
        let letters: Vec<(u8, [u8; font::HEIGHT])> =
            (b' '..=b'~').map(|b| (b, font::cell(b))).collect();
        (0..self.height / font::HEIGHT)
            .map(|row| {
                let line: String = (0..self.width / font::WIDTH)
                    .map(|column| {
                        let mut cell = [0u8; font::HEIGHT];
                        for (y, bits) in cell.iter_mut().enumerate() {
                            for x in 0..font::WIDTH {
                                if self.lit(column * font::WIDTH + x, row * font::HEIGHT + y) {
                                    *bits |= 0x80 >> x;
                                }
                            }
                        }
                        letters
                            .iter()
                            .find(|(_, c)| *c == cell)
                            .map_or('\u{fffd}', |(b, _)| char::from(*b))
                    })
                    .collect();
                line.trim_end().to_string()
            })
            .collect()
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

/// What `ps` shows as the processor time of the program called `name`.
fn cpu_ms(ps: &str, name: &str) -> u64 {
    let line = ps
        .lines()
        .find(|l| l.split_whitespace().nth(2) == Some(name))
        .unwrap_or_else(|| panic!("no {name} in\n{ps}"));
    let words: Vec<&str> = line.split_whitespace().collect();
    words[words.len() - 2].parse().unwrap()
}

/// The shell and its commands on a PC, typed over the serial line (test
/// builds read it, D122).
#[test]
fn the_pc_kernel_starts_through_uefi_into_the_shell() {
    let pc = Pc::build("typing", &[]);
    let q = Qemu::boot(&pc);
    q.wait_for_output(PROMPT);
    let output = q.kernel_output();
    for line in [
        "MiniOS loader",
        "hello from MiniOS",
        "board: PC, privilege level: ring 0",
        "[hello] hello from a program",
        "[hello] it got 8 KB more memory and used it",
        "program hello ended: exited with code 0",
        "[launcher] the intruder I started was stopped, as it should be",
        "program launcher ended: exited with code 0",
        "SD card: not used: this machine has no card reader",
        "MiniOS shell. Type help to see the commands.",
    ] {
        assert!(output.contains(&format!("{line}\r\n")), "{line}\n{output}");
    }
    // Read beyond the door: not there at all (D121).
    assert!(
        output.contains("program intruder ended: touched kernel memory (at "),
        "{output}"
    );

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
    let none = q.command(&mut keyboard, "ls card:", PROMPT);
    assert!(none.contains("ls: no such disk here"), "{none}");
    let unknown = q.command(&mut keyboard, "rm mem:HELLO.TXT", PROMPT);
    assert!(unknown.contains("unknown command: rm"), "{unknown}");
    let ps = q.command(&mut keyboard, "ps", "program ps ended");
    for name in ["  fs ", "  shell ", "  ps "] {
        assert!(ps.contains(name), "{name}\n{ps}");
    }
    assert!(!ps.contains("0x"), "{ps}");
    // Waiting programs are woken, not checking in a loop (D101).
    thread::sleep(Duration::from_secs(3));
    let later = q.command(&mut keyboard, "ps", "program ps ended");
    for name in ["fs", "shell"] {
        let used = cpu_ms(&later, name) - cpu_ms(&ps, name);
        assert!(
            used <= 30,
            "{name} used {used} ms while idle\n{ps}\n{later}"
        );
    }

    // Control codes typed are not shown.
    let before = q.output().len();
    keyboard.write_all(b"hello\x1b[2J\x00\xff!").unwrap();
    q.wait_for_output_after(before, "!");
    assert_eq!(&q.output()[before..], "hello!");
    let said = q.command(&mut keyboard, "", PROMPT);
    assert!(said.contains("unknown command: hello!"), "{said}");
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
        12,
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
    q.wait_for_output(PROMPT);
    let mut keyboard = q.keyboard();
    // Every byte value. QEMU takes bytes only as fast as the kernel reads
    // them, so a stalled kernel fails the write.
    keyboard.set_write_timeout(Some(TIMEOUT)).unwrap();
    let junk: Vec<u8> = (0..=255).cycle().take(64 << 10).collect();
    keyboard
        .write_all(&junk)
        .expect("the kernel stopped taking input");
    let start = Instant::now();
    while !q.output().contains("[echo] still alive") {
        assert!(start.elapsed() < TIMEOUT, "no answer after the flood");
        // Retried, because the buffer may still be full the first time.
        keyboard.write_all(b"\recho still alive\r").unwrap();
        thread::sleep(Duration::from_millis(200));
    }
    let output = q.kernel_output();
    assert!(!output.contains("KERNEL"), "crashed");
    assert!(!output.contains("[lost "), "input was dropped");
    let clean = |b: u8| matches!(b, b'\r' | b'\n' | 0x08 | b' '..=b'~');
    assert!(output.bytes().all(clean), "control codes got out");
}

fn of_all<'a>(endings: &[(&str, &'a str)], name: &str) -> Vec<&'a str> {
    endings
        .iter()
        .filter(|e| e.0 == name)
        .map(|e| e.1)
        .collect()
}

/// The B8 attack suite on a PC (D110, D123), with the PC's own attacks
/// added: everything only ring 0 may do.
#[test]
fn hostile_programs_are_ended_on_a_pc_and_the_kernel_carries_on() {
    let pc = Pc::build("programs", &["--features", "test-programs"]);
    // Junk in the first program memory, as if left over from another
    // system.
    let junk = pc.disk.with_extension("junk");
    fs::write(&junk, vec![0xaa; 1 << 20]).unwrap();
    let loader = format!("loader,file={},addr=0x2000000,force-raw=on", junk.display());
    let mut q = Qemu::boot_with(&pc, "max", &["-device".into(), loader]);
    assert_eq!(q.exit_code(), 0, "{}", q.kernel_output());
    let output = q.kernel_output();
    assert_eq!(output.matches("ok  ").count(), 21, "{output}");
    assert!(
        output.contains("ok   nothing of a program is left on the door stack"),
        "{output}"
    );
    for line in [
        "[librarian] the disk holds: DOCS, SECRET, HELLO.TXT",
        "[reader] this note lives in DOCS, the only folder reader was given",
        "[reader] ../SECRET/KEY.TXT: refused, cannot climb out",
        "[reader] SECRET/KEY.TXT: not found from here",
        "program reader ended: exited with code 0",
        "program librarian ended: exited with code 0",
        "starting a fresh read_kernel",
        "read_kernel ended 3 times within a minute: not starting it again",
        "ok   a PC has no card to read",
        "ok   a program's tables hold nothing of the kernel but the door",
    ] {
        assert!(output.contains(&format!("\r\n{line}\r\n")), "{line}");
    }
    let spin_ended = output.find("program spin ended").unwrap();
    let starter_ended = output.find("program orphan_maker ended").unwrap();
    assert!(spin_ended < starter_ended, "{output}");
    let crashed = output.split("\r\n").any(|l| l.starts_with("KERNEL"));
    assert!(!crashed, "{output}");

    let ending = |l: &'static str| {
        let (name, why) = l.strip_prefix("program ")?.split_once(" ended: ")?;
        Some((name, why.split(" (at ").next().unwrap()))
    };
    let b8 = output.find("chains seed:").expect("no B8 checks");
    let output: &'static str = output.leak();
    let endings: Vec<(&str, &str)> = output[..b8].split("\r\n").filter_map(ending).collect();
    let b8_endings: Vec<(&str, &str)> = output[b8..].split("\r\n").filter_map(ending).collect();
    // The door (D121): present but for the kernel only, and the rest of
    // the kernel not there at all.
    for found in [
        ("chains", "exited with code 0"),
        ("peek", "touched the door into the kernel"),
        ("peek", "touched kernel memory"),
    ] {
        assert!(b8_endings.contains(&found), "{found:?}: {output}");
    }
    let mut before_chains: Vec<(&str, &str)> = output[..b8]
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
    before_chains.sort();
    expected_b8.sort();
    assert_eq!(before_chains, expected_b8, "{output}");
    assert_eq!(
        of_all(&endings, "read_kernel"),
        ["touched kernel memory"; 6]
    );
    let forbidden = "used a forbidden instruction or address";
    let expected = [
        ("write_kernel", "touched kernel memory"),
        ("run_kernel", "tried to run kernel code"),
        ("read_nothing", "touched memory that is not its own"),
        ("write_code", "wrote to read-only memory"),
        ("run_data", "tried to run something that is not code"),
        ("run_stack", "tried to run something that is not code"),
        ("overflow_stack", "ran off its stack"),
        ("use_floating_point", "used floating point"),
        // A breakpoint is a kernel entry, which programs may not call.
        ("breakpoint", forbidden),
        ("mask_interrupts", forbidden),
        ("read_control_register", forbidden),
        ("change_page_tables", forbidden),
        ("read_msr", forbidden),
        ("use_ports", forbidden),
        ("load_interrupt_table", forbidden),
        ("read_interrupt_table", forbidden),
        ("call_hypervisor", "used a forbidden instruction"),
        ("return_to_kernel", forbidden),
        ("far_jump_to_kernel", forbidden),
        ("call_kernel_entry", forbidden),
        ("swap_kernel_registers", forbidden),
        ("wait_for_interrupt", forbidden),
        // WHY: QEMU's PC lets programs flush the caches; a real one refuses
        // (Intel's manual). Recorded in SECURITY.md, not claimed here.
        ("flush_caches", "exited with code 0"),
        ("read_clock", forbidden),
        ("read_cycle_counter", forbidden),
        ("use_vector_registers", "used a forbidden instruction"),
        ("single_step", "breakpoint"),
        ("read_outside_both_halves", forbidden),
        ("divide_by_zero", "divided by zero"),
        // The kernel stops itself if the flag ever reaches it.
        ("switch_smap_off", "exited with code 0"),
        ("bad_requests", "exited with code 0"),
        ("spoof", "exited with code 0"),
        ("fuzz", "exited with code 0"),
        ("no_tickets", "exited with code 0"),
        ("parent", "exited with code 0"),
        ("child_no_print", "exited with code 7"),
        ("child_print", "exited with code 8"),
        ("orphan_maker", "exited with code 0"),
        ("recycler", "exited with code 20"),
        ("fs_attacks", "exited with code 0"),
        ("stranded", "exited with code 0"),
        ("bad_server", "touched memory that is not its own"),
    ];
    for (name, why) in expected {
        assert_eq!(of_all(&endings, name), [why, why], "{name}");
    }
    assert_eq!(of_all(&endings, "registers"), ["exited with code 0"; 4]);
    assert_eq!(of_all(&endings, "spin"), ["its starter ended"; 2]);
    let bombs = of_all(&endings, "bomb");
    assert_eq!(bombs.len(), 16, "{bombs:?}");
    assert_eq!(
        bombs.iter().filter(|b| **b == "exited with code 7").count(),
        2
    );
    assert_eq!(
        bombs.iter().filter(|b| **b == "exited with code 0").count(),
        14
    );
    // 64 pages, less code, stack and page tables (one more level than on
    // the Pi): 51, or less if a part crosses into a second table.
    let greedy = of_all(&endings, "greedy");
    assert_eq!(greedy.len(), 2);
    for why in greedy {
        let pages: u32 = why
            .strip_prefix("exited with code ")
            .unwrap()
            .parse()
            .unwrap();
        assert!((49..=51).contains(&pages), "{why}");
    }
    assert_eq!(
        endings.iter().filter(|e| e.0 == "quiet").count(),
        8 + 2 * 20
    );
    assert_eq!(of_all(&endings, "snoop"), ["exited with code 0"]);
    assert_eq!(of_all(&endings, "nap"), ["exited with code 0"; 64]);
    // As many as the kernel allowed at once (D125), all ended cleanly.
    let hoarders = of_all(&endings, "hoarder");
    assert!(hoarders.len() >= 200, "{}", hoarders.len());
    assert!(hoarders.iter().all(|e| *e == "exited with code 0"));
    assert_eq!(
        endings.len(),
        2 * (expected.len() + 1 + 2 + 1 + 8 + 20)
            + 8
            + 64
            + hoarders.len()
            + 1
            + 2
            + 6
            + expected_b8.len(),
        "{output}"
    );

    let lines: Vec<&str> = output.split("\r\n").collect();
    assert!(!lines.contains(&"KERNEL PANIC: fake"));
    let tagged = lines.iter().filter(|l| **l == "[spoof] KERNEL PANIC: fake");
    assert_eq!(tagged.count(), 2);
    let fake = "[spoof] ?[2Jprogram spoof ended: exited with code 0";
    assert_eq!(lines.iter().filter(|l| **l == fake).count(), 2);
    assert!(!output.contains('\x1b'));
}

/// The shell stops a command on Ctrl-C (D98), and a command cannot reach
/// the keyboard or anything else it was not given (D94 to D97).
#[test]
fn ctrl_c_stops_a_command_on_a_pc_and_commands_cannot_reach_the_keyboard() {
    let pc = Pc::build("shell", &["--features", "test-shell"]);
    let q = Qemu::boot(&pc);
    q.wait_for_output(PROMPT);
    let mut keyboard = q.keyboard();
    let before = q.output().len();
    keyboard.write_all(b"spin\r").unwrap();
    q.wait_for_output_after(before, "spin\r\n");
    thread::sleep(Duration::from_millis(500));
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
    let ps = q.command(&mut keyboard, "ps", "program ps ended");
    assert!(!ps.contains("spin") && !ps.contains("attacks"), "{ps}");
    // `card:` is served by a file system that never answers (D106).
    let start = Instant::now();
    let stuck = q.command(&mut keyboard, "ls card:", PROMPT);
    assert!(
        stuck.contains("ls: that disk's file system did not answer in time"),
        "{stuck}"
    );
    assert!(start.elapsed() >= Duration::from_secs(5), "{stuck}");
    let echo = q.command(&mut keyboard, "echo still here", "program echo ended");
    assert!(echo.contains("[echo] still here"), "{echo}");
    assert!(
        !q.kernel_output().contains("KERNEL"),
        "{}",
        q.kernel_output()
    );
}

/// Once the shell drops a line, no copy of it is left anywhere in memory
/// (D94): the test kernel scans for the marker `PW7351QX`.
#[test]
fn a_dropped_line_leaves_no_copy_in_pc_memory() {
    let pc = Pc::build("shell", &["--features", "test-shell"]);
    let q = Qemu::boot(&pc);
    q.wait_for_output(PROMPT);
    q.wait_for_output("key scan: clean");
    let mut keyboard = q.keyboard();
    let before = q.output().len();
    keyboard.write_all(b"PW7351QX").unwrap();
    q.wait_for_output_after(before, "key scan: found in program memory");
    let typed = q.output().len();
    keyboard.write_all(b"\x03").unwrap();
    q.wait_for_output_after(typed, "key scan: clean");
}

/// The real shell, started without its keyboard ticket, ends at once: it
/// is started again three times, then given up on (D99).
#[test]
fn the_real_shell_on_a_pc_is_restarted_three_times_then_given_up_on() {
    let pc = Pc::build("shell-restart", &["--features", "test-shell-restart"]);
    let q = Qemu::boot(&pc);
    q.wait_for_output("shell ended 3 times within a minute: not starting it again");
    let output = q.kernel_output();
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

/// The kernel cannot read program memory directly: not at the program's
/// address right after serving it, nor where its frames are (D68).
#[test]
fn the_pc_kernel_cannot_see_program_memory() {
    check_faults(&[
        ("test-peek-program", "used memory that is not there"),
        ("test-peek-pool", "used memory that is not there"),
    ]);
}

/// The loader needs `unsafe` to talk to the firmware, and only there.
/// What a person at the PC sees and types (D122): a release build, typed
/// on from the PS/2 keyboard only, and its screen read back.
#[test]
fn a_release_pc_is_typed_on_at_its_keyboard_and_shows_it_on_screen() {
    let pc = Pc::build("release-screen", &["--release"]);
    let q = Qemu::boot(&pc);
    q.wait_for_output(PROMPT);
    let output = q.kernel_output();
    assert!(output.contains("screen: 160 by 50 letters"), "{output}");
    assert!(!output.contains("keyboard: not used"), "{output}");

    // Typing on the serial line reaches nothing in a release build.
    let mut serial = q.keyboard();
    serial.write_all(b"echo from the serial line\r").unwrap();
    thread::sleep(Duration::from_secs(1));
    assert!(!q.output().contains("from the serial"), "{}", q.output());

    // Shift, Caps Lock and Backspace (one wrong letter, taken back).
    q.type_keys("echo Hi\u{1}there\u{1} !x\u{8}!\r");
    q.wait_for_output("[echo] HiTHERE !!\r\n");
    q.wait_for_output_after(q.output().rfind("[echo]").unwrap(), PROMPT);
    // Ctrl-C drops a half-typed line.
    let before = q.output().len();
    q.type_keys("ls mem^c");
    q.wait_for_output_after(before, "^C\r\n");
    q.wait_for_output_after(before, PROMPT);

    // Everything shown is on the screen too, line for line, and the prompt
    // at the end has its cursor.
    let rows = screen_shows(&q.screen(), &q.kernel_output());
    assert_eq!(rows[0], "hello from MiniOS");

    // Enough lines to scroll: the screen moves its own pixels up (D124).
    for n in 1..=12 {
        let before = q.output().len();
        q.type_keys(&format!("echo line {n}\r"));
        let at = q.wait_for_output_after(before, &format!("[echo] line {n}\r\n"));
        q.wait_for_output_after(at, PROMPT);
    }
    let rows = screen_shows(&q.screen(), &q.kernel_output());
    assert_ne!(rows[0], "hello from MiniOS", "{rows:#?}");
    assert!(rows.len() >= 25, "{rows:#?}");
}

/// Checks that the screen shows the last lines of `output`, from the top
/// down, ending on the prompt with its cursor, and blank below. Returns the
/// rows that show something.
fn screen_shows(screen: &[String], output: &str) -> Vec<String> {
    let shown: Vec<String> = output[output.find("hello from MiniOS").unwrap()..]
        .split("\r\n")
        .map(|l| {
            // As a terminal shows it: a backspace steps back over a letter.
            let mut line = String::new();
            for c in l.chars() {
                if c == '\u{8}' {
                    line.pop();
                } else {
                    line.push(c);
                }
            }
            line.trim_end().to_string()
        })
        .collect();
    let rows: Vec<String> = screen
        .iter()
        .take_while(|r| !r.is_empty())
        .cloned()
        .collect();
    assert!(
        screen[rows.len()..].iter().all(|r| r.is_empty()),
        "{screen:#?}"
    );
    let (last, earlier) = rows.split_last().unwrap();
    assert_eq!(last.as_str(), "minios> _", "{screen:#?}");
    assert_eq!(shown.last().map(String::as_str), Some("minios>"));
    let tail = &shown[shown.len() - 1 - earlier.len()..shown.len() - 1];
    assert_eq!(earlier, tail, "{screen:#?}\n{shown:#?}");
    rows
}

/// Many laptops have no PS/2 keyboard controller. Such a PC says so, does
/// not hang waiting for one, and is still used over the serial line.
#[test]
fn a_pc_without_a_ps2_keyboard_is_used_over_serial() {
    let pc = Pc::build("typing", &[]);
    let q = Qemu::boot_with(&pc, "max", &["-machine".into(), "i8042=off".into()]);
    q.wait_for_output(PROMPT);
    let output = q.kernel_output();
    assert!(
        output.contains("keyboard: not used: this machine has no PS/2 keyboard controller\r\n"),
        "{output}"
    );
    let mut serial = q.keyboard();
    let shown = q.command(&mut serial, "echo still here", "[echo] still here");
    assert!(shown.contains("exited with code 0"), "{shown}");
}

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
