//! Viewer state and interaction, independent of the UI toolkit.
//!
//! The GPUI shell only shows the image produced by [`Viewer::compose`] and
//! forwards input in *device pixels*. Everything that decides what is on
//! screen or what an input does lives here, so it can be unit-tested and
//! visually regression tested without a window, and the shell's look can be
//! replaced without touching behaviour.

pub mod atlas;
pub mod backdrop;
pub mod cifti;
pub mod colormaps;
pub mod commands;
pub mod compute;
mod conflicts;
pub mod corr;
pub mod cortex;
pub mod coverage;
pub mod depth;
pub mod dicom;
pub mod dots;
pub mod dots3d;
pub mod drafts;
pub mod ease;
mod edit;
pub mod export;
pub mod fileinfo;
pub mod files;
pub mod i18n;
mod labels;
pub mod laid;
mod layout;
pub mod meshes;
pub mod look3d;
pub mod mesh_export;
pub mod morph;
pub mod roi_table;
pub mod surface_roi;
pub mod names;
pub mod motion;
mod notes;
mod oblique;
pub mod open;
pub mod overlays;
pub mod peek;
mod qc;
pub mod quick;
pub mod recent;
pub mod recipe;
pub mod rhythm;
pub mod series;
pub mod solo3d;
pub mod space;
pub mod source3d;
pub mod compare;
pub mod config;
pub mod ctl;
pub mod ctl_wire;
pub mod knife;
pub mod local_notes;
pub mod known;
mod session;
pub mod share;
pub mod subjects;
mod surface;
pub mod surfroute;
pub mod surfstats;
pub mod tables;
pub mod testkit;
pub mod timecourse;
mod tools;
pub mod vdb;
pub mod view3d;
mod viewer;
pub mod volume3d;
pub mod volumes;
pub mod watch;
pub mod window;
pub mod wordmark;

pub use conflicts::{CONFLICT_COLOR, ConflictGroup};
pub use edit::{BrushKind, EditSettings, FILL_LIMIT_3D, Mods, Tool};
pub use labels::{forms_for, label_table_path};
pub use layout::{Arrangement, BACKGROUND, Layout, MainView, Rect, chrome};
pub use notes::{NOTE_DONE, NOTE_OPEN, ago, now_secs};
pub use qc::{CURVATURE, Coloring, NO_VALUE, THICKNESS_MM, describe_issue};
pub use session::{
    ChangedServer, Knock, KnownServer, Link, Session, SessionOptions, ThisDevice, forget_server,
    forget_collaboration, known_server_list, this_device,
};
pub use surface::{Pinched, SURFACE_BACKGROUND, SURFACE_ZOOM_STEPS, Surface};
pub use vb_mesh::LabelSet;
pub use vb_mesh::{Issue, IssueKind, Topology};
pub use vb_seg::Resolution;
pub use vb_seg::{LabelDef, LabelInfo, LabelTable};
pub use vb_seg::{Note, NoteDef, OpId};
pub use viewer::{Button, PairOwn, Peer, Viewer, auto_window, peer_color};
