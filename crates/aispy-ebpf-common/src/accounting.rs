//! Shared indices for kernel-side emission accounting.

/// Number of attempted event emissions.
pub const EMISSION_ATTEMPTED: u32 = 0;

/// Number of successfully submitted events.
pub const EMISSION_SUBMITTED: u32 = 1;

/// Number of failed ring-buffer reservations.
pub const EMISSION_DROPPED: u32 = 2;

/// Number of emission counters.
pub const EMISSION_COUNTER_COUNT: u32 = 3;
