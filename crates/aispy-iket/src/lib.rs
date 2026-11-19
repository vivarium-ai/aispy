//! IKET instrumentation backend for AiSpy.
//!
//! Provides an independent device instrumentation backend for
//! integration with NVIDIA cuda-oxide.
//!
//! This crate does not depend on cuda-oxide or Pliron.

/// Width of an instrumentation site's optional payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Payload {
    None,
    Bits32,
    Bits64,
}

/// Description of a single instrumentation site.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Site {
    pub id: u32,
    pub payload: Payload,
}

/// PTX generated for an instrumentation site.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Instrumentation {
    pub ptx: String,
    pub constraints: String,
}

/// Generate PTX for an instrumentation site.
///
/// The returned PTX is intended for insertion into cuda-oxide's
/// existing `InlinePtxOp` machinery.
pub fn generate(_site: Site) -> Instrumentation {
    todo!("AiSpy IKET PTX generation")
}
