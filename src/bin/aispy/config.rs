//! Runtime configuration for the `aispy` CLI.

use std::{
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use etcetera::base_strategy::{BaseStrategy, choose_base_strategy};
use serde::Deserialize;
use tracing_subscriber::EnvFilter;

/// Runtime configuration for the `aispy` CLI.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub logging: LoggingConfig,
    pub collection: CollectionConfig,
    pub ebpf: EbpfConfig,
    pub nvml: NvmlConfig,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub level: String,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CollectionConfig {
    pub poll_interval_ms: u64,
}

impl Default for CollectionConfig {
    fn default() -> Self {
        Self {
            poll_interval_ms: 10,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EbpfConfig {
    pub enabled: bool,
    pub required: bool,
    pub object: Option<PathBuf>,
}

impl Default for EbpfConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            required: false,
            object: None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NvmlConfig {
    pub enabled: bool,
    pub required: bool,
    pub sample_interval_ms: u64,
}

impl Default for NvmlConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            required: false,
            sample_interval_ms: 100,
        }
    }
}

impl Config {
    /// Load an explicit or automatically discovered configuration.
    ///
    /// Returns the configuration and the path from which it was
    /// loaded, if any.
    ///
    /// # Errors
    ///
    /// Returns an error if configuration discovery, reading,
    /// deserialization, or validation fails.
    pub fn load(explicit: Option<&Path>) -> Result<(Self, Option<PathBuf>)> {
        if let Some(path) = explicit {
            let config = Self::from_file(path)?;
            return Ok((config, Some(path.to_path_buf())));
        }

        for path in config_paths()? {
            match fs::read_to_string(&path) {
                Ok(contents) => {
                    let config = Self::parse(&contents, &path)?;
                    return Ok((config, Some(path)));
                }

                Err(error) if error.kind() == ErrorKind::NotFound => {}

                Err(error) => {
                    return Err(error).with_context(|| {
                        format!("failed to read configuration {}", path.display())
                    });
                }
            }
        }

        let config = Self::default();
        config.validate()?;

        Ok((config, None))
    }

    fn from_file(path: &Path) -> Result<Self> {
        let contents = fs::read_to_string(path)
            .with_context(|| format!("failed to read configuration {}", path.display()))?;

        Self::parse(&contents, path)
    }

    fn parse(contents: &str, path: &Path) -> Result<Self> {
        let mut config: Self = toml::from_str(contents)
            .with_context(|| format!("invalid configuration {}", path.display()))?;

        if let Some(object) = &mut config.ebpf.object {
            ensure!(
                !object.as_os_str().is_empty(),
                "ebpf.object must not be empty"
            );

            if object.is_relative() {
                let absolute = std::path::absolute(path)?;
                let directory = absolute
                    .parent()
                    .context("configuration has no parent directory")?;

                *object = directory.join(&*object);
            }
        }

        config
            .validate()
            .with_context(|| format!("invalid configuration {}", path.display()))?;

        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.collection.poll_interval_ms > 0,
            "collection.poll_interval_ms must be greater than zero"
        );

        ensure!(
            self.nvml.sample_interval_ms > 0,
            "nvml.sample_interval_ms must be greater than zero"
        );

        ensure!(
            !self.ebpf.required || self.ebpf.enabled,
            "ebpf.required cannot be true when ebpf.enabled is false"
        );

        ensure!(
            !self.nvml.required || self.nvml.enabled,
            "nvml.required cannot be true when nvml.enabled is false"
        );

        ensure!(
            !self.ebpf.required || self.ebpf.object.is_some(),
            "ebpf.object must be configured when ebpf.required is true"
        );

        if let Some(object) = &self.ebpf.object {
            ensure!(
                !object.as_os_str().is_empty(),
                "ebpf.object must not be empty"
            );
        }

        EnvFilter::try_new(&self.logging.level).context("invalid logging.level filter")?;

        Ok(())
    }
}

/// Return configuration candidates in descending priority.
fn config_paths() -> Result<Vec<PathBuf>> {
    let strategy = choose_base_strategy()
        .map_err(|error| anyhow::anyhow!("failed to determine configuration directory: {error}"))?;

    let mut paths = vec![strategy.config_dir().join("aispy/config.toml")];

    let system_dirs = env::var_os("XDG_CONFIG_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());

    paths.extend(
        env::split_paths(&system_dirs)
            .filter(|directory| directory.is_absolute())
            .map(|directory| directory.join("aispy/config.toml")),
    );

    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_configuration_is_valid() {
        let config = Config::default();

        config.validate().unwrap();

        assert_eq!(config.logging.level, "info");
        assert_eq!(config.collection.poll_interval_ms, 10);
        assert_eq!(config.nvml.sample_interval_ms, 100);
        assert!(config.ebpf.enabled);
        assert!(config.nvml.enabled);
        assert!(!config.ebpf.required);
        assert!(!config.nvml.required);
        assert!(config.ebpf.object.is_none());
    }

    #[test]
    fn empty_configuration_uses_defaults() {
        let config = Config::parse("", Path::new("/tmp/config.toml")).unwrap();

        assert_eq!(config.logging.level, "info");
        assert_eq!(config.collection.poll_interval_ms, 10);
    }

    #[test]
    fn partial_configuration_preserves_defaults() {
        let config =
            Config::parse("[nvml]\nenabled = false", Path::new("/tmp/config.toml")).unwrap();

        assert!(!config.nvml.enabled);
        assert_eq!(config.nvml.sample_interval_ms, 100);
        assert!(config.ebpf.enabled);
    }

    #[test]
    fn unknown_section_is_rejected() {
        assert!(
            Config::parse("[unknown]\nenabled = true", Path::new("/tmp/config.toml"),).is_err()
        );
    }

    #[test]
    fn unknown_setting_is_rejected() {
        assert!(
            Config::parse("[nvml]\ninterval_ms = 100", Path::new("/tmp/config.toml"),).is_err()
        );
    }

    #[test]
    fn zero_poll_interval_is_rejected() {
        assert!(
            Config::parse(
                "[collection]\npoll_interval_ms = 0",
                Path::new("/tmp/config.toml"),
            )
            .is_err()
        );
    }

    #[test]
    fn zero_sample_interval_is_rejected() {
        assert!(
            Config::parse(
                "[nvml]\nsample_interval_ms = 0",
                Path::new("/tmp/config.toml"),
            )
            .is_err()
        );
    }

    #[test]
    fn disabled_required_collector_is_rejected() {
        assert!(
            Config::parse(
                "[ebpf]\nenabled = false\nrequired = true",
                Path::new("/tmp/config.toml"),
            )
            .is_err()
        );
    }

    #[test]
    fn required_ebpf_without_object_is_rejected() {
        assert!(Config::parse("[ebpf]\nrequired = true", Path::new("/tmp/config.toml"),).is_err());
    }

    #[test]
    fn relative_object_path_is_resolved() {
        let config = Config::parse(
            "[ebpf]\nobject = \"aispy-ebpf\"",
            Path::new("/etc/aispy/config.toml"),
        )
        .unwrap();

        assert_eq!(
            config.ebpf.object,
            Some(PathBuf::from("/etc/aispy/aispy-ebpf"))
        );
    }

    #[test]
    fn absolute_object_path_is_preserved() {
        let config = Config::parse(
            "[ebpf]\nobject = \"/opt/aispy/aispy-ebpf\"",
            Path::new("/etc/aispy/config.toml"),
        )
        .unwrap();

        assert_eq!(
            config.ebpf.object,
            Some(PathBuf::from("/opt/aispy/aispy-ebpf"))
        );
    }

    #[test]
    fn explicit_configuration_is_loaded() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");

        fs::write(&path, "[logging]\nlevel = \"debug\"").unwrap();

        let (config, source) = Config::load(Some(&path)).unwrap();

        assert_eq!(config.logging.level, "debug");
        assert_eq!(source, Some(path));
    }

    #[test]
    fn missing_explicit_configuration_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing.toml");

        assert!(Config::load(Some(&path)).is_err());
    }

    #[test]
    fn malformed_configuration_is_rejected() {
        assert!(Config::parse("[logging", Path::new("/tmp/config.toml"),).is_err());
    }

    #[test]
    fn empty_object_path_is_rejected() {
        assert!(Config::parse("[ebpf]\nobject = \"\"", Path::new("/tmp/config.toml"),).is_err());
    }
}
