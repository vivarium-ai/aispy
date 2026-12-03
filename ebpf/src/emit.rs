use aispy_ebpf_common::{
    EMISSION_ATTEMPTED, EMISSION_COUNTER_COUNT, EMISSION_DROPPED, EMISSION_SUBMITTED, WireEvent,
};
use aya_ebpf::{
    macros::map,
    maps::{PerCpuArray, RingBuf},
};

#[map]
static EVENTS: RingBuf = RingBuf::with_byte_size(1 << 24, 0);

#[map]
static EMISSION_COUNTERS: PerCpuArray<u64> =
    PerCpuArray::with_max_entries(EMISSION_COUNTER_COUNT, 0);

#[inline(always)]
fn increment_counter(index: u32) {
    if let Some(counter) = EMISSION_COUNTERS.get_ptr_mut(index) {
        // SAFETY:
        //
        // The pointer refers to the current CPU's counter in the
        // per-CPU array. It is checked for null by get_ptr_mut()
        // and is not retained beyond this invocation.
        unsafe {
            *counter = (*counter).wrapping_add(1);
        }
    }
}

#[inline(always)]
pub fn emit(event: WireEvent) {
    increment_counter(EMISSION_ATTEMPTED);

    if let Some(mut entry) = EVENTS.reserve::<WireEvent>(0) {
        entry.write(event);
        entry.submit(0);

        increment_counter(EMISSION_SUBMITTED);
    } else {
        increment_counter(EMISSION_DROPPED);
    }
}
