//! The server is a child process of an MCP client:
//! no flags, no arguments, one fixed configuration file,
//! so every agent reads the same settings.
//! stdout carries the protocol alone,
//! logs go to stderr and to the log file.

#![warn(unreachable_pub)]

mod config;
mod core;
mod startup;
mod tool;

pub use startup::run;
