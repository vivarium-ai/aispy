use std::{collections::BTreeMap, fs::File, path::Path};

use anyhow::{Context, Result, ensure};
use arrow::{
    array::{Array, FixedSizeBinaryArray, Int64Array, StringArray, UInt64Array},
    record_batch::RecordBatch,
};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde::Serialize;
use uuid::Uuid;

use aispy::{
    event::{ClockDomain, EventKind, EventSource},
    writer::events_schema,
};

use super::thread_entity_id;

#[derive(Debug, Default, Serialize)]
pub struct ThreadObservations {
    pub switches_in: u64,
    pub switches_out: u64,
    pub wakeups: u64,
    pub migrations: u64,
}

#[derive(Debug, Default)]
pub struct Verification {
    pub run_id: Option<Uuid>,
    pub events: u64,
    pub threads: BTreeMap<u32, ThreadObservations>,
}

impl Verification {
    fn verify_batch(&mut self, batch: &RecordBatch) -> Result<()> {
        for (field, column) in batch.schema().fields().iter().zip(batch.columns()) {
            ensure!(
                field.is_nullable() || column.null_count() == 0,
                "non-nullable column {} contains null values",
                field.name()
            );
        }

        Self::verify_semantics(batch, self.events)?;

        let run_ids = batch
            .column_by_name("run_id")
            .context("missing run_id column")?
            .as_any()
            .downcast_ref::<FixedSizeBinaryArray>()
            .context("invalid run_id column type")?;

        let event_ids = batch
            .column_by_name("event_id")
            .context("missing event_id column")?
            .as_any()
            .downcast_ref::<UInt64Array>()
            .context("invalid event_id column type")?;

        for index in 0..batch.num_rows() {
            let run_id =
                Uuid::from_slice(run_ids.value(index)).context("invalid run identifier")?;

            if let Some(expected) = self.run_id {
                ensure!(
                    run_id == expected,
                    "inconsistent run identifier at event {}",
                    self.events
                );
            } else {
                self.run_id = Some(run_id);
            }

            let event_id = event_ids.value(index);

            ensure!(
                event_id == self.events,
                "expected event identifier {}, found {event_id}",
                self.events
            );

            self.events += 1;
        }

        Ok(())
    }

    fn observe_threads(&mut self, batch: &RecordBatch) -> Result<()> {
        if self.threads.is_empty() {
            return Ok(());
        }

        let kinds = batch
            .column_by_name("kind")
            .context("missing kind column")?
            .as_any()
            .downcast_ref::<StringArray>()
            .context("invalid kind column type")?;

        let threads = batch
            .column_by_name("thread_entity_id")
            .context("missing thread_entity_id column")?
            .as_any()
            .downcast_ref::<UInt64Array>()
            .context("invalid thread_entity_id column type")?;

        let related = batch
            .column_by_name("related_entity_id")
            .context("missing related_entity_id column")?
            .as_any()
            .downcast_ref::<UInt64Array>()
            .context("invalid related_entity_id column type")?;

        for index in 0..batch.num_rows() {
            let kind = EventKind::from_name(kinds.value(index)).context("invalid event kind")?;

            for (&tid, observations) in &mut self.threads {
                let entity = thread_entity_id(tid);

                let primary_matches = !threads.is_null(index) && threads.value(index) == entity;

                let related_matches = !related.is_null(index) && related.value(index) == entity;

                match kind {
                    EventKind::SchedulerSwitch => {
                        if primary_matches {
                            observations.switches_out += 1;
                        }

                        if related_matches {
                            observations.switches_in += 1;
                        }
                    }

                    EventKind::SchedulerWakeup if primary_matches => {
                        observations.wakeups += 1;
                    }

                    EventKind::SchedulerMigrate if primary_matches => {
                        observations.migrations += 1;
                    }

                    _ => {}
                }
            }
        }

        Ok(())
    }

    fn verify_thread_coverage(&self) -> Result<()> {
        for (tid, observations) in &self.threads {
            ensure!(
                observations.switches_in > 0,
                "no scheduler switch-in observed for thread {tid}"
            );

            ensure!(
                observations.switches_out > 0,
                "no scheduler switch-out observed for thread {tid}"
            );
        }

        Ok(())
    }

    fn verify_semantics(batch: &RecordBatch, first_event: u64) -> Result<()> {
        let clock_domains = batch
            .column_by_name("clock_domain")
            .context("missing clock_domain column")?
            .as_any()
            .downcast_ref::<StringArray>()
            .context("invalid clock_domain column type")?;

        let sources = batch
            .column_by_name("source")
            .context("missing source column")?
            .as_any()
            .downcast_ref::<StringArray>()
            .context("invalid source column type")?;

        let kinds = batch
            .column_by_name("kind")
            .context("missing kind column")?
            .as_any()
            .downcast_ref::<StringArray>()
            .context("invalid kind column type")?;

        let payload_columns = [
            "instance_id",
            "entity_id",
            "thread_entity_id",
            "related_entity_id",
            "value_i64",
        ]
        .map(|name| {
            batch
                .column_by_name(name)
                .with_context(|| format!("missing {name} column"))
        });
        let [instance, entity, thread, related, value] = payload_columns;
        let columns = [instance?, entity?, thread?, related?, value?];
        let values = columns[4]
            .as_any()
            .downcast_ref::<Int64Array>()
            .context("invalid value_i64 column type")?;

        for index in 0..batch.num_rows() {
            let event_id = first_event + index as u64;

            let domain_name = clock_domains.value(index);
            let source_name = sources.value(index);
            let kind_name = kinds.value(index);

            let domain = ClockDomain::from_name(domain_name).with_context(|| {
                format!("unknown clock domain {domain_name:?} at event {event_id}")
            })?;

            let source = EventSource::from_name(source_name).with_context(|| {
                format!("unknown event source {source_name:?} at event {event_id}")
            })?;

            let kind = EventKind::from_name(kind_name)
                .with_context(|| format!("unknown event kind {kind_name:?} at event {event_id}"))?;

            let expected_source = kind.expected_source();

            ensure!(
                source == expected_source,
                "incompatible event source {source_name:?} \
             for kind {kind_name:?} at event {event_id}: expected {:?}",
                expected_source.as_str()
            );

            let expected_domain = kind.expected_clock_domain();

            ensure!(
                domain == expected_domain,
                "incompatible clock domain {domain_name:?} \
             for kind {kind_name:?} at event {event_id}: expected {:?}",
                expected_domain.as_str()
            );

            let present = columns.map(|column| column.is_valid(index));
            let value = values.is_valid(index).then(|| values.value(index));
            Self::verify_payload(&kind, present, value).with_context(|| {
                format!("invalid payload for {kind_name:?} at event {event_id}")
            })?;
        }

        Ok(())
    }

    fn verify_payload(kind: &EventKind, present: [bool; 5], value: Option<i64>) -> Result<()> {
        // Some(true): required; Some(false): prohibited; None: optional.
        let rules = match kind {
            EventKind::SchedulerSwitch => {
                [Some(false), Some(true), Some(true), Some(true), Some(true)]
            }
            EventKind::SchedulerWakeup => [Some(false), Some(true), Some(true), None, None],
            EventKind::SchedulerMigrate => {
                [Some(false), Some(true), Some(true), Some(false), Some(true)]
            }
            EventKind::GpuUtilization
            | EventKind::GpuMemoryUtilization
            | EventKind::GpuMemoryUsed
            | EventKind::GpuPowerUsage => [
                Some(false),
                Some(true),
                Some(false),
                Some(false),
                Some(true),
            ],
            EventKind::DeviceMarker | EventKind::DeviceRangeBegin | EventKind::DeviceRangeEnd => [
                Some(true),
                Some(false),
                Some(false),
                Some(false),
                Some(true),
            ],
            EventKind::ObservationBegin | EventKind::ObservationEnd => return Ok(()),
        };
        let names = [
            "instance_id",
            "entity_id",
            "thread_entity_id",
            "related_entity_id",
            "value_i64",
        ];
        for ((name, rule), actual) in names.into_iter().zip(rules).zip(present) {
            if let Some(required) = rule {
                ensure!(
                    actual == required,
                    "{name} must {}",
                    if required { "be present" } else { "be null" }
                );
            }
        }
        if let Some(value) = value {
            let valid = match kind {
                EventKind::SchedulerSwitch
                | EventKind::SchedulerMigrate
                | EventKind::GpuPowerUsage => u32::try_from(value).is_ok(),
                EventKind::SchedulerWakeup => (0..i64::from(u32::MAX)).contains(&value),
                EventKind::GpuUtilization | EventKind::GpuMemoryUtilization => {
                    (0..=100).contains(&value)
                }
                EventKind::GpuMemoryUsed => value >= 0,
                EventKind::DeviceMarker
                | EventKind::DeviceRangeBegin
                | EventKind::DeviceRangeEnd
                | EventKind::ObservationBegin
                | EventKind::ObservationEnd => true,
            };
            ensure!(valid, "value_i64 out of range: {value}");
        }
        Ok(())
    }
}

/// Verify a run and optionally require scheduler coverage
/// for specific Linux thread identifiers.
///
/// # Errors
///
/// Returns an error if observation data cannot be opened,
/// decoded, or validated, or if a requested thread lacks
/// scheduler coverage.
pub fn verify(run: &Path, threads: &[u32]) -> Result<Verification> {
    let path = run.join("events.parquet");

    let file = File::open(&path).with_context(|| format!("failed to open {}", path.display()))?;

    let builder = ParquetRecordBatchReaderBuilder::try_new(file)
        .context("failed to read Parquet metadata")?;

    let expected_schema = events_schema();

    ensure!(
        builder.schema().fields() == expected_schema.fields(),
        "observation schema does not match the canonical event schema"
    );

    let expected_rows = u64::try_from(builder.metadata().file_metadata().num_rows())
        .context("invalid Parquet row count")?;

    let reader = builder.build().context("failed to create Parquet reader")?;

    let mut verification = Verification::default();

    for &tid in threads {
        ensure!(tid != 0, "invalid thread identifier 0");

        ensure!(
            verification
                .threads
                .insert(tid, ThreadObservations::default())
                .is_none(),
            "duplicate thread identifier {tid}"
        );
    }

    for batch in reader {
        let batch = batch.context("failed to decode observation batch")?;

        verification.verify_batch(&batch)?;
        verification.observe_threads(&batch)?;
    }

    ensure!(
        verification.events == expected_rows,
        "expected {expected_rows} rows, decoded {}",
        verification.events
    );

    verification.verify_thread_coverage()?;
    Ok(verification)
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc};

    use arrow::{
        array::ArrayRef,
        datatypes::{DataType, Field, Schema},
    };
    use parquet::arrow::ArrowWriter;
    use tempfile::tempdir;

    use aispy::{event::Event, writer::EventWriter};

    use super::*;

    fn write_events(directory: &Path, run_id: Uuid, events: &[Event]) {
        let path = directory.join("events.parquet");

        let mut writer = EventWriter::create(path, run_id).unwrap();

        writer.write(events).unwrap();
        writer.close().unwrap();
    }

    fn write_observation_rows(directory: &Path, run_ids: &[Uuid], event_ids: &[u64]) {
        write_observation_rows_with_vocabulary(
            directory,
            run_ids,
            event_ids,
            "host.monotonic",
            "ebpf",
            "scheduler.switch",
        );
    }

    fn write_observation_rows_with_vocabulary(
        directory: &Path,
        run_ids: &[Uuid],
        event_ids: &[u64],
        clock_domain: &str,
        source: &str,
        kind: &str,
    ) {
        assert_eq!(run_ids.len(), event_ids.len());

        let schema = events_schema();
        let rows = event_ids.len();

        let run_ids =
            FixedSizeBinaryArray::try_from_iter(run_ids.iter().map(Uuid::as_bytes)).unwrap();

        let (instance, entity, thread, related, value) = match kind {
            "scheduler.switch" => (None, Some(1), Some(2), Some(3), Some(0)),
            "scheduler.wakeup" => (None, Some(1), Some(2), None, None),
            "scheduler.migrate" => (None, Some(1), Some(2), None, Some(0)),
            "gpu.utilization"
            | "gpu.memory.utilization"
            | "gpu.memory.used"
            | "gpu.power.usage" => (None, Some(1), None, None, Some(0)),
            "device.marker" | "device.range.begin" | "device.range.end" => {
                (Some(1), None, None, None, Some(-1))
            }
            _ => (None, None, None, None, None),
        };
        let columns: Vec<ArrayRef> = vec![
            Arc::new(run_ids),
            Arc::new(UInt64Array::from(event_ids.to_vec())),
            Arc::new(UInt64Array::from(vec![1_000; rows])),
            Arc::new(StringArray::from(vec![clock_domain; rows])),
            Arc::new(StringArray::from(vec![source; rows])),
            Arc::new(StringArray::from(vec![kind; rows])),
            Arc::new(UInt64Array::from(vec![instance; rows])),
            Arc::new(UInt64Array::from(vec![entity; rows])),
            Arc::new(UInt64Array::from(vec![thread; rows])),
            Arc::new(UInt64Array::from(vec![related; rows])),
            Arc::new(Int64Array::from(vec![value; rows])),
        ];

        let batch = RecordBatch::try_new(schema.clone(), columns).unwrap();

        let file = File::create(directory.join("events.parquet")).unwrap();

        let mut writer = ArrowWriter::try_new(file, schema, None).unwrap();

        writer.write(&batch).unwrap();
        writer.close().unwrap();
    }

    #[test]
    fn valid_observation_file() {
        let directory = tempdir().unwrap();
        let run_id = Uuid::now_v7();

        let events = [
            Event {
                timestamp: 1_000,
                kind: EventKind::SchedulerSwitch,
                entity_id: Some(1),
                thread_entity_id: Some(2),
                related_entity_id: Some(3),
                value_i64: Some(0),
                ..Event::default()
            },
            Event {
                timestamp: 2_000,
                kind: EventKind::SchedulerWakeup,
                entity_id: Some(1),
                thread_entity_id: Some(2),
                ..Event::default()
            },
        ];

        write_events(directory.path(), run_id, &events);

        let result = verify(directory.path(), &[]).unwrap();

        assert_eq!(result.run_id, Some(run_id));
        assert_eq!(result.events, 2);
    }

    #[test]
    fn empty_observation_file() {
        let directory = tempdir().unwrap();

        write_events(directory.path(), Uuid::now_v7(), &[]);

        let result = verify(directory.path(), &[]).unwrap();

        assert_eq!(result.run_id, None);
        assert_eq!(result.events, 0);
    }

    #[test]
    fn missing_observation_file() {
        let directory = tempdir().unwrap();

        assert!(verify(directory.path(), &[]).is_err());
    }

    #[test]
    fn invalid_parquet_file() {
        let directory = tempdir().unwrap();

        fs::write(
            directory.path().join("events.parquet"),
            b"invalid parquet data",
        )
        .unwrap();

        assert!(verify(directory.path(), &[]).is_err());
    }

    #[test]
    fn truncated_parquet_file() {
        let directory = tempdir().unwrap();

        write_events(directory.path(), Uuid::now_v7(), &[Event::default()]);

        let path = directory.path().join("events.parquet");

        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(8)
            .unwrap();

        assert!(verify(directory.path(), &[]).is_err());
    }

    #[test]
    fn incorrect_observation_schema() {
        let directory = tempdir().unwrap();

        let schema = Arc::new(Schema::new(vec![Field::new(
            "event_id",
            DataType::UInt64,
            false,
        )]));

        let batch =
            RecordBatch::try_new(schema.clone(), vec![Arc::new(UInt64Array::from(vec![0]))])
                .unwrap();

        let file = File::create(directory.path().join("events.parquet")).unwrap();

        let mut writer = ArrowWriter::try_new(file, schema, None).unwrap();

        writer.write(&batch).unwrap();
        writer.close().unwrap();

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("observation schema does not match"),
            "{error:#}"
        );
    }

    #[test]
    fn nonzero_initial_event_id() {
        let directory = tempdir().unwrap();
        let run_id = Uuid::now_v7();

        write_observation_rows(directory.path(), &[run_id, run_id], &[1, 2]);

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("expected event identifier 0, found 1"),
            "{error:#}"
        );
    }

    #[test]
    fn discontinuous_event_ids() {
        let directory = tempdir().unwrap();
        let run_id = Uuid::now_v7();

        write_observation_rows(directory.path(), &[run_id, run_id, run_id], &[0, 1, 3]);

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("expected event identifier 2, found 3"),
            "{error:#}"
        );
    }

    #[test]
    fn duplicate_event_ids() {
        let directory = tempdir().unwrap();
        let run_id = Uuid::now_v7();

        write_observation_rows(directory.path(), &[run_id, run_id, run_id], &[0, 1, 1]);

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("expected event identifier 2, found 1"),
            "{error:#}"
        );
    }

    #[test]
    fn mixed_run_ids() {
        let directory = tempdir().unwrap();

        let first_run = Uuid::from_u128(1);
        let second_run = Uuid::from_u128(2);

        write_observation_rows(
            directory.path(),
            &[first_run, first_run, second_run],
            &[0, 1, 2],
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("inconsistent run identifier at event 2"),
            "{error:#}"
        );
    }

    #[test]
    fn multiple_observation_batches() {
        let directory = tempdir().unwrap();
        let run_id = Uuid::now_v7();
        let path = directory.path().join("events.parquet");

        let mut writer = EventWriter::create(&path, run_id).unwrap();

        let events: Vec<Event> = (0..5_000)
            .map(|timestamp| Event {
                timestamp,
                kind: EventKind::SchedulerSwitch,
                entity_id: Some(1),
                thread_entity_id: Some(2),
                related_entity_id: Some(3),
                value_i64: Some(0),
                ..Event::default()
            })
            .collect();

        writer.write(&events).unwrap();
        writer.write(&events).unwrap();
        writer.close().unwrap();

        // Confirm that this fixture actually exercises multiple
        // decoded record batches.
        let file = File::open(&path).unwrap();

        let reader = ParquetRecordBatchReaderBuilder::try_new(file)
            .unwrap()
            .build()
            .unwrap();

        let mut batches = 0;

        for batch in reader {
            batch.unwrap();
            batches += 1;
        }

        assert!(batches > 1);

        let result = verify(directory.path(), &[]).unwrap();

        assert_eq!(result.run_id, Some(run_id));
        assert_eq!(result.events, 10_000);
    }

    #[test]
    fn unknown_clock_domain() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "invalid.clock",
            "ebpf",
            "scheduler.switch",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("unknown clock domain \"invalid.clock\" at event 0"),
            "{error:#}"
        );
    }

    #[test]
    fn unknown_event_source() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "host.monotonic",
            "invalid.source",
            "scheduler.switch",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("unknown event source \"invalid.source\" at event 0"),
            "{error:#}"
        );
    }

    #[test]
    fn unknown_event_kind() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "host.monotonic",
            "ebpf",
            "invalid.kind",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("unknown event kind \"invalid.kind\" at event 0"),
            "{error:#}"
        );
    }

    #[test]
    fn incompatible_event_source() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "host.monotonic",
            "nvml",
            "scheduler.switch",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error.to_string().contains(
                "incompatible event source \"nvml\" \
             for kind \"scheduler.switch\" at event 0: expected \"ebpf\""
            ),
            "{error:#}"
        );
    }

    #[test]
    fn incompatible_host_clock_domain() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "device",
            "ebpf",
            "scheduler.switch",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error.to_string().contains(
                "incompatible clock domain \"device\" \
             for kind \"scheduler.switch\" at event 0: \
             expected \"host.monotonic\""
            ),
            "{error:#}"
        );
    }

    #[test]
    fn incompatible_device_clock_domain() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "host.monotonic",
            "device",
            "device.marker",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error.to_string().contains(
                "incompatible clock domain \"host.monotonic\" \
             for kind \"device.marker\" at event 0: expected \"device\""
            ),
            "{error:#}"
        );
    }

    #[test]
    fn unsupported_cupti_event() {
        let directory = tempdir().unwrap();

        write_observation_rows_with_vocabulary(
            directory.path(),
            &[Uuid::now_v7()],
            &[0],
            "device",
            "cupti",
            "device.marker",
        );

        let error = verify(directory.path(), &[]).unwrap_err();

        assert!(
            error.to_string().contains(
                "incompatible event source \"cupti\" \
             for kind \"device.marker\" at event 0: expected \"device\""
            ),
            "{error:#}"
        );
    }

    #[test]
    fn compatible_event_combinations() {
        let combinations = [
            ("host.monotonic", "ebpf", "scheduler.migrate"),
            ("host.monotonic", "ebpf", "scheduler.wakeup"),
            ("host.monotonic", "ebpf", "scheduler.switch"),
            ("host.monotonic", "semantic", "observation.begin"),
            ("host.monotonic", "semantic", "observation.end"),
            ("host.monotonic", "nvml", "gpu.utilization"),
            ("host.monotonic", "nvml", "gpu.memory.utilization"),
            ("host.monotonic", "nvml", "gpu.memory.used"),
            ("host.monotonic", "nvml", "gpu.power.usage"),
            ("device", "device", "device.marker"),
            ("device", "device", "device.range.begin"),
            ("device", "device", "device.range.end"),
        ];

        for (domain, source, kind) in combinations {
            let directory = tempdir().unwrap();
            let run_id = Uuid::now_v7();

            write_observation_rows_with_vocabulary(
                directory.path(),
                &[run_id],
                &[0],
                domain,
                source,
                kind,
            );

            let result = verify(directory.path(), &[]).unwrap_or_else(|error| {
                panic!(
                    "valid combination rejected: \
                 {domain}, {source}, {kind}: {error:#}"
                )
            });

            assert_eq!(result.run_id, Some(run_id));
            assert_eq!(result.events, 1);
        }
    }

    #[test]
    fn missing_required_payload() {
        let directory = tempdir().unwrap();
        write_events(
            directory.path(),
            Uuid::now_v7(),
            &[Event {
                kind: EventKind::SchedulerSwitch,
                ..Event::default()
            }],
        );
        let error = verify(directory.path(), &[]).unwrap_err();
        assert!(format!("{error:#}").contains("entity_id must be present"));
    }

    #[test]
    fn prohibited_payload() {
        let directory = tempdir().unwrap();
        write_events(
            directory.path(),
            Uuid::now_v7(),
            &[Event {
                kind: EventKind::SchedulerWakeup,
                instance_id: Some(1),
                entity_id: Some(1),
                thread_entity_id: Some(2),
                ..Event::default()
            }],
        );
        let error = verify(directory.path(), &[]).unwrap_err();
        assert!(format!("{error:#}").contains("instance_id must be null"));
    }

    #[test]
    fn payload_numeric_boundaries() {
        for (kind, present, value, valid) in [
            (
                EventKind::SchedulerSwitch,
                [false, true, true, true, true],
                0,
                true,
            ),
            (
                EventKind::SchedulerSwitch,
                [false, true, true, true, true],
                i64::from(u32::MAX),
                true,
            ),
            (
                EventKind::SchedulerSwitch,
                [false, true, true, true, true],
                -1,
                false,
            ),
            (
                EventKind::SchedulerWakeup,
                [false, true, true, false, true],
                i64::from(u32::MAX) - 1,
                true,
            ),
            (
                EventKind::SchedulerWakeup,
                [false, true, true, false, true],
                i64::from(u32::MAX),
                false,
            ),
            (
                EventKind::SchedulerMigrate,
                [false, true, true, false, true],
                i64::from(u32::MAX) + 1,
                false,
            ),
            (
                EventKind::GpuUtilization,
                [false, true, false, false, true],
                100,
                true,
            ),
            (
                EventKind::GpuUtilization,
                [false, true, false, false, true],
                101,
                false,
            ),
            (
                EventKind::GpuMemoryUtilization,
                [false, true, false, false, true],
                -1,
                false,
            ),
            (
                EventKind::GpuMemoryUsed,
                [false, true, false, false, true],
                -1,
                false,
            ),
            (
                EventKind::GpuPowerUsage,
                [false, true, false, false, true],
                i64::from(u32::MAX) + 1,
                false,
            ),
            (
                EventKind::DeviceMarker,
                [true, false, false, false, true],
                i64::MIN,
                true,
            ),
        ] {
            assert_eq!(
                Verification::verify_payload(&kind, present, Some(value)).is_ok(),
                valid,
                "{kind:?}: {value}"
            );
        }
    }

    fn scheduler_switch(prev_tid: u32, next_tid: u32) -> Event {
        Event {
            timestamp: 1_000,
            kind: EventKind::SchedulerSwitch,
            entity_id: Some(0x1000_0000_0000_0000),
            thread_entity_id: Some(thread_entity_id(prev_tid)),
            related_entity_id: Some(thread_entity_id(next_tid)),
            value_i64: Some(0),
            ..Event::default()
        }
    }

    #[test]
    fn verifies_thread_scheduler_coverage() {
        let directory = tempdir().unwrap();

        let events = [
            scheduler_switch(100, 200),
            scheduler_switch(200, 300),
            scheduler_switch(300, 100),
        ];

        write_events(directory.path(), Uuid::now_v7(), &events);

        let result = verify(directory.path(), &[200, 300]).unwrap();

        assert_eq!(result.events, 3);
        assert_eq!(result.threads.len(), 2);

        for tid in [200, 300] {
            let observations = &result.threads[&tid];

            assert_eq!(observations.switches_in, 1);
            assert_eq!(observations.switches_out, 1);
            assert_eq!(observations.wakeups, 0);
            assert_eq!(observations.migrations, 0);
        }
    }

    #[test]
    fn rejects_unobserved_thread() {
        let directory = tempdir().unwrap();

        let events = [scheduler_switch(100, 200), scheduler_switch(200, 100)];

        write_events(directory.path(), Uuid::now_v7(), &events);

        let error = verify(directory.path(), &[300]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("no scheduler switch-in observed for thread 300"),
            "{error:#}"
        );
    }

    #[test]
    fn rejects_thread_without_switch_out() {
        let directory = tempdir().unwrap();

        let events = [scheduler_switch(100, 200)];

        write_events(directory.path(), Uuid::now_v7(), &events);

        let error = verify(directory.path(), &[200]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("no scheduler switch-out observed for thread 200"),
            "{error:#}"
        );
    }

    #[test]
    fn rejects_duplicate_thread_ids() {
        let directory = tempdir().unwrap();

        let events = [scheduler_switch(100, 200), scheduler_switch(200, 100)];

        write_events(directory.path(), Uuid::now_v7(), &events);

        let error = verify(directory.path(), &[200, 200]).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("duplicate thread identifier 200"),
            "{error:#}"
        );
    }

    #[test]
    fn counts_wakeups_and_migrations() {
        let directory = tempdir().unwrap();

        let events = [
            scheduler_switch(100, 200),
            Event {
                timestamp: 2_000,
                kind: EventKind::SchedulerWakeup,
                entity_id: Some(0x1000_0000_0000_0000),
                thread_entity_id: Some(thread_entity_id(200)),
                related_entity_id: Some(thread_entity_id(100)),
                value_i64: Some(0),
                ..Event::default()
            },
            Event {
                timestamp: 3_000,
                kind: EventKind::SchedulerMigrate,
                entity_id: Some(0x1000_0000_0000_0000),
                thread_entity_id: Some(thread_entity_id(200)),
                value_i64: Some(1),
                ..Event::default()
            },
            scheduler_switch(200, 100),
        ];

        write_events(directory.path(), Uuid::now_v7(), &events);

        let result = verify(directory.path(), &[100, 200]).unwrap();

        assert_eq!(result.threads[&200].wakeups, 1);
        assert_eq!(result.threads[&200].migrations, 1);
        assert_eq!(result.threads[&100].wakeups, 0);
        assert_eq!(result.threads[&100].migrations, 0);
    }

    #[test]
    fn verification_without_requested_threads() {
        let directory = tempdir().unwrap();

        let events = [scheduler_switch(100, 200)];

        write_events(directory.path(), Uuid::now_v7(), &events);

        let result = verify(directory.path(), &[]).unwrap();

        assert_eq!(result.events, 1);
        assert!(result.threads.is_empty());
    }
}
