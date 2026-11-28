//! VoxelBase collaboration server.
//!
//! `voxelbase-server [--listen ADDR] [--data DIR]`
//!
//! Relays segmentation ops between everyone who opened the same data and
//! stores them (in DIR, if given) so late joiners and restarts see the full
//! history. It never receives image data.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut listen = "0.0.0.0:7878".to_string();
    let mut data: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--listen" => listen = args.next().unwrap_or_default(),
            "--data" => data = args.next().map(PathBuf::from),
            "-h" | "--help" => {
                eprintln!(
                    "usage: voxelbase-server [--listen ADDR (default 0.0.0.0:7878)] [--data DIR]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind(&listen).await?;
        eprintln!(
            "voxelbase-server listening on ws://{} (op log: {})",
            listener.local_addr()?,
            data.as_ref()
                .map_or("memory only".into(), |d| d.display().to_string())
        );
        vb_sync::server::serve(listener, data, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
