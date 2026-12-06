//! Profiles of spec section 7: types, loading, resolution and `gllmh check`.
//!
//! Owner: M1.1. Unit generation (`gllmh build`) is `crate::units` (M1.2).

mod model;
mod system;
mod validate;

pub use model::*;
pub use validate::{LoadedRuntime, Violation, validate};

use crate::paths::ConfigDirArg;

/// `gllmh check --profile <name>`.
#[derive(Debug, Clone, clap::Args)]
pub struct CheckArgs {
    #[command(flatten)]
    pub instance: crate::paths::InstanceArg,
    /// The runtime_profile to validate.
    #[arg(long)]
    pub profile: String,
    /// Skip the checks that need real system users and file modes.
    #[arg(long)]
    pub dev: bool,
    #[command(flatten)]
    pub config: ConfigDirArg,
}

pub async fn check(args: CheckArgs) -> anyhow::Result<()> {
    let result = tokio::task::spawn_blocking(move || {
        validate(&args.config.resolve(args.instance.instance.as_deref()), &args.profile, args.dev)
    })
    .await?;
    if let Err(violations) = result {
        for violation in &violations {
            eprintln!("{violation}");
        }
        anyhow::bail!("profile validation failed ({} violation(s))", violations.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
