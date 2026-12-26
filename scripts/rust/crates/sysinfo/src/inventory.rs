use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use workstation::blocks;

pub const HARDWARE_KEYS: &[&str] = &[
    "cpu",
    "cpu_cooler",
    "motherboard",
    "gpu",
    "memory",
    "storage",
    "case",
    "power_supply",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    pub hostname: String,
    pub profiles: Vec<String>,
    pub hardware: BTreeMap<String, String>,
}
impl Host {
    pub fn resolved_hardware(&self) -> BTreeMap<String, String> {
        let mut values = default_hardware();
        values.extend(self.hardware.clone());
        values
    }
}
pub fn default_hardware() -> BTreeMap<String, String> {
    ["cpu_cooler", "case", "power_supply"]
        .into_iter()
        .map(|key| (key.into(), "not set".into()))
        .collect()
}

#[derive(Clone, Debug)]
pub struct InventoryContext {
    pub root: PathBuf,
    pub host: Option<String>,
    pub config: Option<PathBuf>,
    pub state_file: PathBuf,
}
impl InventoryContext {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        Self {
            root: repo_root(),
            state_file: config_home.join("dotfile/host"),
            host: std::env::var("SYSINFO_HOST").ok().filter(|v| !v.is_empty()),
            config: std::env::var_os("SYSINFO_CONFIG")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }
    pub fn hosts_file(&self) -> PathBuf {
        self.config
            .clone()
            .unwrap_or_else(|| self.root.join("config/profile.dotfile"))
    }
}

pub use workstation::path::repo_root;

pub fn parse_hosts(text: &str) -> Result<Vec<Host>, String> {
    let mut hosts: Vec<Host> = Vec::new();
    for entry in blocks::parse(text)? {
        if entry.block.is_empty() {
            continue;
        }
        if !valid_name(&entry.block) {
            return Err(format!(
                "line {}: invalid host name: {}",
                entry.number, entry.block
            ));
        }
        let index = match hosts.iter().position(|host| host.name == entry.block) {
            Some(index) => index,
            None => {
                hosts.push(Host {
                    name: entry.block.clone(),
                    ..Host::default()
                });
                hosts.len() - 1
            }
        };
        if let Some((section, nested)) = entry.section.split_once('/') {
            return Err(format!(
                "line {}: {section} takes no nested block: {nested}",
                entry.number
            ));
        }
        if entry.opens {
            continue;
        }
        let host = &mut hosts[index];
        if entry.section == "profiles" {
            if entry.value.is_some() || !valid_name(&entry.key) {
                return Err(format!(
                    "line {}: invalid profile name: {}",
                    entry.number, entry.key
                ));
            }
            if !host.profiles.contains(&entry.key) {
                host.profiles.push(entry.key.clone());
            }
            continue;
        }
        if entry.value.is_none() {
            return Err(format!("line {}: host field requires '='", entry.number));
        }
        let (key, value) = entry.split();
        let key = key.to_ascii_lowercase();
        match (entry.section.as_str(), key.as_str()) {
            ("", "hostname") => host.hostname = value.into(),
            ("hardware", key) if HARDWARE_KEYS.contains(&key) => {
                host.hardware.insert(key.into(), value.into());
            }
            _ => {}
        }
    }
    Ok(hosts)
}
pub fn load_hosts_from(path: &Path) -> Result<Vec<Host>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    parse_hosts(&text).map_err(|error| format!("{}: {error}", path.display()))
}
pub fn load_hosts() -> Result<Vec<Host>, String> {
    load_hosts_from(&InventoryContext::from_env().hosts_file())
}
pub fn match_hostname(hosts: &[Host], names: &[String]) -> String {
    hosts
        .iter()
        .find(|host| {
            [&host.name, &host.hostname]
                .into_iter()
                .any(|alias| names.iter().any(|name| name.eq_ignore_ascii_case(alias)))
        })
        .map(|host| host.name.clone())
        .unwrap_or_default()
}
pub fn resolve_with(
    context: &InventoryContext,
    hosts: &[Host],
    explicit: &str,
    local_names: &[String],
) -> String {
    if !explicit.is_empty() {
        return explicit.into();
    }
    if let Some(host) = context.host.as_ref().filter(|s| !s.is_empty()) {
        return host.clone();
    }
    if let Ok(pin) = fs::read_to_string(&context.state_file)
        && !pin.trim().is_empty()
    {
        return pin.trim().into();
    }
    match_hostname(hosts, local_names)
}
pub fn resolve(explicit: &str) -> Result<String, String> {
    let context = InventoryContext::from_env();
    let resolved = resolve_with(&context, &[], explicit, &[]);
    if !resolved.is_empty() {
        return Ok(resolved);
    }
    Ok(match_hostname(
        &load_hosts_from(&context.hosts_file())?,
        &local_hostnames(),
    ))
}
pub fn local_hostnames() -> Vec<String> {
    crate::identity::local_hostnames()
}

pub fn local_hostnames_with(
    hostname: Option<&str>,
    mut probe: impl FnMut(&[&str]) -> Option<String>,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut push = |name: &str| {
        let name = name.trim();
        if !name.is_empty() && !names.iter().any(|existing| existing == name) {
            names.push(name.to_string());
        }
    };
    if cfg!(target_os = "macos") {
        for key in ["LocalHostName", "ComputerName"] {
            if let Some(name) = probe(&["scutil", "--get", key]) {
                push(&name);
            }
        }
    }
    let queried = if hostname.is_none() {
        probe(&["hostname"])
    } else {
        None
    };
    if let Some(raw) = hostname.or(queried.as_deref()) {
        push(raw);
        push(raw.trim().split('.').next().unwrap_or(""));
    }
    names
}
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
pub fn render_host(host: &Host) -> String {
    let mut sections = Vec::new();
    if !host.hostname.is_empty() {
        sections.push(format!("  hostname  = {}\n", blocks::value(&host.hostname)));
    }
    if !host.profiles.is_empty() {
        let names: String = host
            .profiles
            .iter()
            .map(|name| format!("    {name}\n"))
            .collect();
        sections.push(format!("  profiles {{\n{names}  }}\n"));
    }
    let hardware = HARDWARE_KEYS
        .iter()
        .filter_map(|key| Some((*key, host.hardware.get(*key)?)))
        .filter(|(_, value)| !value.is_empty())
        .collect::<Vec<_>>();
    if let Some(width) = hardware.iter().map(|(key, _)| key.len()).max() {
        let fields: String = hardware
            .iter()
            .map(|(key, value)| format!("    {key:<width$}  = {}\n", blocks::value(value)))
            .collect();
        sections.push(format!("  hardware {{\n{fields}  }}\n"));
    }
    format!("{} {{\n{}}}\n", host.name, sections.join("\n"))
}
