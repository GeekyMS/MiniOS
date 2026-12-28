//! Sleeps for ever. Holds no tickets. Started by `deserter`.
#![no_std]
#![no_main]

minios_user::main!(main);

fn main() -> u64 {
    minios_user::sleep(minios_user::FOREVER);
    1
}
