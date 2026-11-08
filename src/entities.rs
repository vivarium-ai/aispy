use crate::Result;

pub trait EntityResolver {
    /// Resolve a CPU entity.
    ///
    /// # Errors
    /// Returns an error when the CPU cannot be resolved.
    fn cpu(&mut self, cpu: u32) -> Result<u64>;
    /// Resolve a thread entity.
    ///
    /// # Errors
    /// Returns an error when the thread cannot be resolved.
    fn thread(&mut self, tid: u32) -> Result<u64>;
    /// Resolve a GPU by collector-local ordinal.
    ///
    /// # Errors
    /// Returns an error if ordinal-based resolution is unsupported.
    fn gpu(&mut self, device: u32) -> Result<u64>;

    /// Resolve a physical GPU by its NVIDIA UUID, independent of device ordinal.
    ///
    /// # Errors
    /// Returns an error if UUID-based resolution is unsupported.
    fn gpu_uuid(&mut self, _uuid: &str) -> Result<u64> {
        Err(crate::Error::EntityResolution)
    }
}
