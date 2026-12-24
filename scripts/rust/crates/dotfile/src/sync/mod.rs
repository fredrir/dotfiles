use std::time::Instant;

use crate::cli::SyncCli;
use crate::context::Context;
use crate::decision::Client;
use crate::event::{ChangeSetSink, Event, EventSink, Summary};
use crate::lock::MutationLock;

pub fn run(cli: &SyncCli, events: &dyn EventSink, decisions: &Client) -> Result<Summary, String> {
    let started = Instant::now();
    let mut context = Context::discover()?;
    let host = crate::hosts::select(&mut context, cli.host.as_deref())?;
    let peer = if cli.push || cli.to.is_some() {
        Some(crate::push::resolve_host(&context, cli.to.as_deref())?)
    } else {
        None
    };
    events.emit(Event::Started {
        host: host.as_deref().unwrap_or(crate::hosts::SHARED).to_string(),
        dry_run: cli.dry_run,
        peer: peer.clone(),
    });
    events.emit(Event::PhaseStarted {
        phase: crate::event::Phase::Preflight,
        total: Some(if peer.is_some() { 2 } else { 1 }),
    });
    events.emit(Event::Progress {
        phase: crate::event::Phase::Preflight,
        completed: 0,
        total: Some(if peer.is_some() { 2 } else { 1 }),
        label: "waiting for the sync lock".to_string(),
    });
    let _lock = if cli.dry_run {
        None
    } else {
        Some(MutationLock::acquire(&context)?)
    };
    events.emit(Event::Progress {
        phase: crate::event::Phase::Preflight,
        completed: 1,
        total: Some(if peer.is_some() { 2 } else { 1 }),
        label: "sync lock ready".to_string(),
    });
    let push_plan = match peer.clone() {
        Some(host) => Some(crate::push::preflight_for_host(&context, host, events)?),
        None => None,
    };
    let changed = ChangeSetSink::new(events);
    crate::cancel::check()?;
    let generated = if cli.docs {
        crate::docs::synchronize(&context, cli.dry_run, &changed)?
    } else {
        0
    };
    let mut summary = engine::reconcile(&context, host.as_deref(), cli, decisions, &changed)?;
    summary.generated += generated;
    summary.changed = changed.changed();
    if let Some(plan) = push_plan {
        summary.remote_changed = Some(crate::push::run_preflighted_with_decisions_summary(
            &context, cli, plan, events, decisions,
        )?);
        summary.peer = peer;
    }
    summary.elapsed = started.elapsed();
    events.emit(Event::Finished(summary.clone()));
    Ok(summary)
}

pub mod engine;
pub mod integrations;
pub mod links;
pub mod merge;
pub mod selection;
