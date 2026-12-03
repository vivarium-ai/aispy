#[derive(Debug, Default)]
pub struct Event {
    pub timestamp: u64,
    pub clock_domain: ClockDomain,

    pub source: EventSource,
    pub kind: EventKind,

    pub instance_id: Option<u64>,

    pub entity_id: Option<u64>,
    pub thread_entity_id: Option<u64>,
    pub related_entity_id: Option<u64>,

    pub value_i64: Option<i64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum ClockDomain {
    #[default]
    HostMonotonic,
    Device,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum EventSource {
    #[default]
    Ebpf,
    Semantic,
    Cupti,
    Nvml,
    Device,
}

#[derive(Debug, Default)]
pub enum EventKind {
    #[default]
    SchedulerMigrate,
    SchedulerWakeup,
    SchedulerSwitch,

    ObservationBegin,
    ObservationEnd,

    GpuUtilization,
    GpuMemoryUtilization,
    GpuMemoryUsed,
    GpuPowerUsage,

    DeviceMarker,
    DeviceRangeBegin,
    DeviceRangeEnd,
}

impl ClockDomain {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::HostMonotonic => "host.monotonic",
            Self::Device => "device",
        }
    }

    /// Resolve a persisted clock-domain name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::HostMonotonic, Self::Device]
            .into_iter()
            .find(|domain| domain.as_str() == name)
    }
}

impl EventSource {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Ebpf => "ebpf",
            Self::Semantic => "semantic",
            Self::Cupti => "cupti",
            Self::Nvml => "nvml",
            Self::Device => "device",
        }
    }

    /// Resolve a persisted event-source name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Ebpf,
            Self::Semantic,
            Self::Cupti,
            Self::Nvml,
            Self::Device,
        ]
        .into_iter()
        .find(|source| source.as_str() == name)
    }
}

impl EventKind {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::SchedulerMigrate => "scheduler.migrate",
            Self::SchedulerWakeup => "scheduler.wakeup",
            Self::SchedulerSwitch => "scheduler.switch",
            Self::ObservationBegin => "observation.begin",
            Self::ObservationEnd => "observation.end",
            Self::DeviceMarker => "device.marker",
            Self::DeviceRangeBegin => "device.range.begin",
            Self::DeviceRangeEnd => "device.range.end",
            Self::GpuUtilization => "gpu.utilization",
            Self::GpuMemoryUtilization => "gpu.memory.utilization",
            Self::GpuMemoryUsed => "gpu.memory.used",
            Self::GpuPowerUsage => "gpu.power.usage",
        }
    }

    /// Resolve a persisted event-kind name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::SchedulerMigrate,
            Self::SchedulerWakeup,
            Self::SchedulerSwitch,
            Self::ObservationBegin,
            Self::ObservationEnd,
            Self::GpuUtilization,
            Self::GpuMemoryUtilization,
            Self::GpuMemoryUsed,
            Self::GpuPowerUsage,
            Self::DeviceMarker,
            Self::DeviceRangeBegin,
            Self::DeviceRangeEnd,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == name)
    }

    /// Return the event source associated with this kind.
    #[must_use]
    pub const fn expected_source(&self) -> EventSource {
        match self {
            Self::SchedulerMigrate | Self::SchedulerWakeup | Self::SchedulerSwitch => {
                EventSource::Ebpf
            }

            Self::ObservationBegin | Self::ObservationEnd => EventSource::Semantic,

            Self::GpuUtilization
            | Self::GpuMemoryUtilization
            | Self::GpuMemoryUsed
            | Self::GpuPowerUsage => EventSource::Nvml,

            Self::DeviceMarker | Self::DeviceRangeBegin | Self::DeviceRangeEnd => {
                EventSource::Device
            }
        }
    }

    /// Return the clock domain associated with this kind.
    #[must_use]
    pub const fn expected_clock_domain(&self) -> ClockDomain {
        match self {
            Self::SchedulerMigrate
            | Self::SchedulerWakeup
            | Self::SchedulerSwitch
            | Self::ObservationBegin
            | Self::ObservationEnd
            | Self::GpuUtilization
            | Self::GpuMemoryUtilization
            | Self::GpuMemoryUsed
            | Self::GpuPowerUsage => ClockDomain::HostMonotonic,

            Self::DeviceMarker | Self::DeviceRangeBegin | Self::DeviceRangeEnd => {
                ClockDomain::Device
            }
        }
    }
}
