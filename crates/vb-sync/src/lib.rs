//! Collaborative segmentation over encrypted connections (QUIC, or TLS on TCP).
//!
//! * [`protocol`]: messages; strokes travel as x-runs
//! * [`server`]: rooms keyed by data content, author ids, op log (optionally
//!   persisted), history replay, cursor relay
//! * [`client`]: offline-first client: reconnects, catches up by version
//!   vector, resends unacknowledged ops
//! * [`journal`]: local log so offline edits survive restarts
//! * [`room_id`]: content hash that decides who shares a room
//! * [`identity`]: device keys, author ids, the six-digit pairing code
//! * [`tls`], [`transport`]: TLS 1.3 with device keys, over QUIC or TCP
//!
//! Convergence comes from the segmentation model itself (`vb-seg`:
//! per-voxel last-writer-wins on Lamport ids), so the server needs no
//! ordering guarantees beyond delivering every op to everyone.

pub mod client;
pub mod discovery;
pub mod identity;
pub mod image;
pub mod journal;
pub mod protocol;
pub mod server;
pub mod tls;
pub mod transport;

pub use client::{ClientOptions, Event, SyncClient, SyncError};
pub use identity::{DeviceKey, KeyPlace, PublicKey};
pub use journal::{Journal, Restored, random_author};
pub use image::{Offer, RemoteImage};
pub use protocol::{EntryWire, ImageWire, InkWire, PeerInfo, Role, ScopeWire, ViewWire};
pub use server::ServerHandle;

use vb_core::{BrickGrid, BrickSource, LabelSource};

fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Room for a dataset: a hash of the image (geometry and its coarsest
/// pyramid level, which every voxel contributes to) and of the initial
/// labels. Two people get the same room only if they opened the same data.
pub fn room_id(image: &dyn BrickSource, labels: &dyn LabelSource) -> String {
    let mut h = 0xcbf29ce484222325u64;
    let dims = image.base_dims();
    for d in dims.0 {
        h = fnv(&d.to_le_bytes(), h);
    }
    for row in image.base_affine().0 {
        for v in row {
            h = fnv(&(v as f32).to_le_bytes(), h);
        }
    }
    let top = image.level_count() - 1;
    let g = BrickGrid::new(vb_core::level_dims(dims, top));
    for i in 0..g.brick_count() {
        let c = vb_core::BrickCoord([
            (i % g.bricks[0] as usize) as u32,
            ((i / g.bricks[0] as usize) % g.bricks[1] as usize) as u32,
            (i / (g.bricks[0] * g.bricks[1]) as usize) as u32,
        ]);
        for v in image.brick(top, c).iter() {
            h = fnv(&v.to_le_bytes(), h);
        }
    }
    let lg = BrickGrid::new(labels.dims());
    let mut buf = vec![0u16; vb_core::BRICK_VOXELS];
    for i in 0..lg.brick_count() {
        let c = vb_core::BrickCoord([
            (i % lg.bricks[0] as usize) as u32,
            ((i / lg.bricks[0] as usize) % lg.bricks[1] as usize) as u32,
            (i / (lg.bricks[0] * lg.bricks[1]) as usize) as u32,
        ]);
        if labels.known_empty(c) {
            continue;
        }
        labels.copy_brick(c, &mut buf);
        if buf.iter().any(|&l| l != 0) {
            h = fnv(&(i as u64).to_le_bytes(), h);
            for l in &buf {
                h = fnv(&l.to_le_bytes(), h);
            }
        }
    }
    format!("{h:016x}")
}
