// MiniOS binary entry point. The ownership examples now live in the
// `minios` library crate (see src/ownership.rs); this binary just
// demonstrates using them. Later milestones grow this into the local demo
// runner and REPL.
use minios::ownership::Process;

fn main() {
    let process = Process {
        pid: 1,
        name: String::from("compiler"),
    };

    println!("{process:?}");
}
