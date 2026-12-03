use std::{ffi::OsString, path::PathBuf};

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "aispy",
    version,
    about = "Performance instrumentation and analysis for heterogeneous workloads"
)]
pub struct Cli {
    /// Path to the runtime configuration file.
    #[arg(short, long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Override the diagnostic logging filter.
    ///
    /// Accepts tracing filter directives, such as "info",
    /// "debug", or "warn,aispy=debug".
    #[arg(long, global = true, value_name = "FILTER")]
    pub log_level: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Launch a workload under `aispy` and capture observations.
    ///
    /// `aispy` starts the target process, enables the configured collectors,
    /// records observations, and writes the resulting run data.
    Run {
        #[arg(short, long)]
        output: Option<PathBuf>,

        #[arg(required = true, trailing_var_arg = true)]
        command: Vec<OsString>,
    },

    /// Attach to an already-running process and begin collecting observations.
    ///
    /// Use this when the workload was started without `aispy run` and you want
    /// to begin observation without restarting it.
    Collect {
        #[arg(long)]
        pid: u32,

        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Verify the integrity and internal consistency of a captured run.
    ///
    /// Optionally require scheduler observations for specific Linux threads.
    Verify {
        run: PathBuf,

        /// Linux thread ID for which scheduler observations are required.
        #[arg(long = "thread", value_name = "TID",
          value_parser = clap::value_parser!(u32).range(1..))]
        threads: Vec<u32>,
    },

    /// Analyze a completed run for performance bottlenecks.
    ///
    /// Examines captured observations to identify critical-path delays,
    /// resource bottlenecks, contention, queueing, and other throughput limits.
    Analyze { run: PathBuf },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn global_arguments_are_optional() {
        let cli = Cli::try_parse_from(["aispy", "run", "--", "./workload"]).unwrap();

        assert!(cli.config.is_none());
        assert!(cli.log_level.is_none());
    }

    #[test]
    fn global_arguments_before_subcommand() {
        let cli = Cli::try_parse_from([
            "aispy",
            "--config",
            "config.toml",
            "--log-level",
            "debug",
            "run",
            "--",
            "./workload",
        ])
        .unwrap();

        assert_eq!(cli.config, Some(PathBuf::from("config.toml")));
        assert_eq!(cli.log_level.as_deref(), Some("debug"));
    }

    #[test]
    fn global_arguments_after_subcommand() {
        let cli = Cli::try_parse_from([
            "aispy",
            "run",
            "--config",
            "config.toml",
            "--log-level",
            "debug",
            "--",
            "./workload",
        ])
        .unwrap();

        assert_eq!(cli.config, Some(PathBuf::from("config.toml")));
        assert_eq!(cli.log_level.as_deref(), Some("debug"));
    }

    #[test]
    fn short_config_argument_is_supported() {
        let cli =
            Cli::try_parse_from(["aispy", "-c", "config.toml", "verify", "runs/example"]).unwrap();

        assert_eq!(cli.config, Some(PathBuf::from("config.toml")));
    }

    #[test]
    fn collect_accepts_global_arguments() {
        let cli = Cli::try_parse_from([
            "aispy",
            "collect",
            "--pid",
            "12345",
            "--config",
            "config.toml",
            "--log-level",
            "debug",
        ])
        .unwrap();

        assert_eq!(cli.config, Some(PathBuf::from("config.toml")));
        assert_eq!(cli.log_level.as_deref(), Some("debug"));

        assert!(matches!(cli.command, Command::Collect { pid: 12345, .. }));
    }

    #[test]
    fn verify_accepts_global_arguments() {
        let cli = Cli::try_parse_from([
            "aispy",
            "verify",
            "--config",
            "config.toml",
            "--log-level",
            "trace",
            "runs/example",
        ])
        .unwrap();

        assert_eq!(cli.config, Some(PathBuf::from("config.toml")));
        assert_eq!(cli.log_level.as_deref(), Some("trace"));

        assert!(matches!(cli.command, Command::Verify { .. }));
    }

    #[test]
    fn analyze_accepts_global_arguments() {
        let cli = Cli::try_parse_from([
            "aispy",
            "analyze",
            "--config",
            "config.toml",
            "--log-level",
            "warn",
            "runs/example",
        ])
        .unwrap();

        assert_eq!(cli.config, Some(PathBuf::from("config.toml")));
        assert_eq!(cli.log_level.as_deref(), Some("warn"));

        assert!(matches!(cli.command, Command::Analyze { .. }));
    }

    #[test]
    fn workload_arguments_are_preserved() {
        let cli = Cli::try_parse_from([
            "aispy",
            "--log-level",
            "debug",
            "run",
            "--",
            "./aispy-test",
            "--threads",
            "4",
            "--config",
            "workload.toml",
            "--log-level",
            "warn",
        ])
        .unwrap();

        assert!(cli.config.is_none());
        assert_eq!(cli.log_level.as_deref(), Some("debug"));

        let Command::Run { command, .. } = cli.command else {
            panic!("expected Run command");
        };

        assert_eq!(
            command,
            [
                "./aispy-test",
                "--threads",
                "4",
                "--config",
                "workload.toml",
                "--log-level",
                "warn",
            ]
            .map(OsString::from)
            .to_vec()
        );
    }

    #[test]
    fn compound_logging_filter_is_preserved() {
        let cli = Cli::try_parse_from([
            "aispy",
            "--log-level",
            "warn,aispy=debug",
            "verify",
            "runs/example",
        ])
        .unwrap();

        assert_eq!(cli.log_level.as_deref(), Some("warn,aispy=debug"));
    }

    #[test]
    fn verify_accepts_thread_ids() {
        let cli = Cli::try_parse_from([
            "aispy", "verify", "run", "--thread", "1234", "--thread", "5678",
        ])
        .unwrap();

        match cli.command {
            Command::Verify { run, threads } => {
                assert_eq!(run, PathBuf::from("run"));
                assert_eq!(threads, vec![1234, 5678]);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn verify_rejects_zero_thread_id() {
        assert!(Cli::try_parse_from(["aispy", "verify", "run", "--thread", "0",]).is_err());
    }
}
