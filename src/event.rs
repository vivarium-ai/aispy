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

#[derive(Debug, Default)]
pub enum ClockDomain {
    #[default]
    HostMonotonic,
    Device,
}

#[derive(Debug, Default)]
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
}
