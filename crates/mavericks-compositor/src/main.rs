mod backend;
mod handlers;
mod input;
mod state;

use std::path::PathBuf;

use mavericks_session_broker::HandoffStore;
use mavericks_wm::OptionABackdrop;
use tracing_subscriber::EnvFilter;

use crate::backend::winit::{WinitRunConfig, run_nested_winit};

#[derive(Debug, Default, PartialEq, Eq)]
struct CliOptions {
    handoff_state: Option<PathBuf>,
    greeter_mode: bool,
    startup_cmd: Option<String>,
    show_help: bool,
}

fn parse_cli_args<I>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CliOptions::default();
    let mut iter = args.into_iter().skip(1);

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => opts.show_help = true,
            "--greeter" => opts.greeter_mode = true,
            "--handoff-state" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "--handoff-state requires a file path".to_string())?;
                opts.handoff_state = Some(PathBuf::from(path));
            }
            "--startup" => {
                let cmd = iter
                    .next()
                    .ok_or_else(|| "--startup requires a command string".to_string())?;
                opts.startup_cmd = Some(cmd);
            }
            other => {
                return Err(format!("unknown option: {other}"));
            }
        }
    }

    Ok(opts)
}

fn print_usage() {
    println!(
        "mavericks-compositor — Smithay 0.7 compositor for Mavericks\n\
         \n\
         USAGE:\n\
         \tmavericks-compositor [OPTIONS]\n\
         \n\
         OPTIONS:\n\
         \t--handoff-state <PATH>   Load Option A HandoffState v1 JSON backdrop\n\
         \t--greeter                Run in greeter compositor mode\n\
         \t--startup <CMD>          Spawn a Wayland client after socket bind\n\
         \t-h, --help               Print this help message"
    );
}

fn resolve_backdrop(handoff_path: Option<&PathBuf>) -> OptionABackdrop {
    if let Some(path) = handoff_path {
        return OptionABackdrop::load_from_path_or_default(path);
    }
    match HandoffStore::from_runtime_dir() {
        Ok(store) => OptionABackdrop::load_from_store_or_default(&store),
        Err(_) => OptionABackdrop::default_dark(),
    }
}

fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let opts = match parse_cli_args(std::env::args()) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("error: {err}");
            print_usage();
            std::process::exit(2);
        }
    };

    if opts.show_help {
        print_usage();
        return;
    }

    let backdrop = resolve_backdrop(opts.handoff_state.as_ref());
    if let Err(err) = run_nested_winit(WinitRunConfig {
        backdrop,
        greeter_mode: opts.greeter_mode,
        startup_cmd: opts.startup_cmd,
    }) {
        eprintln!("compositor exited with error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::parse_cli_args;
    use std::path::PathBuf;

    #[test]
    fn parses_nested_cli_flags() {
        let opts = parse_cli_args([
            "mavericks-compositor".to_string(),
            "--greeter".to_string(),
            "--handoff-state".to_string(),
            "/tmp/handoff.json".to_string(),
            "--startup".to_string(),
            "mavericks-greeter".to_string(),
        ])
        .expect("valid cli args should parse");

        assert!(opts.greeter_mode);
        assert_eq!(opts.handoff_state, Some(PathBuf::from("/tmp/handoff.json")));
        assert_eq!(opts.startup_cmd.as_deref(), Some("mavericks-greeter"));
    }
}
