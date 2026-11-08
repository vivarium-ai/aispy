//! Dynamically loaded CUPTI API boundary.
//!
//! Activity records remain opaque: layouts require validation against the
//! installed NVIDIA headers before any activity decoding is implemented.

use crate::{Error, Result};
use libloading::{Library, Symbol};

// Header signature: CUptiResult CUPTIAPI cuptiGetVersion(uint32_t *).
// CUptiResult is represented by C int on the supported Linux toolchain.
// scripts/check-cupti-abi.sh validates this against the installed header.
type CuptiGetVersion = unsafe extern "C" fn(*mut u32) -> i32;

/// Raw CUPTI version; deliberately not interpreted as a CUDA runtime version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CuptiVersion(u32);

impl CuptiVersion {
    /// # Errors
    /// Rejects zero as an invalid version.
    pub fn new(raw: u32) -> Result<Self> {
        if raw == 0 {
            return Err(Error::CuptiLoad {
                message: "CUPTI version must be nonzero".into(),
            });
        }
        Ok(Self(raw))
    }

    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Owns a loaded CUPTI library, keeping symbols alive while invoked.
pub struct Cupti {
    library: Library,
}

impl Cupti {
    /// # Errors
    /// Returns an error if the library cannot be loaded.
    pub fn load() -> Result<Self> {
        // SAFETY: Loading a shared library may run its initializers.
        let library = unsafe { Library::new("libcupti.so") }.map_err(|error| Error::CuptiLoad {
            message: error.to_string(),
        })?;
        Ok(Self { library })
    }

    /// # Errors
    /// Returns an error if the symbol is absent, the call fails, or the
    /// reported version is invalid.
    pub fn version(&self) -> Result<CuptiVersion> {
        // SAFETY: Symbol signature must be checked with the installed headers
        // using scripts/check-cupti-abi.sh; the library outlives the symbol.
        let get_version: Symbol<'_, CuptiGetVersion> = unsafe {
            self.library.get(b"cuptiGetVersion\0")
        }
        .map_err(|error| Error::CuptiLoad {
            message: error.to_string(),
        })?;
        let mut version = 0_u32;
        // SAFETY: Writable u32 pointer; C signature checked against headers.
        let result = unsafe { get_version(&raw mut version) };
        if result != 0 {
            return Err(Error::CuptiCall {
                function: "cuptiGetVersion",
                result,
            });
        }
        CuptiVersion::new(version)
    }

    /// Require agreement with the capture agent's header version.
    /// Matching versions are necessary but do not validate record layouts.
    ///
    /// # Errors
    /// Returns an error on a CUPTI failure or version mismatch.
    pub fn require_version(&self, expected: CuptiVersion) -> Result<()> {
        validate_version(expected, self.version()?)
    }
}

/// # Errors
/// Returns an error if the capture header and runtime versions differ.
pub fn validate_version(expected: CuptiVersion, actual: CuptiVersion) -> Result<()> {
    if expected != actual {
        return Err(Error::CuptiLoad {
            message: format!(
                "CUPTI header/runtime version mismatch: expected {}, found {}",
                expected.raw(),
                actual.raw()
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{CuptiVersion, validate_version};

    #[test]
    fn matching_versions() {
        let version = CuptiVersion::new(13_000).unwrap();
        assert!(validate_version(version, version).is_ok());
    }

    #[test]
    fn mismatched_versions() {
        let expected = CuptiVersion::new(13_000).unwrap();
        let actual = CuptiVersion::new(12_000).unwrap();
        let error = validate_version(expected, actual).unwrap_err();
        assert!(error.to_string().contains("13000"));
        assert!(error.to_string().contains("12000"));
    }

    #[test]
    fn zero_version() {
        assert!(CuptiVersion::new(0).is_err());
    }
}
