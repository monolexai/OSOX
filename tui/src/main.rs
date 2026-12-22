#![forbid(unsafe_code)]

use std::env;
use std::process;

fn standalone_ox(args: &[String]) -> bool {
    if args.first().is_some_and(|flag| flag == "--oxv0") {
        return false;
    }
    if env::var_os("OXV1_HOST_SOCKET").is_some_and(|value| !value.is_empty()) {
        return false;
    }
    if env::var_os("OX_SIDEBAR_FIXTURE").is_some_and(|value| !value.is_empty()) {
        return false;
    }
    env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(|stem| stem.eq_ignore_ascii_case("ox"))
        })
        .unwrap_or(false)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let code = if standalone_ox(&args) {
        ox_tui::run_v0(&args)
    } else {
        ox_tui::run(&args)
    };
    process::exit(code);
}
