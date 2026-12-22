//! Writes the demo SD card image for `cargo kernel` (D89, D90).
fn main() {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: make-card <image file>");
        std::process::exit(2);
    };
    if let Err(why) = minios_fat::make::demo_card(std::path::Path::new(&path)) {
        eprintln!("cannot write the card: {why}");
        std::process::exit(1);
    }
}
