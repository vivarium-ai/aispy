//! Diagnostic logging for the `aispy` CLI.

use std::env;
use std::io::{self, IsTerminal};

use anyhow::{Context, Result};
use tracing_subscriber::EnvFilter;

use crate::config::LoggingConfig;

/// Initialize the global diagnostic logging subscriber.
///
/// Filter precedence:
///
/// 1. Explicit command-line filter.
/// 2. `RUST_LOG` environment variable.
/// 3. Configuration file or application default.
///
/// # Errors
///
/// Returns an error if the filter is invalid or the global
/// subscriber cannot be initialized.
pub fn init(config: &LoggingConfig, filter: Option<&str>) -> Result<()> {
    let filter = resolve_filter(&config.level, filter, env::var(EnvFilter::DEFAULT_ENV))?;

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .with_ansi(io::stderr().is_terminal())
        .with_target(true)
        .try_init()
        .map_err(|error| anyhow::anyhow!("failed to initialize logging: {error}"))?;

    Ok(())
}

/// Resolve the effective logging filter.
fn resolve_filter(
    configured: &str,
    explicit: Option<&str>,
    environment: Result<String, env::VarError>,
) -> Result<EnvFilter> {
    if let Some(filter) = explicit {
        return EnvFilter::try_new(filter).context("invalid command-line logging filter");
    }

    match environment {
        Ok(filter) => EnvFilter::try_new(filter).context("invalid RUST_LOG filter"),

        Err(env::VarError::NotPresent) => {
            EnvFilter::try_new(configured).context("invalid configured logging filter")
        }

        Err(error) => Err(error).context("failed to read RUST_LOG"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_filter_is_used_by_default() {
        let filter = resolve_filter("info", None, Err(env::VarError::NotPresent)).unwrap();

        assert_eq!(filter.to_string(), "info");
    }

    #[test]
    fn environment_overrides_configuration() {
        let filter = resolve_filter("info", None, Ok("debug".into())).unwrap();

        assert_eq!(filter.to_string(), "debug");
    }

    #[test]
    fn explicit_filter_overrides_environment() {
        let filter = resolve_filter("info", Some("trace"), Ok("debug".into())).unwrap();

        assert_eq!(filter.to_string(), "trace");
    }

    #[test]
    fn explicit_filter_overrides_configuration() {
        let filter = resolve_filter("info", Some("warn"), Err(env::VarError::NotPresent)).unwrap();

        assert_eq!(filter.to_string(), "warn");
    }

    #[test]
    fn module_specific_filter_is_supported() {
        let filter = resolve_filter(
            "info",
            Some("warn,aispy=debug"),
            Err(env::VarError::NotPresent),
        )
        .unwrap();

        let directives = filter.to_string();

        assert!(directives.contains("warn"));
        assert!(directives.contains("aispy=debug"));
    }

    #[test]
    fn invalid_explicit_filter_is_rejected() {
        assert!(
            resolve_filter(
                "info",
                Some("aispy=invalid"),
                Err(env::VarError::NotPresent),
            )
            .is_err()
        );
    }

    #[test]
    fn invalid_environment_filter_is_rejected() {
        assert!(resolve_filter("info", None, Ok("aispy=invalid".into()),).is_err());
    }

    #[test]
    fn invalid_configured_filter_is_rejected() {
        assert!(resolve_filter("aispy=invalid", None, Err(env::VarError::NotPresent),).is_err());
    }

    #[test]
    fn invalid_environment_is_ignored_when_explicit() {
        let filter = resolve_filter("info", Some("debug"), Ok("aispy=invalid".into())).unwrap();

        assert_eq!(filter.to_string(), "debug");
    }
}
