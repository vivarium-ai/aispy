use std::hint::black_box;
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::Duration;

use clap::Parser;
use serde::Serialize;

/// Configurable workload generator for AiSpy verification.
#[derive(Clone, Copy, Debug, Parser, Serialize)]
#[command(version, about)]
struct Options {
    /// Number of worker threads.
    #[arg(long, default_value_t = 4)]
    threads: usize,

    /// Computation iterations per worker.
    #[arg(long, default_value_t = 100_000)]
    iterations: u64,

    /// Mutex acquisitions per worker.
    #[arg(long, default_value_t = 10_000)]
    contention: u64,

    /// Sleep operations per worker.
    #[arg(long, default_value_t = 10)]
    sleep_count: u64,

    /// Duration of each sleep in milliseconds.
    #[arg(long, default_value_t = 50)]
    sleep_ms: u64,
}

/// Results independently reported by the workload.
#[derive(Debug, Serialize)]
struct Results {
    options: Options,
    process_id: u32,
    worker_tids: Vec<u32>,
    workers_completed: usize,
    compute_calls: usize,
    contention_count: u64,
    sleep_calls: u64,
    checksum: u64,
}

/// Results returned by an individual worker.
struct WorkerResult {
    tid: u32,
    checksum: u64,
}

fn compute(iterations: u64) -> u64 {
    let mut value = 0_u64;

    for i in 0..iterations {
        value = value.wrapping_add(i.wrapping_mul(31));
        value = value.rotate_left(7);
    }

    black_box(value)
}

fn contend(counter: &Mutex<u64>, iterations: u64) {
    for _ in 0..iterations {
        *counter.lock().expect("counter mutex poisoned") += 1;
    }
}

fn sleep_and_wake(duration: Duration) {
    thread::sleep(duration);
}

fn worker(options: Options, barrier: &Barrier, counter: &Mutex<u64>) -> WorkerResult {
    // SAFETY: gettid takes no arguments and has no memory
    // safety preconditions.
    let tid = unsafe { libc::gettid() };

    let tid = u32::try_from(tid).expect("invalid Linux thread ID");

    barrier.wait();

    let checksum = compute(options.iterations);

    contend(counter, options.contention);

    for _ in 0..options.sleep_count {
        sleep_and_wake(Duration::from_millis(options.sleep_ms));
    }

    WorkerResult { tid, checksum }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = Options::parse();

    if options.threads == 0 {
        return Err("--threads must be greater than zero".into());
    }

    let workers = u64::try_from(options.threads)?;

    let expected_contention = workers
        .checked_mul(options.contention)
        .ok_or("contention count overflow")?;

    let sleep_calls = workers
        .checked_mul(options.sleep_count)
        .ok_or("sleep count overflow")?;

    let barrier = Arc::new(Barrier::new(options.threads));
    let counter = Arc::new(Mutex::new(0_u64));

    let handles: Vec<_> = (0..options.threads)
        .map(|_| {
            let barrier = Arc::clone(&barrier);
            let counter = Arc::clone(&counter);

            thread::spawn(move || worker(options, &barrier, &counter))
        })
        .collect();

    let mut checksum = 0_u64;
    let mut worker_tids = Vec::with_capacity(options.threads);

    for handle in handles {
        let result = handle.join().expect("worker panicked");

        checksum = checksum.wrapping_add(result.checksum);
        worker_tids.push(result.tid);
    }

    let workers_completed = worker_tids.len();

    worker_tids.sort_unstable();

    assert!(
        worker_tids.windows(2).all(|pair| pair[0] != pair[1]),
        "duplicate worker thread IDs"
    );

    let contention_count = *counter.lock().expect("counter mutex poisoned");

    assert_eq!(contention_count, expected_contention);

    let results = Results {
        options,
        process_id: std::process::id(),
        worker_tids,
        workers_completed,
        compute_calls: workers_completed,
        contention_count,
        sleep_calls,
        checksum,
    };

    println!("{}", serde_json::to_string_pretty(&results)?);

    Ok(())
}
