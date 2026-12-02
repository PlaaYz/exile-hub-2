//! Prints every parsed event as JSON.
//!   cargo run -p eh2-core --example tail                 follow the log live
//!   cargo run -p eh2-core --example tail -- --replay     whole file once, then exit
//!   ... -- [--replay] <game folder or Client.txt>
use eh2_core::{paths, LogTailer, DEFAULT_TICK};
use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let replay = args.iter().any(|a| a == "--replay");
    let user = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from);
    let Some(path) = paths::find_client_log(user.as_deref()) else {
        eprintln!("Client.txt do Path of Exile 2 não encontrado. Passe o caminho: cargo run -p eh2-core --example tail -- <pasta do jogo>");
        std::process::exit(1);
    };
    eprintln!("lendo {}", path.display());
    let mut tailer = if replay { LogTailer::open_from_start(&path) } else { LogTailer::open_at_end(&path) };
    loop {
        for r in tailer.poll_records()? {
            println!("{}", serde_json::to_string(&r).expect("records always serialize"));
        }
        if replay {
            return Ok(());
        }
        std::thread::sleep(DEFAULT_TICK);
    }
}
