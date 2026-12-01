fn main() -> std::process::ExitCode {
    if std::env::args_os().nth(1).is_some() {
        eprintln!("Run iota without arguments and open the web UI at the address it prints.");
        return std::process::ExitCode::from(2);
    }
    iota_daemon::run()
}
