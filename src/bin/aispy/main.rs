mod cli;
mod config;
mod logging;
mod verify;

use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use clap::Parser;
use uuid::Uuid;

use aispy::{
    collectors::{ebpf::EbpfCollector, nvml::NvmlCollector},
    entities::EntityResolver,
    event::Event,
    writer::EventWriter,
};
use cli::{Cli, Command};

use config::{Config, EbpfConfig, NvmlConfig};
use tracing::{debug, error, info, warn};

fn main() -> Result<()> {
    let cli = Cli::parse();

    let (config, source) = Config::load(cli.config.as_deref())?;

    logging::init(&config.logging, cli.log_level.as_deref())?;

    match source {
        Some(path) => {
            debug!(
                path = %path.display(),
                "configuration loaded"
            );
        }

        None => {
            debug!("using default configuration");
        }
    }

    debug!(?config, "effective runtime configuration");

    match cli.command {
        Command::Run { output, command } => run(&config, output, &command),
        Command::Collect { pid, output } => collect(pid, &config, output),
        Command::Verify { run, threads } => verify(&run, &threads),
        Command::Analyze { run } => analyze(run),
    }
}

#[derive(Debug, Default)]
struct CaptureCounts {
    ebpf: usize,
    nvml: usize,
}

fn run(config: &Config, output: Option<PathBuf>, command: &[OsString]) -> Result<()> {
    let mut ebpf = load_ebpf(&config.ebpf)?;
    let mut nvml = load_nvml(&config.nvml)?;

    let (run_id, run_dir) = create_run(output)?;
    let event_path = run_dir.join("events.parquet");

    info!(
        %run_id,
        path = %run_dir.display(),
        "run initialized"
    );

    let mut writer = EventWriter::create(&event_path, run_id)?;

    debug!(
        path = %event_path.display(),
        "event writer initialized"
    );

    let mut child = match spawn_workload(command) {
        Ok(child) => child,
        Err(error) => {
            if let Err(close_error) = writer.close() {
                warn!(
                    error = %format_args!("{close_error:#}"),
                    "failed to close event writer"
                );
            }
            return Err(error);
        }
    };

    let pid = child.id();
    let started = Instant::now();

    info!(
        pid,
        program = ?command.first(),
        "workload started"
    );

    debug!(
        poll_interval_ms = config.collection.poll_interval_ms,
        "collection started"
    );

    let capture_result = capture(config, &mut child, &mut writer, &mut ebpf, &mut nvml);

    if let Err(error) = &capture_result {
        error!(
            pid,
            error = %format_args!("{error:#}"),
            "collection failed"
        );

        if let Err(error) = child.kill()
            && error.kind() != std::io::ErrorKind::InvalidInput
        {
            warn!(
                pid,
                %error,
                "failed to terminate workload"
            );
        }

        if let Err(error) = child.wait() {
            warn!(pid, %error, "failed to reap workload");
        }
    }

    let close_result = writer.close();

    let (status, counts) = match capture_result {
        Ok(result) => {
            close_result.context("failed to close event writer")?;
            result
        }

        Err(error) => {
            if let Err(close_error) = close_result {
                warn!(
                    error = %format_args!("{close_error:#}"),
                    "failed to close event writer"
                );
            }

            return Err(error);
        }
    };

    info!(
        %run_id,
        path = %event_path.display(),
        ebpf_events = counts.ebpf,
        nvml_events = counts.nvml,
        total_events = counts.ebpf + counts.nvml,
        "event writer finalized"
    );

    if !status.success() {
        anyhow::bail!("workload exited with {status}");
    }

    info!(
        %run_id,
        elapsed_ms = started.elapsed().as_millis(),
        "run completed"
    );

    Ok(())
}

fn sample_nvml(
    collector: &mut Option<NvmlCollector>,
    config: &NvmlConfig,
    entities: &mut RunEntities,
    events: &mut Vec<Event>,
) -> Result<usize> {
    let Some(nvml) = collector.as_ref() else {
        return Ok(0);
    };

    let mut sampled = Vec::new();

    match nvml.sample(entities, &mut |event| sampled.push(event)) {
        Ok(_) => {
            let count = sampled.len();
            events.extend(sampled);
            Ok(count)
        }

        Err(error) if config.required => Err(error).context("required NVML sampling failed"),

        Err(error) => {
            warn!(
                collector = "nvml",
                error = %format_args!("{error:#}"),
                "disabling collector after sampling failure"
            );

            *collector = None;

            Ok(0)
        }
    }
}

fn capture(
    config: &Config,
    child: &mut std::process::Child,
    writer: &mut EventWriter,
    ebpf: &mut Option<EbpfCollector>,
    nvml: &mut Option<NvmlCollector>,
) -> Result<(std::process::ExitStatus, CaptureCounts)> {
    let poll_interval = Duration::from_millis(config.collection.poll_interval_ms);

    let sample_interval = Duration::from_millis(config.nvml.sample_interval_ms);

    let mut entities = RunEntities::default();
    let mut events = Vec::<Event>::new();
    let mut counts = CaptureCounts::default();

    let mut nvml_schedule = SampleSchedule::new(Instant::now(), sample_interval);

    let status = loop {
        events.clear();

        if let Some(collector) = ebpf.as_mut() {
            counts.ebpf += collector
                .drain(&mut entities, &mut |event| {
                    events.push(event);
                })
                .context("failed to drain eBPF events")?;
        }

        let now = Instant::now();

        if nvml.is_some() && nvml_schedule.due(now) {
            counts.nvml += sample_nvml(nvml, &config.nvml, &mut entities, &mut events)?;

            nvml_schedule.advance(now);
        }

        writer.write(&events)?;

        if let Some(status) = child.try_wait().context("failed waiting for workload")? {
            break status;
        }

        thread::sleep(poll_interval);
    };

    info!(
        pid = child.id(),
        %status,
        "workload exited"
    );

    events.clear();

    if let Some(collector) = ebpf.as_mut() {
        collector.stop();

        debug!("eBPF producer ownership released");

        let drained = collector
            .drain(&mut entities, &mut |event| {
                events.push(event);
            })
            .context("failed to drain final eBPF events")?;

        counts.ebpf += drained;

        debug!(
            drained,
            received = counts.ebpf,
            "final eBPF drain completed"
        );
    }

    counts.nvml += sample_nvml(nvml, &config.nvml, &mut entities, &mut events)?;

    writer.write(&events)?;

    if let Some(collector) = ebpf.as_ref() {
        let emission = collector
            .emission_counts()
            .context("failed to retrieve eBPF emission counters")?;

        let received =
            u64::try_from(counts.ebpf).context("eBPF received count exceeds u64 range")?;

        let emission_balanced =
            emission.submitted.checked_add(emission.dropped) == Some(emission.attempted);

        let transport_balanced = emission.submitted == received;

        info!(
            attempted = emission.attempted,
            submitted = emission.submitted,
            dropped = emission.dropped,
            received,
            emission_balanced,
            transport_balanced,
            "eBPF emission accounting snapshot"
        );

        if !emission_balanced || !transport_balanced {
            warn!(
                emission_balanced,
                transport_balanced, "eBPF emission accounting discrepancy"
            );
        }
    }

    Ok((status, counts))
}

/// Fixed-period scheduler that skips missed slots rather than drifting by the
/// duration of each sample. It never attempts to catch up with burst polling.
struct SampleSchedule {
    next: Instant,
    interval: Duration,
}

impl SampleSchedule {
    fn new(start: Instant, interval: Duration) -> Self {
        assert!(!interval.is_zero(), "sample interval must be positive");
        Self {
            next: start,
            interval,
        }
    }

    fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    fn advance(&mut self, now: Instant) {
        // Advance to the first slot strictly after `now`.
        while self.next <= now {
            self.next += self.interval;
        }
    }
}

#[cfg(test)]
mod sampling_tests {
    use super::*;

    #[test]
    fn schedule_does_not_drift() {
        let start = Instant::now();
        let mut schedule = SampleSchedule::new(start, Duration::from_millis(100));
        assert!(schedule.due(start));
        schedule.advance(start + Duration::from_millis(35));
        assert!(!schedule.due(start + Duration::from_millis(99)));
        assert!(schedule.due(start + Duration::from_millis(100)));
        schedule.advance(start + Duration::from_millis(250));
        assert!(!schedule.due(start + Duration::from_millis(299)));
        assert!(schedule.due(start + Duration::from_millis(300)));
    }

    #[test]
    fn schedule_skips_missed_periods() {
        let start = Instant::now();
        let mut schedule = SampleSchedule::new(start, Duration::from_millis(100));
        schedule.advance(start + Duration::from_millis(1050));
        assert!(!schedule.due(start + Duration::from_millis(1099)));
        assert!(schedule.due(start + Duration::from_millis(1100)));
    }
}

fn collect(_pid: u32, _config: &Config, _output: Option<PathBuf>) -> Result<()> {
    anyhow::bail!("collect is not yet implemented")
}

fn spawn_workload(command: &[OsString]) -> Result<std::process::Child> {
    let (program, args) = command
        .split_first()
        .context("no workload command specified")?;

    std::process::Command::new(program)
        .args(args)
        .spawn()
        .with_context(|| format!("failed to start workload {}", program.display()))
}

fn load_ebpf(config: &EbpfConfig) -> Result<Option<EbpfCollector>> {
    if !config.enabled {
        debug!(collector = "ebpf", "collector disabled");
        return Ok(None);
    }

    let result = (|| {
        let path = config
            .object
            .as_deref()
            .context("eBPF object path is not configured")?;

        debug!(
            collector = "ebpf",
            path = %path.display(),
            "loading eBPF object"
        );

        EbpfCollector::load(path)
    })();

    match result {
        Ok(collector) => {
            info!(collector = "ebpf", "collector initialized");
            Ok(Some(collector))
        }

        Err(error) if config.required => Err(error).context("required eBPF collector unavailable"),

        Err(error) => {
            warn!(
                collector = "ebpf",
                error = %format_args!("{error:#}"),
                "optional collector unavailable"
            );
            Ok(None)
        }
    }
}

fn load_nvml(config: &NvmlConfig) -> Result<Option<NvmlCollector>> {
    if !config.enabled {
        debug!(collector = "nvml", "collector disabled");
        return Ok(None);
    }

    match NvmlCollector::new() {
        Ok(collector) => {
            info!(
                collector = "nvml",
                sample_interval_ms = config.sample_interval_ms,
                "collector initialized"
            );
            Ok(Some(collector))
        }

        Err(error) if config.required => Err(error).context("required NVML collector unavailable"),

        Err(error) => {
            warn!(
                collector = "nvml",
                error = %format_args!("{error:#}"),
                "optional collector unavailable"
            );
            Ok(None)
        }
    }
}

fn create_run(output: Option<PathBuf>) -> Result<(Uuid, PathBuf)> {
    let run_id = Uuid::now_v7();

    let run_dir = output.unwrap_or_else(|| Path::new("runs").join(run_id.to_string()));

    fs::create_dir_all(&run_dir)
        .with_context(|| format!("failed to create run directory {}", run_dir.display()))?;

    Ok((run_id, run_dir))
}

fn verify(run: &Path, threads: &[u32]) -> Result<()> {
    let result = verify::verify(run, threads)?;

    let mut report = serde_json::json!({
        "run_id": result.run_id,
        "events": result.events,
    });

    if !result.threads.is_empty() {
        report["threads"] = serde_json::to_value(&result.threads)?;
    }

    println!("{}", serde_json::to_string_pretty(&report)?);

    Ok(())
}

fn analyze(_run: PathBuf) -> Result<()> {
    anyhow::bail!("analyze is not yet implemented")
}

/// Encode a Linux thread identifier as a run entity identifier.
const fn thread_entity_id(tid: u32) -> u64 {
    0x2000_0000_0000_0000 | tid as u64
}

#[derive(Default)]
struct RunEntities {
    gpu_ids: HashMap<String, u64>,
}

impl EntityResolver for RunEntities {
    fn cpu(&mut self, cpu: u32) -> aispy::Result<u64> {
        Ok(0x1000_0000_0000_0000 | u64::from(cpu))
    }

    fn thread(&mut self, tid: u32) -> aispy::Result<u64> {
        Ok(thread_entity_id(tid))
    }

    fn gpu(&mut self, _device: u32) -> aispy::Result<u64> {
        // Ordinals are not globally meaningful across CUDA and NVML.
        Err(aispy::Error::EntityResolution)
    }

    fn gpu_uuid(&mut self, uuid: &str) -> aispy::Result<u64> {
        if uuid.is_empty() {
            return Err(aispy::Error::EntityResolution);
        }
        if let Some(&id) = self.gpu_ids.get(uuid) {
            return Ok(id);
        }
        let ordinal =
            u64::try_from(self.gpu_ids.len()).map_err(|_| aispy::Error::EntityResolution)?;
        if ordinal >= (1_u64 << 60) {
            return Err(aispy::Error::EntityResolution);
        }
        let id = 0x3000_0000_0000_0000 | ordinal;
        self.gpu_ids.insert(uuid.to_owned(), id);
        Ok(id)
    }
}
