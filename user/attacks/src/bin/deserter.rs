//! Starts `sleeper`, which sleeps for ever, then ends without waiting for
//! it. Holds ticket 0: start `sleeper`. Its child must end with it (D76),
//! woken at once rather than noticed later (D101).
#![no_std]
#![no_main]

minios_user::main!(main);

fn main() -> u64 {
    if minios_user::start(0, 64 << 10, 0).is_err() {
        return 1;
    }
    minios_user::sleep(50);
    0
}
