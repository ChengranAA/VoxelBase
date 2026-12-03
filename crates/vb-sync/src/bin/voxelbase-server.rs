//! VoxelBase collaboration server.
//!
//! `voxelbase-server [--listen ADDR] [--data DIR] [--key FILE]`
//!
//! Relays segmentation ops between everyone who opened the same data and
//! stores them (in DIR, if given) so late joiners and restarts see the full
//! history. It never receives image data.
//!
//! It listens on one port number twice: QUIC on UDP and TLS on TCP. Its
//! device key (FILE, default `DIR/server.key`, made on first start) is what
//! clients pin; its fingerprint and six-digit code are printed at start.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut listen = "0.0.0.0:7878".to_string();
    let mut data: Option<PathBuf> = None;
    let mut key_file: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--listen" => listen = args.next().unwrap_or_default(),
            "--data" => data = args.next().map(PathBuf::from),
            "--key" => key_file = args.next().map(PathBuf::from),
            "-h" | "--help" => {
                eprintln!(
                    "usage: voxelbase-server [--listen ADDR (default 0.0.0.0:7878)] [--data DIR] [--key FILE]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let key_file = key_file.unwrap_or_else(|| {
        data.clone()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("server.key")
    });
    let key = match vb_sync::DeviceKey::load_or_create(&key_file) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("error: key {}: {e}", key_file.display());
            return ExitCode::FAILURE;
        }
    };
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = rt.block_on(async {
        let listener = vb_sync::transport::Listener::bind(&listen, &key).await?;
        eprintln!(
            "voxelbase-server listening on vb://{} (QUIC/UDP and TLS/TCP; key {}, code {}; op log: {})",
            listener.addr,
            vb_sync::identity::fingerprint(&key.public()),
            vb_sync::identity::server_code(&key.public()),
            data.as_ref()
                .map_or("memory only".into(), |d| d.display().to_string())
        );
        vb_sync::server::serve(listener, data, None, async {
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
