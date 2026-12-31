//! Writes the PC's disk image (D126) with the given loader where the
//! firmware looks for one.
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [loader, path] = args.as_slice() else {
        eprintln!("usage: make-pc-disk <loader.efi> <image file>");
        std::process::exit(2);
    };
    let written = std::fs::read(loader).and_then(|loader| {
        minios_fat::make::pc_disk(
            std::path::Path::new(path),
            &[("EFI/BOOT/BOOTX64.EFI", &loader)],
            minios_fat::make::PC_DATA_FILES,
        )
    });
    if let Err(why) = written {
        eprintln!("cannot write the disk: {why}");
        std::process::exit(1);
    }
}
