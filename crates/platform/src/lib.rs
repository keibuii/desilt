//! Talks to the operating system. Never decides what may be removed.

#![deny(clippy::print_stdout, clippy::print_stderr)]

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod remover;
#[cfg(target_os = "macos")]
pub mod tools;

#[cfg(target_os = "macos")]
use std::env;
#[cfg(target_os = "macos")]
use std::ffi::OsString;
#[cfg(target_os = "macos")]
use std::path::Path;

#[cfg(target_os = "macos")]
use desilt_core::guard::Policy;
#[cfg(target_os = "macos")]
use desilt_core::ports::{PortError, ReadPorts, RunningApps};

#[cfg(target_os = "macos")]
use crate::macos::{
    apps::MacApps,
    locator::MacLocator,
    meter::MacMeter,
    paths::{MacPaths, policy_for},
    prechecks::{MacPrechecks, uv_config_files},
    space::MacSpace,
};
#[cfg(target_os = "macos")]
use crate::tools::Tools;

/// Every port of one home folder on this Mac, and the policy that goes with them.
#[cfg(target_os = "macos")]
pub struct MacPlatform {
    policy: Policy,
    paths: MacPaths,
    locator: MacLocator,
    meter: MacMeter,
    apps: Box<dyn RunningApps>,
    space: MacSpace,
    prechecks: MacPrechecks,
}

#[cfg(target_os = "macos")]
impl MacPlatform {
    /// Reads the environment, which nothing else here does. Tools are looked for in
    /// `search_path`. Every port gets the home as the policy spells it.
    pub fn new(home: &Path, search_path: OsString) -> Result<Self, PortError> {
        let policy = policy_for(home)?;
        let home = policy.home.clone();
        let tools = Tools {
            home: home.clone(),
            search_path,
        };
        Ok(MacPlatform {
            paths: MacPaths { home: home.clone() },
            locator: MacLocator {
                home: home.clone(),
                tools: tools.clone(),
            },
            meter: MacMeter::default(),
            apps: Box::new(MacApps),
            prechecks: prechecks(&home),
            space: MacSpace { home, tools },
            policy,
        })
    }

    /// For tests: a program that a rule names, such as `cargo`, may well run while they do.
    pub fn with_apps(mut self, apps: Box<dyn RunningApps>) -> Self {
        self.apps = apps;
        self
    }

    /// What the guard holds every path against.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// What `survey` reads through.
    pub fn read_ports(&self) -> ReadPorts<'_> {
        ReadPorts {
            paths: &self.paths,
            locator: &self.locator,
            meter: &self.meter,
            apps: self.apps.as_ref(),
            space: &self.space,
            prechecks: &self.prechecks,
        }
    }
}

#[cfg(target_os = "macos")]
fn prechecks(home: &Path) -> MacPrechecks {
    let link_mode = env::var_os("UV_LINK_MODE");
    let [config_home, config_dirs, config_file] =
        ["XDG_CONFIG_HOME", "XDG_CONFIG_DIRS", "UV_CONFIG_FILE"].map(env::var_os);
    MacPrechecks {
        env_link_mode: link_mode.map(|mode| mode.to_string_lossy().into_owned()),
        config_files: uv_config_files(
            home,
            config_home.as_deref(),
            config_dirs.as_deref(),
            config_file.as_deref(),
        ),
    }
}
