use std::ffi::c_int;

/// Entry point invoked by the bundled Windows `idrive.exe` launcher.
///
/// Reads UTF-16 command-line arguments directly via `std::env::args_os()` and
/// preserves the Windows 8 MiB main-thread stack via `idrive::main_entry_status()`.
#[unsafe(no_mangle)]
pub extern "C" fn iris_drive_cli_main_os() -> c_int {
    idrive::mark_bundled_runtime();
    if let Ok(code) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(idrive::main_entry_status))
    {
        c_int::from(code)
    } else {
        eprintln!("error: idrive panicked");
        1
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_cli_runs_version_in_process() {
        assert_eq!(idrive::run_cli_status_from_args(["idrive", "--version"]), 0);
        assert_eq!(
            idrive::run_cli_status_from_args(["idrive", "--definitely-not-a-flag"]),
            2
        );
    }
}
