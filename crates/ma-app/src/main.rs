//! `media-analyzer` : voir la documentation de la crate `ma_app`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let version: &'static str = ma_app::version_line().leak();
    let cli = match ma_app::Cli::parse_with_version(version) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("démarrage du runtime : {e}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(ma_app::run(
        cli,
        &ma_app::browser::XdgOpen::new(),
        &*ma_app::notify::from_env(),
    ))
}
