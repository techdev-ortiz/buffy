#[tokio::main]
async fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let code = buffy::cli::main_entry(args).await;
    std::process::exit(code);
}
