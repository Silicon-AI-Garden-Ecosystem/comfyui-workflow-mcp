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

use std::process::ExitCode;

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("failed to start the tokio runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(startup::run())
}
