use std::{io, mem::MaybeUninit};

use anyhow::{Context, Result};
use nvml_wrapper::{Nvml, error::NvmlError};

use crate::{
    entities::EntityResolver,
    event::{ClockDomain, Event, EventKind, EventSource},
};

pub struct NvmlCollector {
    nvml: Nvml,
    device_indices: Vec<u32>,
}

/// Values reported by NVML, in native units.
/// Missing values indicate unsupported metrics, not zero readings.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct GpuSample {
    utilization_percent: Option<u32>,
    memory_utilization_percent: Option<u32>,
    memory_used_bytes: Option<u64>,
    power_milliwatts: Option<u32>,
}

impl NvmlCollector {
    /// # Errors
    /// Returns an error if NVML cannot initialize or enumerate devices.
    pub fn new() -> Result<Self> {
        let nvml = Nvml::init().context("failed to initialize NVML")?;
        let device_count = nvml
            .device_count()
            .context("failed to query NVML device count")?;
        Ok(Self {
            nvml,
            device_indices: (0..device_count).collect(),
        })
    }

    /// # Errors
    /// Returns an error if the device count cannot fit in `u32`.
    pub fn device_count(&self) -> Result<u32> {
        u32::try_from(self.device_indices.len()).context("NVML device count exceeds u32")
    }

    /// Sample all GPUs through the production NVML provider.
    ///
    /// # Errors
    /// Returns an error on clock, device, NVML, conversion, or entity resolution failure.
    pub fn sample(
        &self,
        entities: &mut impl EntityResolver,
        emit: &mut impl FnMut(Event),
    ) -> Result<usize> {
        sample_provider(
            &self.nvml,
            &self.device_indices,
            monotonic_timestamp_ns()?,
            entities,
            emit,
        )
    }
}

/// The narrow hardware boundary. A fake provider exercises the entire sampling
/// and normalization path without loading NVIDIA libraries.
trait NvmlProvider {
    fn device_uuid(&self, index: u32) -> Result<String>;
    fn sample_device(&self, index: u32) -> Result<GpuSample>;
}

impl NvmlProvider for Nvml {
    fn device_uuid(&self, index: u32) -> Result<String> {
        self.device_by_index(index)
            .with_context(|| format!("failed to open NVML device {index}"))?
            .uuid()
            .with_context(|| format!("failed to query UUID for NVML device {index}"))
    }

    fn sample_device(&self, index: u32) -> Result<GpuSample> {
        let device = self
            .device_by_index(index)
            .with_context(|| format!("failed to open NVML device {index}"))?;
        let utilization = optional_metric(device.utilization_rates())
            .with_context(|| format!("failed to query utilization for NVML device {index}"))?;
        let memory = optional_metric(device.memory_info())
            .with_context(|| format!("failed to query memory for NVML device {index}"))?;
        let power = optional_metric(device.power_usage())
            .with_context(|| format!("failed to query power for NVML device {index}"))?;
        Ok(GpuSample {
            utilization_percent: utilization.as_ref().map(|u| u.gpu),
            memory_utilization_percent: utilization.as_ref().map(|u| u.memory),
            memory_used_bytes: memory.as_ref().map(|m| m.used),
            power_milliwatts: power,
        })
    }
}

/// Shared production/test sampling path. The timestamp is injected so tests
/// need neither hardware nor wall-clock assumptions.
fn sample_provider(
    provider: &impl NvmlProvider,
    indices: &[u32],
    timestamp: u64,
    entities: &mut impl EntityResolver,
    emit: &mut impl FnMut(Event),
) -> Result<usize> {
    let mut count = 0;
    for &index in indices {
        let sample = provider.sample_device(index)?;
        let uuid = provider.device_uuid(index)?;
        let entity_id = entities.gpu_uuid(&uuid)?;
        count += emit_sample(timestamp, entity_id, sample, emit)?;
    }
    Ok(count)
}

fn optional_metric<T>(result: std::result::Result<T, NvmlError>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(NvmlError::NotSupported) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Pure normalization boundary. No NVML handle or clock access.
///
/// # Errors
/// Returns an error if a memory reading exceeds `i64::MAX`.
fn emit_sample(
    timestamp: u64,
    entity_id: u64,
    sample: GpuSample,
    emit: &mut impl FnMut(Event),
) -> Result<usize> {
    // Validate before emitting so conversion failures cannot produce partial samples.
    let memory_used = sample
        .memory_used_bytes
        .map(i64::try_from)
        .transpose()
        .context("NVML memory usage exceeds i64")?;

    let readings = [
        (
            EventKind::GpuUtilization,
            sample.utilization_percent.map(i64::from),
        ),
        (
            EventKind::GpuMemoryUtilization,
            sample.memory_utilization_percent.map(i64::from),
        ),
        (EventKind::GpuMemoryUsed, memory_used),
        (
            EventKind::GpuPowerUsage,
            sample.power_milliwatts.map(i64::from),
        ),
    ];

    let mut count = 0;
    for (kind, value) in readings {
        if let Some(value) = value {
            emit(Event {
                timestamp,
                clock_domain: ClockDomain::HostMonotonic,
                source: EventSource::Nvml,
                kind,
                instance_id: None,
                entity_id: Some(entity_id),
                thread_entity_id: None,
                related_entity_id: None,
                value_i64: Some(value),
            });
            count += 1;
        }
    }
    Ok(count)
}

/// Linux `CLOCK_MONOTONIC`, matching eBPF's `bpf_ktime_get_ns()` domain.
fn monotonic_timestamp_ns() -> Result<u64> {
    let mut timestamp = MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: writable storage for one timespec; initialized on successful return.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, timestamp.as_mut_ptr()) };
    if result != 0 {
        return Err(io::Error::last_os_error()).context("failed to read CLOCK_MONOTONIC");
    }
    // SAFETY: clock_gettime succeeded.
    let timestamp = unsafe { timestamp.assume_init() };
    let seconds =
        u64::try_from(timestamp.tv_sec).context("CLOCK_MONOTONIC returned negative seconds")?;
    let nanos = u64::try_from(timestamp.tv_nsec)
        .context("CLOCK_MONOTONIC returned negative nanoseconds")?;
    seconds
        .checked_mul(1_000_000_000)
        .and_then(|value| value.checked_add(nanos))
        .context("CLOCK_MONOTONIC timestamp overflow")
}

#[cfg(test)]
mod tests {
    use super::{GpuSample, NvmlProvider, emit_sample, optional_metric, sample_provider};
    use crate::entities::EntityResolver;
    use anyhow::{Context, Result};
    use nvml_wrapper::error::NvmlError;
    use std::collections::BTreeMap;

    #[test]
    fn emits_four_metrics_with_native_units_and_identity() {
        let sample = GpuSample {
            utilization_percent: Some(67),
            memory_utilization_percent: Some(23),
            memory_used_bytes: Some(8_589_934_592),
            power_milliwatts: Some(125_000),
        };
        let mut events = Vec::new();
        assert_eq!(
            emit_sample(1234, 99, sample, &mut |e| events.push(e)).unwrap(),
            4
        );
        let actual: Vec<_> = events
            .iter()
            .map(|e| (e.kind.as_str(), e.value_i64))
            .collect();
        assert_eq!(
            actual,
            [
                ("gpu.utilization", Some(67)),
                ("gpu.memory.utilization", Some(23)),
                ("gpu.memory.used", Some(8_589_934_592)),
                ("gpu.power.usage", Some(125_000)),
            ]
        );
        for event in &events {
            assert_eq!(event.timestamp, 1234);
            assert_eq!(event.entity_id, Some(99));
            assert_eq!(event.source.as_str(), "nvml");
            assert_eq!(event.clock_domain.as_str(), "host.monotonic");
        }
    }

    #[test]
    fn missing_metrics_are_not_emitted() {
        let sample = GpuSample {
            memory_used_bytes: Some(0),
            ..GpuSample::default()
        };
        let mut events = Vec::new();
        assert_eq!(
            emit_sample(1, 2, sample, &mut |e| events.push(e)).unwrap(),
            1
        );
        assert_eq!(events[0].value_i64, Some(0));
    }

    #[test]
    fn empty_sample_emits_nothing() {
        let mut events = Vec::new();
        assert_eq!(
            emit_sample(1, 2, GpuSample::default(), &mut |e| events.push(e)).unwrap(),
            0
        );
        assert!(events.is_empty());
    }

    #[test]
    fn overflow_is_atomic() {
        let sample = GpuSample {
            utilization_percent: Some(1),
            memory_used_bytes: Some(u64::MAX),
            ..GpuSample::default()
        };
        let mut events = Vec::new();
        assert!(emit_sample(1, 2, sample, &mut |e| events.push(e)).is_err());
        assert!(events.is_empty());
    }

    #[test]
    fn unsupported_metric_is_optional() {
        assert!(
            optional_metric::<u32>(Err(NvmlError::NotSupported))
                .unwrap()
                .is_none()
        );
    }
    struct FakeProvider {
        uuids: std::collections::BTreeMap<u32, String>,
        readings: std::collections::BTreeMap<u32, GpuSample>,
        failing_device: Option<u32>,
    }

    impl NvmlProvider for FakeProvider {
        fn device_uuid(&self, index: u32) -> Result<String> {
            self.uuids
                .get(&index)
                .cloned()
                .with_context(|| format!("missing UUID for fake device {index}"))
        }

        fn sample_device(&self, index: u32) -> Result<GpuSample> {
            if self.failing_device == Some(index) {
                anyhow::bail!("synthetic device failure: {index}");
            }
            self.readings
                .get(&index)
                .copied()
                .with_context(|| format!("unknown fake device {index}"))
        }
    }

    #[derive(Default)]
    struct FakeEntities {
        by_uuid: std::collections::BTreeMap<String, u64>,
    }
    impl EntityResolver for FakeEntities {
        fn cpu(&mut self, cpu: u32) -> crate::error::Result<u64> {
            Ok(u64::from(cpu))
        }

        fn thread(&mut self, tid: u32) -> crate::error::Result<u64> {
            Ok(u64::from(tid))
        }

        fn gpu(&mut self, index: u32) -> crate::error::Result<u64> {
            Ok(0x3000_0000_0000_0000 | u64::from(index))
        }

        fn gpu_uuid(&mut self, uuid: &str) -> crate::error::Result<u64> {
            if uuid.is_empty() {
                return Err(crate::Error::EntityResolution);
            }
            if let Some(&id) = self.by_uuid.get(uuid) {
                return Ok(id);
            }
            let id = 0x3000_0000_0000_0000 | (self.by_uuid.len() as u64);
            self.by_uuid.insert(uuid.to_owned(), id);
            Ok(id)
        }
    }

    #[test]
    fn fake_provider_samples_multiple_devices() {
        let provider = FakeProvider {
            uuids: [
                (0, "GPU-aaa".to_owned()),
                (1, "GPU-ccc".to_owned()),
                (2, "GPU-bbb".to_owned()),
            ]
            .into(),
            readings: [
                (
                    0,
                    GpuSample {
                        utilization_percent: Some(50),
                        power_milliwatts: Some(100_000),
                        ..GpuSample::default()
                    },
                ),
                (
                    2,
                    GpuSample {
                        memory_used_bytes: Some(4096),
                        ..GpuSample::default()
                    },
                ),
            ]
            .into(),
            failing_device: None,
        };
        let mut events = Vec::new();
        let count = sample_provider(
            &provider,
            &[0, 2],
            987,
            &mut FakeEntities::default(),
            &mut |e| events.push(e),
        )
        .unwrap();
        assert_eq!(count, 3);
        assert_eq!(events.len(), 3);
        assert_eq!(
            events.iter().map(|e| e.entity_id).collect::<Vec<_>>(),
            vec![
                Some(0x3000_0000_0000_0000),
                Some(0x3000_0000_0000_0000),
                Some(0x3000_0000_0000_0001)
            ]
        );
        assert!(events.iter().all(|e| e.timestamp == 987));
    }

    #[test]
    fn fake_provider_failure_is_reported() {
        let provider = FakeProvider {
            uuids: [
                (0, "GPU-aaa".to_owned()),
                (1, "GPU-ccc".to_owned()),
                (2, "GPU-bbb".to_owned()),
            ]
            .into(),
            readings: BTreeMap::default(),
            failing_device: Some(1),
        };
        let mut events = Vec::new();
        let error = sample_provider(
            &provider,
            &[1],
            987,
            &mut FakeEntities::default(),
            &mut |e| events.push(e),
        )
        .unwrap_err();
        assert!(error.to_string().contains("synthetic device failure"));
        assert!(events.is_empty());
    }

    #[test]
    fn fake_provider_empty_device_list() {
        let provider = FakeProvider {
            uuids: [
                (0, "GPU-aaa".to_owned()),
                (1, "GPU-ccc".to_owned()),
                (2, "GPU-bbb".to_owned()),
            ]
            .into(),
            readings: BTreeMap::default(),
            failing_device: None,
        };
        let mut events = Vec::new();
        assert_eq!(
            sample_provider(
                &provider,
                &[],
                987,
                &mut FakeEntities::default(),
                &mut |e| {
                    events.push(e);
                }
            )
            .unwrap(),
            0
        );
        assert!(events.is_empty());
    }
    #[test]
    fn gpu_uuid_resolution_survives_reordered_indices() {
        let readings = [
            (
                0,
                GpuSample {
                    utilization_percent: Some(10),
                    ..GpuSample::default()
                },
            ),
            (
                1,
                GpuSample {
                    utilization_percent: Some(20),
                    ..GpuSample::default()
                },
            ),
        ]
        .into();
        let mut entities = FakeEntities::default();
        let mut events = Vec::new();
        let first = FakeProvider {
            uuids: [(0, "GPU-A".into()), (1, "GPU-B".into())].into(),
            readings,
            failing_device: None,
        };
        sample_provider(&first, &[0, 1], 1, &mut entities, &mut |e| events.push(e)).unwrap();
        let a = events[0].entity_id;
        let b = events[1].entity_id;
        assert_ne!(a, b);
        let second = FakeProvider {
            uuids: [(0, "GPU-B".into()), (1, "GPU-A".into())].into(),
            readings: first.readings.clone(),
            failing_device: None,
        };
        events.clear();
        sample_provider(&second, &[0, 1], 2, &mut entities, &mut |e| events.push(e)).unwrap();
        assert_eq!(events[0].entity_id, b);
        assert_eq!(events[1].entity_id, a);
        assert_eq!(entities.by_uuid.len(), 2);
    }

    #[test]
    fn duplicate_uuid_reuses_entity() {
        let provider = FakeProvider {
            uuids: [(0, "GPU-A".into()), (1, "GPU-A".into())].into(),
            readings: [
                (
                    0,
                    GpuSample {
                        utilization_percent: Some(10),
                        ..GpuSample::default()
                    },
                ),
                (
                    1,
                    GpuSample {
                        utilization_percent: Some(20),
                        ..GpuSample::default()
                    },
                ),
            ]
            .into(),
            failing_device: None,
        };
        let mut entities = FakeEntities::default();
        let mut events = Vec::new();
        sample_provider(&provider, &[0, 1], 1, &mut entities, &mut |e| {
            events.push(e);
        })
        .unwrap();
        assert_eq!(events[0].entity_id, events[1].entity_id);
        assert_eq!(entities.by_uuid.len(), 1);
    }
}
