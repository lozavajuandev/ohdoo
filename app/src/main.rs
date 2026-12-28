#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some_and(|word| word == "mcp") {
        return ohdoo_app::relay();
    }
    ohdoo_app::run();
    ExitCode::SUCCESS
}
