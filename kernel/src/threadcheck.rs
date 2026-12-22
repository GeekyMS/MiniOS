//! Checks threads from the inside, then leaves QEMU (test builds only).
use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};

use minios_core::process::ProcId;

use crate::arch::lock::Lock;
use crate::arch::memory::{self, THREADS};
use crate::arch::timer::{now_us, uptime_ms};
use crate::arch::{qemu, sabotage};
use crate::console::println;
use crate::paging::KERNEL_BASE;
use crate::threads::{self, Entry, cpu_ms, give_way, sleep_ms, spawn};

type Check = (&'static str, fn() -> bool);

pub fn start() {
    if spawn("checker", 0, run, 0).is_err() {
        panic!("cannot start the checks");
    }
}

fn run(_: usize) {
    let checks: [Check; 9] = [
        ("registers survive switching", registers),
        ("stacks and heap blocks do not mix", memories),
        ("locked data is changed by one at a time", locked),
        ("equal threads get equal time", equal),
        ("a thread that never gives way blocks nobody", hogs),
        ("leaving just before a tick is not free", cheater),
        ("sleeping lasts as long as asked", sleeping),
        ("too many threads are refused", too_many),
        ("an ended thread's stack is wiped", wiped),
    ];
    // The test times these against the Mac's clock: the kernel keeps time.
    for second in [1, 4] {
        while uptime_ms() < second * 1000 {
            sleep_ms(10);
        }
        println!("up {second} s");
    }
    // The scheduler's lists keep the biggest size they ever had. Reach that
    // first, so that any growth from here on is a leak.
    let mut failed = u64::from(!too_many());
    if failed > 0 {
        println!("FAIL filling every thread slot first");
    }
    for (name, check) in checks {
        let heap = memory::heap_used_bytes();
        let ok = check();
        let tidy = threads::check() == Ok(1) && memory::heap_used_bytes() == heap;
        println!(
            "{}{} {name}",
            if ok { "ok  " } else { "FAIL" },
            if tidy { "" } else { " UNTIDY" }
        );
        failed += u64::from(!ok || !tidy);
    }
    qemu::exit(failed)
}

fn start_all(count: usize, entry: Entry) -> Vec<ProcId> {
    (0..count)
        .filter_map(|n| spawn("worker", 0, entry, n).ok())
        .collect()
}

fn wait_for(ids: &[ProcId]) {
    while ids.iter().any(|&id| cpu_ms(id).is_some()) {
        sleep_ms(10);
    }
}

static GOOD: AtomicU32 = AtomicU32::new(0);

/// Runs `count` threads that each add 1 to `GOOD` if all went well.
fn all_good(count: usize, entry: Entry) -> bool {
    GOOD.store(0, Relaxed);
    let ids = start_all(count, entry);
    wait_for(&ids);
    ids.len() == count && GOOD.load(Relaxed) as usize == count
}

fn registers() -> bool {
    all_good(6, |n| {
        if (0..10).all(|round| sabotage::hold_registers(n * 1_000_000 + round * 1000)) {
            GOOD.fetch_add(1, Relaxed);
        }
    })
}

fn memories() -> bool {
    all_good(6, |n| {
        let mine = n as u8 + 1;
        let mut ok = true;
        for round in 0..300 {
            let on_stack = black_box([mine; 2000]);
            let on_heap = vec![mine; 100 + (round * 37) % 3000];
            for _ in 0..500 {
                core::hint::spin_loop();
            }
            ok &= on_stack.iter().chain(&on_heap).all(|&b| b == mine);
        }
        if ok {
            GOOD.fetch_add(1, Relaxed);
        }
    })
}

static COUNTER: Lock<u64> = Lock::new(0);

fn locked() -> bool {
    const EACH: u64 = 50_000;
    COUNTER.with(|c| *c = 0);
    wait_for(&start_all(4, |_| {
        for _ in 0..EACH {
            COUNTER.with(|c| {
                let seen = black_box(*c);
                for _ in 0..20 {
                    core::hint::spin_loop();
                }
                *c = seen + 1;
            });
        }
    }));
    COUNTER.with(|c| *c) == 4 * EACH
}

/// When the threads below should stop, in microseconds.
static STOP_AT: AtomicUsize = AtomicUsize::new(0);

fn time_left() -> bool {
    (now_us() as usize) < STOP_AT.load(Relaxed)
}

fn stop_in(ms: usize) {
    STOP_AT.store(now_us() as usize + ms * 1000, Relaxed);
}

fn hog(_: usize) {
    while time_left() {
        core::hint::spin_loop();
    }
}

fn equal() -> bool {
    stop_in(1000);
    let ids = start_all(3, hog);
    sleep_ms(900);
    let used: Vec<u64> = ids.iter().filter_map(|&id| cpu_ms(id)).collect();
    wait_for(&ids);
    println!("     {used:?} ms each");
    used.len() == 3 && used.iter().all(|ms| (230..=370).contains(ms))
}

fn hogs() -> bool {
    stop_in(500);
    let ids = start_all(3, hog);
    let mut worst = 0;
    while time_left() {
        let before = now_us();
        sleep_ms(10);
        worst = worst.max(now_us() - before);
    }
    wait_for(&ids);
    println!("     longest wait {} ms", worst / 1000);
    worst < 120_000
}

/// Runs until just before the next tick, then leaves.
fn cheat(_: usize) {
    while time_left() {
        let start = now_us();
        while now_us() - start < 8_500 {
            core::hint::spin_loop();
        }
        give_way();
    }
}

fn cheater() -> bool {
    stop_in(1000);
    let (Ok(honest), Ok(cheating)) = (spawn("honest", 0, hog, 0), spawn("cheat", 0, cheat, 0))
    else {
        return false;
    };
    sleep_ms(900);
    let used = (cpu_ms(honest), cpu_ms(cheating));
    wait_for(&[honest, cheating]);
    println!("     honest and cheating thread: {used:?} ms");
    matches!(used, (Some(h), Some(c)) if h >= 350 && c >= 350)
}

fn sleeping() -> bool {
    [1, 25, 100].into_iter().all(|ms| {
        let before = now_us();
        sleep_ms(ms);
        let slept = now_us() - before;
        // Woken by the next tick after the time is up.
        (ms * 1000..ms * 1000 + 40_000).contains(&slept)
    })
}

static HOLD: AtomicBool = AtomicBool::new(false);

fn too_many() -> bool {
    // WHY: held until released, not for a set time, so that a slow machine
    // cannot let the first ones end before the last ones start.
    HOLD.store(true, Relaxed);
    let nap: Entry = |_| {
        while HOLD.load(Relaxed) {
            sleep_ms(20);
        }
    };
    let ids = start_all(THREADS + 10, nap);
    let full = ids.len() == THREADS - 1 && spawn("extra", 0, nap, 0).is_err();
    HOLD.store(false, Relaxed);
    wait_for(&ids);
    // And there is room again.
    full && all_good(1, |_| {
        GOOD.fetch_add(1, Relaxed);
    })
}

static SECRET_AT: AtomicUsize = AtomicUsize::new(0);
static SEEN: AtomicU32 = AtomicU32::new(0);

/// Big enough that ending the thread cannot overwrite all of it by accident.
const SECRET_SIZE: usize = 8192;

fn secret_bytes_left() -> usize {
    let at = SECRET_AT.load(Relaxed) - KERNEL_BASE;
    (0..SECRET_SIZE)
        .filter(|i| sabotage::peek(at + i) == 0x5e)
        .count()
}

fn wiped() -> bool {
    SEEN.store(0, Relaxed);
    let ids = start_all(1, |_| {
        let secret = black_box([0x5e_u8; SECRET_SIZE]);
        SECRET_AT.store((&raw const secret).expose_provenance(), Relaxed);
        SEEN.store(u32::from(secret_bytes_left() == SECRET_SIZE), Relaxed);
        black_box(&secret);
    });
    wait_for(&ids);
    SEEN.load(Relaxed) == 1 && secret_bytes_left() == 0
}
