use std::time::Duration;

use sysinfo::inventory::Host;

use crate::context::Context;

pub const FILE: &str = "config/profile.dotfile";

pub const SHARED: &str = "shared";

pub fn names(context: &Context) -> Result<Vec<String>, String> {
    Ok(load(context)?.into_iter().map(|host| host.name).collect())
}

pub fn profiles(context: &Context, host: Option<&str>) -> Result<Vec<String>, String> {
    Ok(load(context)?
        .into_iter()
        .find(|known| Some(known.name.as_str()) == host)
        .map(|host| host.profiles)
        .unwrap_or_default())
}

pub fn unknown(name: &str, known: &[String]) -> String {
    if known.is_empty() {
        format!("unknown host '{name}' ({FILE} lists none)")
    } else {
        format!("unknown host '{name}' ({FILE} lists: {})", known.join(", "))
    }
}

pub fn resolve(context: &Context, requested: Option<&str>) -> Result<Option<String>, String> {
    let hosts = load(context)?;
    let known = hosts
        .iter()
        .map(|host| host.name.clone())
        .collect::<Vec<_>>();
    if let Some(requested) = requested {
        return if known.iter().any(|name| name == requested) {
            Ok(Some(requested.to_string()))
        } else {
            Err(unknown(requested, &known))
        };
    }
    let pinned = sysinfo::inventory::resolve_with(&context.inventory(), &hosts, "", &[]);
    if !pinned.is_empty() {
        return if known.contains(&pinned) {
            Ok(Some(pinned))
        } else {
            Err(format!(
                "{}; it comes from SYSINFO_HOST or config/host",
                unknown(&pinned, &known)
            ))
        };
    }
    if hosts.is_empty() {
        return Ok(None);
    }
    Ok(Some(sysinfo::inventory::match_hostname(
        &hosts,
        &local_hostnames(context),
    ))
    .filter(|name| !name.is_empty()))
}

pub fn select(context: &mut Context, requested: Option<&str>) -> Result<Option<String>, String> {
    let host = resolve(context, requested)?;
    if let Some(host) = &host {
        context
            .process_env
            .insert("SYSINFO_HOST".into(), host.into());
    }
    Ok(host)
}

pub fn save(context: &Context, host: &str) -> Result<(), String> {
    crate::context::write_atomic(
        &context.inventory().state_file,
        format!("{host}\n").as_bytes(),
    )
}

pub fn this(context: &Context) -> Option<String> {
    resolve(context, None).ok().flatten()
}

fn load(context: &Context) -> Result<Vec<Host>, String> {
    sysinfo::inventory::load_hosts_from(&context.root.join(FILE))
}

pub fn local(context: &Context, hosts: &[Host]) -> Option<String> {
    let inventory = context.inventory();
    let pinned = sysinfo::inventory::resolve_with(&inventory, hosts, "", &[]);
    let candidate = if pinned.is_empty() {
        sysinfo::inventory::resolve_with(&inventory, hosts, "", &local_hostnames(context))
    } else {
        pinned
    };
    hosts
        .iter()
        .find(|host| host.name == candidate)
        .map(|host| host.name.clone())
}

fn local_hostnames(context: &Context) -> Vec<String> {
    let hostname = context
        .env("HOSTNAME")
        .map(|value| value.to_string_lossy().trim().to_string())
        .filter(|value| !value.is_empty());
    let names = sysinfo::inventory::local_hostnames_with(hostname.as_deref(), |words| {
        let result = crate::process::output(
            context.command(words[0]).args(&words[1..]),
            hostkit::process::CaptureLimits::default(),
            Duration::from_secs(3),
        )
        .ok()?;
        (result.status.success() && !result.stdout_truncated)
            .then(|| String::from_utf8_lossy(&result.stdout).trim().to_string())
    });
    if names.is_empty() {
        sysinfo::inventory::local_hostnames()
    } else {
        names
    }
}
