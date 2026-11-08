mod cli;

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

const EBPF_OBJECT: &str = "bpf/target/bpfel-unknown-none/release/aispy-bpf";

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Run {
            config,
            output,
            command,
        } => run(config, output, command),

        Command::Collect {
            pid,
            config,
            output,
        } => collect(pid, config, output),

        Command::Verify { run } => verify(run),

        Command::Analyze { run } => analyze(run),
    }
}

const NVML_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);
const COLLECTOR_POLL_INTERVAL: Duration = Duration::from_millis(10);

fn run(_config: Option<PathBuf>, output: Option<PathBuf>, command: Vec<OsString>) -> Result<()> {
    let (run_id, run_dir) = create_run(output)?;
    let mut writer = EventWriter::create(run_dir.join("events.parquet"), run_id)?;

    let mut ebpf = load_ebpf();
    let mut nvml = match NvmlCollector::new() {
        Ok(collector) => Some(collector),
        Err(error) => {
            eprintln!("warning: NVML collection unavailable: {error:#}");
            None
        }
    };
    let mut entities = RunEntities::default();
    let mut events = Vec::<Event>::new();
    let mut nvml_schedule = SampleSchedule::new(Instant::now(), NVML_SAMPLE_INTERVAL);

    let mut child = match spawn_workload(&command) {
        Ok(child) => child,
        Err(error) => {
            writer.close()?;
            return Err(error);
        }
    };

    // The child must always be reaped and the writer closed, including when
    // a collector or writer fails. Keep the workload alive only while capturing.
    let capture_result = (|| -> Result<std::process::ExitStatus> {
        let status = loop {
            events.clear();

            if let Some(collector) = &mut ebpf {
                collector.drain(&mut entities, &mut |event| events.push(event))?;
            }

            if let Some(collector) = &nvml {
                let now = Instant::now();
                if nvml_schedule.due(now) {
                    let mut sampled = Vec::new();
                    match collector.sample(&mut entities, &mut |event| sampled.push(event)) {
                        Ok(_) => events.extend(sampled),
                        Err(error) => {
                            eprintln!(
                                "warning: disabling NVML collection after sampling failure: {error:#}"
                            );
                            nvml = None;
                        }
                    }
                    nvml_schedule.advance(now);
                }
            }

            writer.write(&events)?;

            if let Some(status) = child.try_wait().context("failed waiting for workload")? {
                break status;
            }

            thread::sleep(COLLECTOR_POLL_INTERVAL);
        };

        // Final observation: NVML failures remain non-fatal, and any buffered
        // scheduler events still get written.
        events.clear();
        if let Some(collector) = &mut ebpf {
            collector.drain(&mut entities, &mut |event| events.push(event))?;
        }
        if let Some(collector) = &nvml {
            let mut sampled = Vec::new();
            match collector.sample(&mut entities, &mut |event| sampled.push(event)) {
                Ok(_) => events.extend(sampled),
                Err(error) => eprintln!("warning: final NVML sample failed: {error:#}"),
            }
        }
        writer.write(&events)?;
        Ok(status)
    })();

    // On an infrastructure failure, terminate and reap the child rather than
    // leaving it running without observation. A completed child needs no action.
    if capture_result.is_err() {
        if let Err(error) = child.kill() {
            if error.kind() != std::io::ErrorKind::InvalidInput {
                eprintln!("warning: failed to terminate workload: {error}");
            }
        }
        if let Err(error) = child.wait() {
            eprintln!("warning: failed to reap workload: {error}");
        }
    }

    let close_result = writer.close();
    let status = capture_result?;
    close_result.context("failed to close event writer")?;

    if !status.success() {
        anyhow::bail!("workload exited with {status}");
    }
    Ok(())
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

fn collect(_pid: u32, _config: Option<PathBuf>, output: Option<PathBuf>) -> Result<()> {
    let (run_id, run_dir) = create_run(output)?;

    let writer = EventWriter::create(run_dir.join("events.parquet"), run_id)?;

    writer.close()?;

    Ok(())
}

fn spawn_workload(command: &[OsString]) -> Result<std::process::Child> {
    let (program, args) = command
        .split_first()
        .context("no workload command specified")?;

    std::process::Command::new(program)
        .args(args)
        .spawn()
        .with_context(|| format!("failed to start workload {program:?}"))
}

fn load_ebpf() -> Option<EbpfCollector> {
    let path = Path::new(EBPF_OBJECT);

    if !path.exists() {
        return None;
    }

    match EbpfCollector::load(path) {
        Ok(collector) => Some(collector),

        Err(error) => {
            eprintln!("warning: eBPF collection unavailable: {error}");
            None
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

fn verify(_run: PathBuf) -> Result<()> {
    Ok(())
}

fn analyze(_run: PathBuf) -> Result<()> {
    Ok(())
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
        Ok(0x2000_0000_0000_0000 | u64::from(tid))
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
