//! Structural verification of persisted observation data.

use std::{fs::File, path::Path};

use anyhow::{Context, Result, ensure};
use arrow::{
    array::{Array, FixedSizeBinaryArray, UInt64Array},
    record_batch::RecordBatch,
};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use uuid::Uuid;

use aispy::writer::events_schema;

#[derive(Debug, Default)]
pub struct Verification {
    pub run_id: Option<Uuid>,
    pub events: u64,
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
}

/// Verify the structural integrity of a run's observation file.
///
/// # Errors
///
/// Returns an error if the observation file cannot be opened,
/// decoded, or validated against the canonical event schema.
pub fn verify(run: &Path) -> Result<Verification> {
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

    for batch in reader {
        let batch = batch.context("failed to decode observation batch")?;

        verification.verify_batch(&batch)?;
    }

    ensure!(
        verification.events == expected_rows,
        "expected {expected_rows} rows, decoded {}",
        verification.events
    );

    Ok(verification)
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use tempfile::tempdir;

    use aispy::{
        event::{Event, EventKind},
        writer::EventWriter,
    };

    use super::*;

    fn write_events(directory: &Path, run_id: Uuid, events: &[Event]) {
        let path = directory.join("events.parquet");

        let mut writer = EventWriter::create(path, run_id).unwrap();

        writer.write(events).unwrap();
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
                ..Event::default()
            },
            Event {
                timestamp: 2_000,
                kind: EventKind::SchedulerWakeup,
                ..Event::default()
            },
        ];

        write_events(directory.path(), run_id, &events);

        let result = verify(directory.path()).unwrap();

        assert_eq!(result.run_id, Some(run_id));
        assert_eq!(result.events, 2);
    }

    #[test]
    fn empty_observation_file() {
        let directory = tempdir().unwrap();

        write_events(directory.path(), Uuid::now_v7(), &[]);

        let result = verify(directory.path()).unwrap();

        assert_eq!(result.run_id, None);
        assert_eq!(result.events, 0);
    }

    #[test]
    fn missing_observation_file() {
        let directory = tempdir().unwrap();

        assert!(verify(directory.path()).is_err());
    }

    #[test]
    fn invalid_parquet_file() {
        let directory = tempdir().unwrap();

        fs::write(
            directory.path().join("events.parquet"),
            b"invalid parquet data",
        )
        .unwrap();

        assert!(verify(directory.path()).is_err());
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

        assert!(verify(directory.path()).is_err());
    }
}
