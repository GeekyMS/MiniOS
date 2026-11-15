// The `minios` library crate. Every binary (`main.rs`, and later
// `src/bin/*.rs`) depends on this crate the same way it would depend on
// any external crate — by name (`minios::...`), not by `crate::...`,
// because each binary is its own crate root.
pub mod manager;
pub mod ownership;
pub mod process;
pub mod process_table;
pub mod ready_queue;
pub mod scheduler;
pub mod sim;
pub mod stats;
