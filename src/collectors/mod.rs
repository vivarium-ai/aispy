pub mod device;
pub mod ebpf;
pub mod nvml;
pub mod perf;

#[cfg(feature = "cuda")]
pub mod cupti;

/// Hardware-independent CUPTI capture IPC contract.
pub mod cupti_ipc;
