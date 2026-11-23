use std::hint::black_box;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const WORKERS: usize = 4;
const ITERATIONS: usize = 100_000;

fn compute() -> u64 {
    let mut value = 0_u64;

    for i in 0..ITERATIONS {
        value = value.wrapping_add((i as u64).wrapping_mul(31));
        value = value.rotate_left(7);
    }

    black_box(value)
}

fn contend() -> u64 {
    let counter = Arc::new(Mutex::new(0_u64));

    let threads: Vec<_> = (0..WORKERS)
        .map(|_| {
            let counter = Arc::clone(&counter);

            thread::spawn(move || {
                for _ in 0..ITERATIONS {
                    *counter.lock().unwrap() += 1;
                }
            })
        })
        .collect();

    for thread in threads {
        thread.join().unwrap();
    }

    let result = *counter.lock().unwrap();
    result
}

fn sleep_and_wake() {
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    println!("test-aispy: starting");

    let checksum = compute();
    let contention = contend();
    sleep_and_wake();

    println!("test-aispy: checksum={checksum} contention={contention}");
    println!("test-aispy: complete");
}
