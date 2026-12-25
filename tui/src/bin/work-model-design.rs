fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match ox_tui::work_model_design::run(&args) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("work-model-design: {error}");
            std::process::exit(2);
        }
    }
}
