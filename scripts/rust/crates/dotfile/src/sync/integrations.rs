use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::config::Configuration;
use crate::context::{Context, write_atomic};
use crate::event::{Action, Event, EventSink, Phase};

const DOT_ZSH: &str = "dot-zsh";
const DOT_ZSH_CONFIG: &str = "config/zsh/build.toml";
const DOT_ZSH_INSTALL: &str = "cargo install --locked --git https://github.com/fredrir/dot-zsh";
/// Covers the shells a build records and `verify` starts, 30s each at most.
const DOT_ZSH_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Deserialize)]
struct BundleTarget {
    path: PathBuf,
    changed: bool,
    warnings: Vec<String>,
    refreshed: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct VerifyReport {
    differences: Vec<Difference>,
}

#[derive(Deserialize)]
struct Difference {
    table: String,
    name: String,
    excerpt: Excerpt,
}

#[derive(Deserialize)]
struct Excerpt {
    bundle: String,
    sources: String,
}

#[derive(Default)]
pub struct IntegrationOutcome {
    pub checked: usize,
    pub changed: usize,
    pub generated: usize,
}

type GitConfig = std::collections::HashMap<String, String>;

pub fn prefetch(context: &Context) -> std::thread::JoinHandle<GitConfig> {
    let root = context.root.clone();
    std::thread::spawn(move || git_config_map(&root))
}

pub fn synchronize(
    context: &Context,
    configuration: &Configuration,
    dry_run: bool,
    events: &dyn EventSink,
    git_config: std::thread::JoinHandle<GitConfig>,
) -> Result<IntegrationOutcome, String> {
    events.emit(Event::PhaseStarted {
        phase: Phase::Integrations,
        total: None,
    });
    let mut outcome = IntegrationOutcome::default();
    let mut warnings = Vec::new();
    if configuration
        .groups
        .iter()
        .any(|group| group == "linux/hyprland")
    {
        hyprland(context, dry_run, events, &mut outcome, &mut warnings)?;
    }
    if command_exists("systemctl") {
        user_units(context, dry_run, events, &mut outcome, &mut warnings)?;
    }
    zsh_bundle(context, dry_run, events, &mut outcome, &mut warnings)?;
    bat_themes(context, dry_run, events, &mut outcome, &mut warnings)?;
    let mut git_configs = git_config.join().unwrap_or_default();
    git_settings(
        context,
        &mut git_configs,
        dry_run,
        &mut outcome,
        &mut warnings,
    );
    secret_health(context, &git_configs, events, &mut outcome, &mut warnings);
    if let Some((message, hint)) = warnings.first() {
        events.emit(Event::Warning {
            message: if warnings.len() == 1 {
                message.clone()
            } else {
                format!(
                    "{} integration checks need attention; first: {message}",
                    warnings.len()
                )
            },
            hint: hint.clone(),
        });
    }
    Ok(outcome)
}

fn hyprland(
    context: &Context,
    dry_run: bool,
    events: &dyn EventSink,
    outcome: &mut IntegrationOutcome,
    warnings: &mut Vec<(String, Option<String>)>,
) -> Result<(), String> {
    crate::cancel::check()?;
    let elephant_source = context.root.join("linux/hyprland/elephant/files.toml");
    if file_exists(&elephant_source)? {
        outcome.checked += 1;
        let template = fs::read_to_string(&elephant_source)
            .map_err(|error| format!("read {}: {error}", elephant_source.display()))?;
        let rendered = template.replace("$HOME", &context.home.to_string_lossy());
        let destination = context.external_config.join("elephant/files.toml");
        let differs = fs::read_to_string(&destination).map_or(true, |current| current != rendered);
        if differs && !dry_run {
            write_atomic(&destination, rendered.as_bytes())?;
        }
        if differs {
            outcome.changed += 1;
            outcome.generated += 1;
        }
        events.emit(Event::Item {
            action: Action::Generate,
            path: destination,
            detail: if differs { "expanded $HOME" } else { "current" }.to_string(),
            changed: differs,
        });
    }
    let stale = context.root.join("linux/hyprland/hypr/conf.d/local.conf");
    outcome.checked += 1;
    if symlink_exists(&stale)? && !target_exists(&stale)? {
        if !dry_run {
            fs::remove_file(&stale)
                .map_err(|error| format!("remove {}: {error}", stale.display()))?;
        }
        outcome.changed += 1;
        events.emit(Event::Item {
            action: Action::Prune,
            path: stale,
            detail: "broken local Hyprland override".to_string(),
            changed: true,
        });
    }
    let wallpaper = context.external_config.join("hypr/wallpaper.png");
    outcome.checked += 1;
    if !file_exists(&wallpaper)? {
        warnings.push((
            format!("wallpaper is missing: {}", wallpaper.display()),
            Some("place a wallpaper at that path".to_string()),
        ));
        events.emit(Event::Item {
            action: Action::Check,
            path: wallpaper,
            detail: "missing wallpaper".to_string(),
            changed: false,
        });
    }
    if !dry_run && command_exists("hyprctl") {
        crate::cancel::check()?;
        let _ = Command::new("hyprctl").arg("reload").output();
    }
    Ok(())
}

fn zsh_bundle(
    context: &Context,
    dry_run: bool,
    events: &dyn EventSink,
    outcome: &mut IntegrationOutcome,
    warnings: &mut Vec<(String, Option<String>)>,
) -> Result<(), String> {
    if !file_exists(&context.root.join(DOT_ZSH_CONFIG))? {
        return Ok(());
    }
    let Some(program) = context.program(DOT_ZSH) else {
        warnings.push((
            format!("{DOT_ZSH}: not installed"),
            Some(DOT_ZSH_INSTALL.to_string()),
        ));
        return Ok(());
    };
    crate::cancel::check()?;
    let mut arguments = vec!["--json"];
    if dry_run {
        arguments.push("--dry-run");
    }
    let built: Vec<BundleTarget> = match dot_zsh(context, &program, &arguments) {
        Ok(built) => built,
        Err(error) => {
            crate::cancel::check()?;
            warnings.push((format!("{DOT_ZSH}: {error}"), Some(DOT_ZSH.to_string())));
            return Ok(());
        }
    };
    let changed = built.iter().any(|target| target.changed);
    for target in built {
        outcome.checked += 1;
        if target.changed {
            outcome.changed += 1;
            outcome.generated += 1;
        }
        warnings.extend(
            target
                .warnings
                .into_iter()
                .map(|note| (format!("{DOT_ZSH}: {note}"), None)),
        );
        for dump in target.refreshed {
            outcome.changed += 1;
            events.emit(Event::Item {
                action: Action::Prune,
                path: dump,
                detail: "stale completion dump".to_string(),
                changed: true,
            });
        }
        events.emit(Event::Item {
            action: Action::Generate,
            path: target.path,
            detail: if target.changed {
                "zsh bundle"
            } else {
                "current"
            }
            .to_string(),
            changed: target.changed,
        });
    }
    if changed && !dry_run {
        crate::cancel::check()?;
        match dot_zsh::<VerifyReport>(context, &program, &["verify", "--json"]) {
            Ok(report) => warnings.extend(verify_warnings(&report.differences)),
            Err(error) => {
                crate::cancel::check()?;
                warnings.push((
                    format!("{DOT_ZSH} verify: {error}"),
                    Some(format!("{DOT_ZSH} verify")),
                ));
            }
        }
    }
    Ok(())
}

/// Runs dot-zsh for its JSON; `verify` exits 1 with differences, so stdout decides.
fn dot_zsh<T: DeserializeOwned>(
    context: &Context,
    program: &Path,
    arguments: &[&str],
) -> Result<T, String> {
    let mut command = context.command(program);
    command
        .args(arguments)
        .arg("--root")
        .arg(&context.root)
        .stdin(Stdio::null());
    let output = crate::process::output(
        &mut command,
        crate::process::CaptureLimits {
            stdout: 16 * 1024 * 1024,
            stderr: 64 * 1024,
        },
        DOT_ZSH_TIMEOUT,
    )
    .map_err(|error| error.to_string())?;
    if let Ok(parsed) = serde_json::from_slice(&output.stdout) {
        return Ok(parsed);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let message = stderr.trim();
    let message = message
        .strip_prefix(&format!("{DOT_ZSH}: "))
        .unwrap_or(message);
    Err(if message.is_empty() {
        output.status.to_string()
    } else {
        message.to_string()
    })
}

fn bat_themes(
    context: &Context,
    dry_run: bool,
    events: &dyn EventSink,
    outcome: &mut IntegrationOutcome,
    warnings: &mut Vec<(String, Option<String>)>,
) -> Result<(), String> {
    let source = context.root.join("shared/bat");
    let Some(newest) = newest_change(&source.join("themes"))? else {
        return Ok(());
    };
    if !command_exists("bat") {
        return Ok(());
    }
    crate::cancel::check()?;
    let cache = bat_cache_dir(context);
    let themes = cache.join("themes.bin");
    outcome.checked += 1;
    let stale = modified(&themes)?.is_none_or(|built| built < newest);
    if stale && !dry_run {
        let built = context
            .command("bat")
            .args(["cache", "--build", "--source"])
            .arg(&source)
            .arg("--target")
            .arg(&cache)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("bat cache: {error}"))?;
        if !built.status.success() {
            warnings.push((
                format!(
                    "bat cache: {}",
                    String::from_utf8_lossy(&built.stderr).trim()
                ),
                Some("bat cache --build".to_string()),
            ));
            return Ok(());
        }
    }
    if stale {
        outcome.changed += 1;
        outcome.generated += 1;
    }
    events.emit(Event::Item {
        action: Action::Generate,
        path: themes,
        detail: if stale { "bat theme cache" } else { "current" }.to_string(),
        changed: stale,
    });
    Ok(())
}

fn bat_cache_dir(context: &Context) -> PathBuf {
    context
        .env("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| context.home.join(".cache"))
        .join("bat")
}

fn newest_change(directory: &Path) -> Result<Option<SystemTime>, String> {
    let Some(mut newest) = modified(directory)? else {
        return Ok(None);
    };
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("read {}: {error}", directory.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("read {}: {error}", directory.display()))?
            .path();
        if let Some(changed) = modified(&path)? {
            newest = newest.max(changed);
        }
    }
    Ok(Some(newest))
}

fn modified(path: &Path) -> Result<Option<SystemTime>, String> {
    match fs::metadata(path).and_then(|metadata| metadata.modified()) {
        Ok(time) => Ok(Some(time)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn verify_warnings(differences: &[Difference]) -> Vec<(String, Option<String>)> {
    differences
        .iter()
        .map(|difference| {
            (
                format!(
                    "{DOT_ZSH} verify: {} {}: bundle {}, sources {}",
                    difference.table,
                    difference.name,
                    difference.excerpt.bundle,
                    difference.excerpt.sources
                ),
                Some(format!("{DOT_ZSH} verify -v")),
            )
        })
        .collect()
}

fn user_units(
    context: &Context,
    dry_run: bool,
    events: &dyn EventSink,
    outcome: &mut IntegrationOutcome,
    warnings: &mut Vec<(String, Option<String>)>,
) -> Result<(), String> {
    crate::cancel::check()?;
    let directory = context.external_config.join("systemd/user");
    let linked = linked_units(context, &directory);
    if linked.is_empty() {
        return Ok(());
    }
    outcome.checked += linked.len();
    let mut show = user_systemctl(context);
    show.args([
        "--user",
        "show",
        "--property=Id,NeedDaemonReload,ActiveState",
        "--",
    ])
    .args(&linked);
    let stale = match systemctl(&mut show, Duration::from_secs(5)) {
        Ok(stdout) => stale_units(&stdout),
        Err(message) => {
            warnings.push((message, None));
            return Ok(());
        }
    };
    if stale.is_empty() {
        return Ok(());
    }
    let running: Vec<&str> = stale
        .iter()
        .filter(|(_, running)| *running)
        .map(|(unit, _)| unit.as_str())
        .collect();
    let mut restarted = true;
    if !dry_run {
        crate::cancel::check()?;
        let mut reload = user_systemctl(context);
        reload.args(["--user", "daemon-reload"]);
        if let Err(message) = systemctl(&mut reload, Duration::from_secs(30)) {
            warnings.push((message, Some("systemctl --user daemon-reload".to_string())));
            return Ok(());
        }
        if !running.is_empty() {
            let mut restart = user_systemctl(context);
            restart.args(["--user", "try-restart", "--"]).args(&running);
            if let Err(message) = systemctl(&mut restart, Duration::from_secs(60)) {
                restarted = false;
                warnings.push((
                    message,
                    Some(format!("systemctl --user restart {}", running.join(" "))),
                ));
            }
        }
    }
    for (unit, running) in &stale {
        outcome.changed += 1;
        events.emit(Event::Item {
            action: Action::Sync,
            path: directory.join(unit),
            detail: match (running, restarted) {
                (true, true) => "restarted",
                (true, false) => "reloaded; restart failed",
                (false, _) => "reloaded",
            }
            .to_string(),
            changed: true,
        });
    }
    Ok(())
}

fn linked_units(context: &Context, directory: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut units: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let target = fs::read_link(entry.path()).ok()?;
            let name = entry.file_name().into_string().ok()?;
            (directory.join(target).starts_with(&context.root)
                && crate::system::units::valid(&name))
            .then_some(name)
        })
        .collect();
    units.sort();
    units
}

fn stale_units(stdout: &str) -> Vec<(String, bool)> {
    stdout
        .split("\n\n")
        .filter_map(|block| {
            let mut id = None;
            let mut stale = false;
            let mut running = false;
            for line in block.lines() {
                match line.split_once('=') {
                    Some(("Id", value)) => id = Some(value.to_string()),
                    Some(("NeedDaemonReload", value)) => stale = value == "yes",
                    Some(("ActiveState", value)) => {
                        running = matches!(value, "active" | "activating" | "reloading");
                    }
                    _ => {}
                }
            }
            match (id, stale) {
                (Some(id), true) => Some((id, running)),
                _ => None,
            }
        })
        .collect()
}

#[cfg(unix)]
fn user_systemctl(context: &Context) -> Command {
    let mut command = context.command("systemctl");
    command.env(
        "XDG_RUNTIME_DIR",
        hostkit::env::runtime_dir(
            context.env("XDG_RUNTIME_DIR"),
            nix::unistd::getuid().as_raw(),
        ),
    );
    command
}

#[cfg(not(unix))]
fn user_systemctl(context: &Context) -> Command {
    context.command("systemctl")
}

fn systemctl(command: &mut Command, timeout: Duration) -> Result<String, String> {
    let label = format!(
        "systemctl {}",
        command
            .get_args()
            .map(|argument| argument.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let output =
        crate::process::output(command, hostkit::process::CaptureLimits::default(), timeout)
            .map_err(|error| format!("{label}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_settings(
    context: &Context,
    configs: &mut std::collections::HashMap<String, String>,
    dry_run: bool,
    outcome: &mut IntegrationOutcome,
    warnings: &mut Vec<(String, Option<String>)>,
) {
    if !context.root.join(".git").exists() {
        return;
    }
    let mut wanted = vec![(
        "core.hooksPath",
        context.root.join(".githooks").display().to_string(),
    )];
    if let Ok(prefix) = crate::secret::identity::shell_prefix(context) {
        wanted.push(("diff.sops.textconv", format!("{prefix} sops -d")));
    }
    wanted.push(("diff.sops.cachetextconv", "false".to_string()));
    for (key, value) in wanted {
        outcome.checked += 1;
        let lower = key.to_ascii_lowercase();
        if configs.get(&lower) == Some(&value) {
            continue;
        }
        if dry_run {
            outcome.generated += 1;
            continue;
        }
        let set = Command::new("git")
            .arg("-C")
            .arg(&context.root)
            .args(["config", key])
            .arg(&value)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match set {
            Ok(status) if status.success() => {
                outcome.generated += 1;
                configs.insert(lower, value);
            }
            _ => warnings.push((
                format!("could not set git {key}"),
                Some(format!("git config {key} {value}")),
            )),
        }
    }
}

fn secret_health(
    context: &Context,
    configs: &std::collections::HashMap<String, String>,
    events: &dyn EventSink,
    outcome: &mut IntegrationOutcome,
    warnings: &mut Vec<(String, Option<String>)>,
) {
    let sops = command_exists("sops");
    let mut encrypted = BTreeSet::new();
    collect_encrypted(
        &context.root,
        &mut encrypted,
        if sops { 1 } else { usize::MAX },
    );
    if encrypted.is_empty() {
        return;
    }
    outcome.checked += 1;
    if !sops {
        health_issue(
            events,
            warnings,
            context.root.join("vars.enc.yaml"),
            format!(
                "{} encrypted file{} tracked but sops is missing",
                encrypted.len(),
                if encrypted.len() == 1 { " is" } else { "s are" }
            ),
            Some("install sops before applying secrets".to_string()),
        );
    }
    outcome.checked += 1;
    if let Err(error) = crate::secret::identity::this(context) {
        health_issue(
            events,
            warnings,
            context.root_config.join("keys.dotfile"),
            error,
            Some("add this machine to the identities block in config/keys.dotfile".to_string()),
        );
    } else if !command_exists("op") {
        health_issue(
            events,
            warnings,
            context.root_config.join("keys.dotfile"),
            "sops reads this machine's age key through op, which is missing".to_string(),
            Some("install the 1Password CLI".to_string()),
        );
    }
    let recipients = load_recipients(&context.root_config.join("keys.dotfile"));
    outcome.checked += 1;
    if recipients.is_empty() {
        health_issue(
            events,
            warnings,
            context.root_config.join("keys.dotfile"),
            "no age recipients are enrolled".to_string(),
            Some("run dotfile secret enroll <label>".to_string()),
        );
    }
    if !recipients.is_empty() {
        outcome.checked += 1;
        let expected = crate::secret::recipients::policy(&recipients);
        let sops_config = context.root.join(".sops.yaml");
        if fs::read_to_string(&sops_config).ok().as_deref() != Some(expected.as_str()) {
            health_issue(
                events,
                warnings,
                sops_config,
                ".sops.yaml does not match config/keys.dotfile".to_string(),
                Some("run dotfile secret sync".to_string()),
            );
        }
    }
    outcome.checked += 1;
    let configured_hooks = configs.get("core.hookspath").map(|path| {
        let path = PathBuf::from(path);
        normalize_path(if path.is_absolute() {
            path
        } else {
            context.root.join(path)
        })
    });
    let expected_hooks = normalize_path(context.root.join(".githooks"));
    if configured_hooks.as_ref() != Some(&expected_hooks) {
        health_issue(
            events,
            warnings,
            context.root.join(".git/config"),
            "git hooksPath does not resolve to this repository's .githooks".to_string(),
            Some("git config core.hooksPath .githooks".to_string()),
        );
    }
    for hook in ["pre-commit", "pre-push"] {
        let path = context.root.join(".githooks").join(hook);
        outcome.checked += 1;
        if !is_executable(&path) {
            health_issue(
                events,
                warnings,
                path,
                format!("{hook} hook is missing or not executable"),
                Some(format!("chmod +x .githooks/{hook}")),
            );
        }
    }
    outcome.checked += 1;
    if configs
        .get("diff.sops.cachetextconv")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        health_issue(
            events,
            warnings,
            context.root.join(".git/config"),
            "diff.sops.cachetextconv would cache plaintext in .git".to_string(),
            Some("git config diff.sops.cachetextconv false".to_string()),
        );
    }
    let canaries = context.root_config.join("canaries");
    outcome.checked += 1;
    if canaries.is_file() && mode_of(&canaries).is_some_and(|mode| mode & 0o077 != 0) {
        health_issue(
            events,
            warnings,
            canaries.clone(),
            "secret canaries are readable beyond this user".to_string(),
            Some(format!("chmod 600 {}", canaries.display())),
        );
    }
}

fn health_issue(
    events: &dyn EventSink,
    warnings: &mut Vec<(String, Option<String>)>,
    path: PathBuf,
    message: String,
    hint: Option<String>,
) {
    events.emit(Event::Item {
        action: Action::Check,
        path,
        detail: message.clone(),
        changed: false,
    });
    warnings.push((message, hint));
}

fn load_recipients(path: &Path) -> std::collections::BTreeMap<String, String> {
    let Ok(text) = fs::read_to_string(path) else {
        return std::collections::BTreeMap::new();
    };
    text.lines()
        .filter_map(|raw| {
            let line = raw.split('#').next().unwrap_or_default().trim();
            let (label, key) = line.split_once('=')?;
            let label = label.trim();
            let key = key.trim();
            (!label.is_empty() && key.starts_with("age1"))
                .then(|| (label.to_string(), key.to_string()))
        })
        .collect()
}

fn collect_encrypted(directory: &Path, found: &mut BTreeSet<PathBuf>, limit: usize) {
    if matches!(
        directory.file_name().and_then(|name| name.to_str()),
        Some(".git" | "target" | ".venv" | "scripts" | "docs" | ".githooks" | "node_modules")
    ) {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            directories.push(path);
        } else {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if name.ends_with(".enc") || name.contains(".enc.") {
                found.insert(path);
            }
        }
    }
    for directory in directories {
        if found.len() >= limit {
            return;
        }
        collect_encrypted(&directory, found, limit);
    }
}

fn command_exists(command: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|directory| directory.join(command).is_file())
}

fn git_config_map(root: &Path) -> GitConfig {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "--get-regexp", r"^(core\.hookspath|diff\.sops\.)"])
        .output()
        .ok();
    let mut map = std::collections::HashMap::new();
    if let Some(output) = output
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some((key, val)) = line.split_once(' ') {
                map.insert(key.to_ascii_lowercase(), val.trim().to_string());
            }
        }
    }
    map
}

fn normalize_path(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn file_exists(path: &Path) -> Result<bool, String> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(metadata.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn target_exists(path: &Path) -> Result<bool, String> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn symlink_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_symlink()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

#[cfg(unix)]
fn mode_of(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .ok()
        .map(|metadata| metadata.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_of(_path: &Path) -> Option<u32> {
    None
}

#[cfg(test)]
#[path = "../../tests/unit/sync/integrations_tests.rs"]
mod tests;
