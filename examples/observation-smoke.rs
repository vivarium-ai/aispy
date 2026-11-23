//! Host-only observation workload. CUDA/IKET phases will be added later.
use std::{
    hint::black_box,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use aispy::observe;

#[observe(kind = "compute")]
fn compute(seed: u64) -> u64 {
    let mut value = seed;
    for i in 0..2_000_000_u64 {
        value = value.wrapping_mul(6364136223846793005).wrapping_add(i);
    }
    black_box(value)
}

#[observe(kind = "contention")]
fn contend(shared: &Mutex<u64>) {
    for _ in 0..1000 {
        let mut guard = shared.lock().expect("mutex poisoned");
        *guard += 1;
        drop(guard);
        thread::yield_now();
    }
}

#[observe(kind = "sleep")]
fn wait() {
    thread::sleep(Duration::from_millis(100));
}

#[observe(kind = "workload")]
fn main() {
    let shared = Arc::new(Mutex::new(0_u64));
    let mut handles = Vec::new();
    for worker in 0..4_u64 {
        let shared = Arc::clone(&shared);
        handles.push(thread::spawn(move || {
            let mut result = 0;
            for round in 0..10 {
                result ^= compute(worker * 10 + round);
                contend(&shared);
                wait();
            }
            result
        }));
    }
    let checksum = handles
        .into_iter()
        .map(|h| h.join().expect("worker panicked"))
        .fold(0_u64, |a, b| a ^ b);
    println!(
        "observation-smoke checksum={checksum} contention={}",
        *shared.lock().unwrap()
    );
}
