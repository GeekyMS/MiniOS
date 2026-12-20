//! The Mac side of MiniOS: the drivers that feed time and events to
//! `minios-core`, plus the Topic 1 ownership exercises.
#![forbid(unsafe_code)]

pub mod os_executor;
pub mod ownership;
pub mod realtime;
pub mod sim;
