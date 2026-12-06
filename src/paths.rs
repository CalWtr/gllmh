//! Fixed paths and file names of spec section 5 (Who owns what), plus the
//! dev-mode overrides. Every module takes its paths from here.

use std::path::{Path, PathBuf};

/// Profiles, one directory per type (section 7). Only the broker reads them.
pub const DEFAULT_CONFIG_DIR: &str = "/etc/gllmh";
/// Env override for the config dir (dev and tests).
pub const ENV_CONFIG_DIR: &str = "GLLMH_CONFIG_DIR";
/// One socket per user, created by systemd (or the broker in dev mode).
pub const DEFAULT_RUN_DIR: &str = "/run/gllmh/users";
/// Env override for the user socket dir.
pub const ENV_RUN_DIR: &str = "GLLMH_RUN_DIR";
pub const DEFAULT_BROKER_DB: &str = "/var/lib/gllmh/broker.db";
/// `user_profile.user_data_store` default, relative to the system user's home.
pub const DEFAULT_USER_DATA_STORE: &str = "~/.gllmh";
/// Default binary path in generated units.
pub const DEFAULT_BIN: &str = "/usr/bin/gllmh";

pub const STORE_DB: &str = "store.db";
pub const LOCAL_SOCK: &str = "local.sock";
pub const SERVICES_DIR: &str = "services";

/// Profile directories under the config dir, one per type.
pub mod profile_dirs {
    pub const RUNTIME: &str = "runtime";
    pub const USER: &str = "user";
    pub const LLM: &str = "llm";
    pub const COMPOSER: &str = "composer";
    pub const TOOL: &str = "tool";
}

/// EXTENSION: optional runtime namespace for paths and systemd units.
#[derive(Debug, Clone, clap::Args)]
pub struct InstanceArg {
    /// Runtime instance name (1–32 lowercase ASCII letters, digits or underscores).
    #[arg(long, env = "GLLMH_INSTANCE", value_parser = validate_instance)]
    pub instance: Option<String>,
}

fn validate_instance(value: &str) -> Result<String, String> {
    if (1..=32).contains(&value.len())
        && value.bytes().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'_')
    {
        Ok(value.to_owned())
    } else {
        Err("instance must match [a-z0-9_]{1,32}".into())
    }
}

/// EXTENSION: systemd namespace; no instance retains section 7's names.
pub fn unit_prefix(instance: Option<&str>) -> String {
    instance.map_or_else(|| "gllmh".into(), |name| format!("gllmh-{name}"))
}

/// EXTENSION: instance-specific configuration root.
pub fn default_config_dir(instance: Option<&str>) -> PathBuf {
    instance.map_or_else(|| DEFAULT_CONFIG_DIR.into(), |name| Path::new(DEFAULT_CONFIG_DIR).join(name))
}

/// EXTENSION: instance-specific broker socket directory.
pub fn default_run_dir(instance: Option<&str>) -> PathBuf {
    runtime_users_dir(Path::new("/run"), instance)
}

/// EXTENSION: users directory below a runtime root, also used for XDG dev paths.
pub fn runtime_users_dir(root: &Path, instance: Option<&str>) -> PathBuf {
    let root = root.join("gllmh");
    instance.map_or_else(|| root.clone(), |name| root.join(name)).join("users")
}

/// EXTENSION: instance-specific broker database default.
pub fn default_broker_db(instance: Option<&str>) -> PathBuf {
    instance.map_or_else(|| DEFAULT_BROKER_DB.into(), |name| Path::new("/var/lib/gllmh").join(name).join("broker.db"))
}

/// `--config-dir`, shared by the commands that read profiles.
#[derive(Debug, Clone, clap::Args)]
pub struct ConfigDirArg {
    /// Directory holding the profiles, one subdirectory per profile type.
    #[arg(long = "config-dir", env = ENV_CONFIG_DIR)]
    pub config_dir: Option<PathBuf>,
}

/// `--run-dir`, shared by the broker and the valet.
#[derive(Debug, Clone, clap::Args)]
pub struct RunDirArg {
    /// Directory of the per-user broker sockets.
    #[arg(long = "run-dir", env = ENV_RUN_DIR)]
    pub run_dir: Option<PathBuf>,
}

impl ConfigDirArg {
    /// EXTENSION: resolve explicit overrides before the instance default.
    pub fn resolve(&self, instance: Option<&str>) -> PathBuf {
        self.config_dir.clone().unwrap_or_else(|| default_config_dir(instance))
    }
}

impl RunDirArg {
    /// EXTENSION: resolve explicit overrides before the instance default.
    pub fn resolve(&self, instance: Option<&str>) -> PathBuf {
        self.run_dir.clone().unwrap_or_else(|| default_run_dir(instance))
    }

    /// EXTENSION: dev fallback below XDG_RUNTIME_DIR, with instance namespacing.
    pub fn resolve_dev(&self, instance: Option<&str>) -> PathBuf {
        self.run_dir
            .clone()
            .or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(|root| runtime_users_dir(Path::new(&root), instance)))
            .unwrap_or_else(|| default_run_dir(instance))
    }
}

/// `<run_dir>/<user>.sock`.
pub fn user_socket(run_dir: &Path, user: &str) -> PathBuf {
    run_dir.join(format!("{user}.sock"))
}

/// `<user_data_store>/store.db`.
pub fn store_db(user_data_store: &Path) -> PathBuf {
    user_data_store.join(STORE_DB)
}

/// `<user_data_store>/local.sock`.
pub fn local_socket(user_data_store: &Path) -> PathBuf {
    user_data_store.join(LOCAL_SOCK)
}

/// `<user_data_store>/services/<name>.sock`.
pub fn service_socket(user_data_store: &Path, service: &str) -> PathBuf {
    user_data_store.join(SERVICES_DIR).join(format!("{service}.sock"))
}

/// `<user_data_store>/services/<name>.json`.
pub fn service_config(user_data_store: &Path, service: &str) -> PathBuf {
    user_data_store.join(SERVICES_DIR).join(format!("{service}.json"))
}

/// EXTENSION: instance-aware systemd unit name of a service: `gllmh-service-<owner>::<service>.service`.
pub fn service_unit(instance: Option<&str>, owner: &str, service: &str) -> String {
    format!("{}-service-{owner}::{service}.service", unit_prefix(instance))
}

/// Expand a leading `~` against `home`.
pub fn expand_home(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// The default local.sock of the calling user: `$HOME/.gllmh/local.sock`.
pub fn default_local_socket() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    local_socket(&expand_home(Path::new(DEFAULT_USER_DATA_STORE), &home))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_names_are_validated_by_clap() {
        use clap::Parser;
        #[derive(Debug, Parser)]
        struct Args {
            #[command(flatten)]
            instance: InstanceArg,
        }
        for bad in ["a-b", "A", "", &"a".repeat(33), "a/b", "a:b"] {
            assert!(Args::try_parse_from(["test", "--instance", bad]).is_err(), "{bad:?}");
        }
        for good in ["a", "0_", &"a".repeat(32)] {
            assert_eq!(
                Args::try_parse_from(["test", "--instance", good]).unwrap().instance.instance.as_deref(),
                Some(good)
            );
        }
    }

    #[test]
    fn instance_defaults_and_explicit_overrides() {
        assert_eq!(unit_prefix(None), "gllmh");
        assert_eq!(unit_prefix(Some("test")), "gllmh-test");
        assert_eq!(default_config_dir(None), Path::new(DEFAULT_CONFIG_DIR));
        assert_eq!(default_config_dir(Some("test")), Path::new("/etc/gllmh/test"));
        assert_eq!(default_run_dir(None), Path::new(DEFAULT_RUN_DIR));
        assert_eq!(default_run_dir(Some("test")), Path::new("/run/gllmh/test/users"));
        assert_eq!(default_broker_db(None), Path::new(DEFAULT_BROKER_DB));
        assert_eq!(default_broker_db(Some("test")), Path::new("/var/lib/gllmh/test/broker.db"));
        assert_eq!(runtime_users_dir(Path::new("/xdg"), None), Path::new("/xdg/gllmh/users"));
        assert_eq!(runtime_users_dir(Path::new("/xdg"), Some("test")), Path::new("/xdg/gllmh/test/users"));
        assert_eq!(service_unit(Some("test"), "agent", "timer"), "gllmh-test-service-agent::timer.service");
        assert_eq!(ConfigDirArg { config_dir: None }.resolve(Some("test")), default_config_dir(Some("test")));
        assert_eq!(RunDirArg { run_dir: None }.resolve(Some("test")), default_run_dir(Some("test")));
        let explicit = PathBuf::from("/explicit");
        assert_eq!(ConfigDirArg { config_dir: Some(explicit.clone()) }.resolve(Some("test")), explicit);
        let run = RunDirArg { run_dir: Some(explicit.clone()) };
        assert_eq!(run.resolve(Some("test")), explicit);
        assert_eq!(run.resolve_dev(Some("test")), explicit);
    }

    #[test]
    fn expands_home() {
        assert_eq!(expand_home(Path::new("~/.gllmh"), Path::new("/home/a")), PathBuf::from("/home/a/.gllmh"));
        assert_eq!(expand_home(Path::new("/srv/x"), Path::new("/home/a")), PathBuf::from("/srv/x"));
        assert_eq!(service_unit(None, "agent", "timer"), "gllmh-service-agent::timer.service");
    }
}
