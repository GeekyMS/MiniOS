//! Typed input, for the holder of the keyboard ticket only (D94). The
//! interrupt handler fills `INPUT`; this is its one reader.
use crate::arch::lock::Lock;
use crate::console::println;
use crate::interrupts::INPUT;

/// How many lost bytes have been reported so far.
// WHY: the ring allows one reader at a time. The lock keeps it so even if
// two threads ever read at once.
static READER: Lock<u32> = Lock::new(0);

/// Takes the keys typed so far, up to `out.len()`. Never waits.
pub fn take(out: &mut [u8]) -> usize {
    let (n, lost) = READER.with(|reported| {
        let mut n = 0;
        for slot in out.iter_mut() {
            let Some(byte) = INPUT.pop() else {
                break;
            };
            *slot = byte;
            n += 1;
        }
        let now = INPUT.lost();
        let lost = now.wrapping_sub(*reported);
        *reported = now;
        (n, lost)
    });
    // Outside the lock: printing may wait for the line.
    if lost != 0 {
        println!("\n[lost {lost} bytes of input]");
    }
    n
}
