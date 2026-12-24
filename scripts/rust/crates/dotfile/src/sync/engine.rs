use std::time::Duration;

use crate::cli::SyncCli;
use crate::context::Context;
use crate::decision::Client;
use crate::event::{ChangeSetSink, EventSink, Summary};

use crate::config::Configuration;

pub fn reconcile(
    context: &Context,
    host: Option<&str>,
    cli: &SyncCli,
    decisions: &Client,
    events: &dyn EventSink,
) -> Result<Summary, String> {
    let changed = ChangeSetSink::new(events);
    let git_config = super::integrations::prefetch(context);
    crate::cancel::check()?;
    let configuration = Configuration::load(context, host)?;
    let (merge_entries, merge_paths) = super::merge::discover(context, &configuration)?;
    crate::cancel::check()?;
    let links = super::links::synchronize(
        context,
        &configuration,
        &merge_paths,
        cli.dry_run,
        decisions,
        &changed,
    )?;
    crate::cancel::check()?;
    let secrets = crate::secret::vault::synchronize(
        context,
        &configuration,
        cli.dry_run,
        cli.force,
        decisions,
        &changed,
    )?;
    crate::cancel::check()?;
    let merges = super::merge::synchronize(
        context,
        &merge_entries,
        cli.dry_run,
        cli.force,
        cli.resolve,
        decisions,
        &changed,
    )?;
    crate::cancel::check()?;
    let integrations = super::integrations::synchronize(
        context,
        &configuration,
        cli.dry_run,
        &changed,
        git_config,
    )?;
    if let Some(host) = host.filter(|_| !cli.dry_run) {
        crate::hosts::save(context, host)?;
    }
    if secrets.blocked > 0 || merges.blocked > 0 {
        let mut problems = Vec::new();
        if secrets.blocked > 0 {
            problems.push(format!(
                "{} secret{}",
                secrets.blocked,
                if secrets.blocked == 1 { "" } else { "s" }
            ));
        }
        if merges.blocked > 0 {
            problems.push(format!(
                "{} merged file{}",
                merges.blocked,
                if merges.blocked == 1 { "" } else { "s" }
            ));
        }
        return Err(format!("{} left unresolved", problems.join(" and ")));
    }
    super::links::save_index(context, &links.managed, cli.dry_run)?;
    Ok(Summary {
        host: host.unwrap_or(crate::hosts::SHARED).to_string(),
        peer: None,
        remote_changed: None,
        checked: links.checked + secrets.checked + merges.checked + integrations.checked,
        changed: changed.changed(),
        links: links.links,
        merges: merges.merges,
        secrets: secrets.secrets,
        generated: integrations.generated,
        dry_run: cli.dry_run,
        elapsed: Duration::ZERO,
    })
}
