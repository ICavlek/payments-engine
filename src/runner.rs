use std::io::{Read, Write};

use crate::engine::Engine;
use crate::error::AppError;
use crate::transaction::read_transactions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Report {
    pub processed: u64,
    pub skipped: u64,
}

/// Streams CSV rows through a fresh engine. Every row that cannot be parsed
/// or is rejected by the engine is reported on `warnings` and counted, never
/// dropped silently.
pub fn process_stream<R: Read, W: Write>(
    input: R,
    warnings: &mut W,
) -> Result<(Engine, Report), AppError> {
    let mut engine = Engine::new();
    let mut report = Report::default();

    for (index, row) in read_transactions(input).enumerate() {
        let record = index + 1;
        let outcome = match row {
            Ok(transaction) => engine
                .process(transaction)
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match outcome {
            Ok(()) => report.processed += 1,
            Err(message) => {
                report.skipped += 1;
                writeln!(warnings, "warning: record {record} skipped: {message}")?;
            }
        }
    }
    Ok((engine, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(input: &str) -> (Engine, Report, String) {
        let mut warnings = Vec::new();
        let (engine, report) = process_stream(input.as_bytes(), &mut warnings).unwrap();
        (engine, report, String::from_utf8(warnings).unwrap())
    }

    #[test]
    fn counts_processed_rows_without_warnings() {
        let (engine, report, warnings) =
            run("type,client,tx,amount\ndeposit,1,1,1.0\ndeposit,2,2,2.0\n");

        assert_eq!(
            report,
            Report {
                processed: 2,
                skipped: 0
            }
        );
        assert_eq!(engine.accounts().count(), 2);
        assert!(warnings.is_empty());
    }

    #[test]
    fn warns_about_unparsable_and_rejected_rows_and_continues() {
        let (engine, report, warnings) = run("type,client,tx,amount\n\
             bogus,1,1,1.0\n\
             withdrawal,1,2,5.0\n\
             deposit,1,3,1.0\n");

        assert_eq!(
            report,
            Report {
                processed: 1,
                skipped: 2
            }
        );
        assert_eq!(engine.accounts().count(), 1);
        assert!(warnings.contains("record 1 skipped"));
        assert!(warnings.contains("record 2 skipped: insufficient available funds"));
        assert!(!warnings.contains("record 3"));
    }
}
