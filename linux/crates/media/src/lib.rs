//! Pictures for screen sharing: scaling a captured screen (BGRX) down to the stream size as RGB, and encoding it to
//! H.264 Constrained Baseline with OpenH264 (compiled into the app, so every distribution works the same).

pub mod decode;
pub mod encode;
pub mod scale;
