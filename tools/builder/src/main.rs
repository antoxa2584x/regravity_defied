//! regravity-builder: build ReGravity Defied for GBA / DS / 3DS / PSP from your
//! own .mrg track pack. The game sources are embedded in this executable; they're
//! extracted to a temporary work tree together with the pack, built inside the
//! official devkitPro / pspdev Docker images, and the finished ROMs are copied
//! next to the .mrg.
//!
//! Opens a window when started without arguments (double-click) or with just a
//! file dropped onto the .exe; with arguments from a terminal it's a CLI.

// A GUI-subsystem program on Windows, so double-clicking doesn't open a console;
// command-line use reattaches to the calling terminal (see `cli_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

mod cli;
mod docker;
mod engine;
mod gui;
mod mrg;

use std::path::PathBuf;
use std::process::ExitCode;

/// Whether this launch should run the command line: there are arguments and a
/// terminal to print to — inherited output handles (pipes/redirection) or a
/// parent console we can attach to. Dropping a file onto the .exe gives an
/// argument but no terminal, so that opens the window instead.
#[cfg(windows)]
fn cli_console() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n: u32) -> *mut core::ffi::c_void;
        fn AttachConsole(pid: u32) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if !h.is_null() && h as isize != -1 {
            return true;
        }
        AttachConsole(ATTACH_PARENT_PROCESS) != 0
    }
}
#[cfg(not(windows))]
fn cli_console() -> bool {
    true
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `--gui [pack.mrg]` opens the window even from a terminal.
    let force_gui = args.first().is_some_and(|a| a == "--gui");
    if force_gui {
        args.remove(0);
    }
    let only_a_file = args.len() == 1 && !args[0].starts_with('-');

    if !force_gui && !args.is_empty() && cli_console() {
        // On Windows the shell doesn't wait for a GUI-subsystem program, so start
        // the output on a fresh line under the already-printed prompt.
        if cfg!(windows) {
            println!();
        }
        return cli::main(&args);
    }

    let initial = only_a_file.then(|| PathBuf::from(&args[0]));
    if !initial.is_some() && !args.is_empty() && force_gui {
        return cli::main(&["--help".to_string()]);
    }
    match gui::run(initial) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
