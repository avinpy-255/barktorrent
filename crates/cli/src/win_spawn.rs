//! Windows-specific detached daemon process spawner (`SEC-13`).
//!
//! Rust's `std::process::Command::spawn()` on Windows passes `bInheritHandles = TRUE`
//! to `CreateProcessW`, causing detached background processes to inherit the caller's
//! stdout/stderr pipe handles (which blocks `Command::output()` and scripts waiting on EOF).
//! Using `CreateProcessW` directly with `bInheritHandles = FALSE` avoids leaking any handles.

#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, PROCESS_INFORMATION, STARTUPINFOW,
};

/// Spawns `exe` with `args` in a new process group and no console window,
/// inheriting zero handles from the parent process.
pub fn spawn_detached(exe: &Path, args: &[OsString]) -> io::Result<()> {
    let mut cmd_wide = build_command_line_wide(exe, args);
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();

    // SAFETY: `cmd_wide` is a valid mutable NUL-terminated UTF-16 buffer for `lpCommandLine`;
    // `si` has `cb` initialized to `size_of::<STARTUPINFOW>()`; `pi` is out-initialized;
    // `bInheritHandles = 0` ensures no parent handles are inherited.
    let ok = unsafe {
        CreateProcessW(
            std::ptr::null(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };

    if ok == 0 {
        return Err(io::Error::last_os_error());
    }

    // SAFETY: `CreateProcessW` returned non-zero and populated valid thread/process handles.
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }

    Ok(())
}

fn build_command_line_wide(exe: &Path, args: &[OsString]) -> Vec<u16> {
    let mut out = Vec::<u16>::new();
    push_quoted_wide(exe.as_os_str(), &mut out);
    for arg in args {
        out.push(b' ' as u16);
        push_quoted_wide(arg, &mut out);
    }
    out.push(0);
    out
}

/// Encodes an argument using Windows `CommandLineToArgvW` quoting rules into UTF-16.
fn push_quoted_wide(arg: &OsStr, out: &mut Vec<u16>) {
    let units: Vec<u16> = arg.encode_wide().collect();
    let needs_quotes =
        units.is_empty() || units.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16);
    if !needs_quotes {
        out.extend_from_slice(&units);
        return;
    }

    out.push(b'"' as u16);
    let mut backslashes = 0usize;
    for c in units {
        if c == b'\\' as u16 {
            backslashes += 1;
        } else if c == b'"' as u16 {
            for _ in 0..(backslashes * 2 + 1) {
                out.push(b'\\' as u16);
            }
            backslashes = 0;
            out.push(b'"' as u16);
        } else {
            for _ in 0..backslashes {
                out.push(b'\\' as u16);
            }
            backslashes = 0;
            out.push(c);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push(b'\\' as u16);
    }
    out.push(b'"' as u16);
}
