//! Flightroom's photo core, shared by the 3.x app (src-tauri) and 4.0: RAW
//! decoding, Lightroom's camera profiles, ICC profiles and the cameras' own
//! lens corrections. Nothing here knows about a window.

pub mod adobe;
pub mod curve;
pub mod icc;
pub mod lens;
pub mod raw;
pub mod xmp;
pub mod formats;
pub mod photolib;
pub mod psd;
pub mod psdwrite;
pub mod library;
pub mod catalog;
pub mod autorate;
pub mod webstore;
pub mod compat;
pub mod gear;
