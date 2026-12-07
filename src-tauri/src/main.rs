// Prevents additional console window on Windows in release
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Child process of the course index (R7): a PDF's text, then exit.
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if args.len() == 3 && args[1] == adrian_lm_lib::PDF_EXTRACT_ARG {
        std::process::exit(adrian_lm_lib::pdf_extract_main(std::path::Path::new(&args[2])));
    }
    adrian_lm_lib::run();
}
