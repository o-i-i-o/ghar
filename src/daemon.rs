use std::path::PathBuf;
use std::time::Instant;

use crate::config::{Config, IpVersion};
use crate::dns::{resolve_all, select_ips};
use crate::hosts::{self, UpdateResult};
use crate::ipv6;
use crate::platform;

pub fn run_path(path: PathBuf) -> i32 {
    let config = match Config::load(&path) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("[ERROR] {error}");
            return 2;
        }
    };
    if let Err(error) = crate::logging::init(config.log_path.clone(), config.verbose) {
        eprintln!("[ERROR] {error}");
        return 2;
    }
    log_info!(
        "ghar {} starting; hostname={}, interval={}s, hosts={}",
        env!("CARGO_PKG_VERSION"),
        config.hostname,
        config.interval_secs,
        config.hosts_path().display()
    );
    match run(config) {
        Ok(()) => 0,
        Err(error) => {
            log_error_unavailable(&error);
            1
        }
    }
}

pub fn run(config: Config) -> Result<(), String> {
    platform::install_stop_handler();
    loop {
        if platform::stop_requested() {
            break;
        }
        let started = Instant::now();
        match tick(&config, false, true) {
            Ok(UpdateResult::Unchanged) => log_debug!("hosts already up to date"),
            Ok(UpdateResult::Updated | UpdateResult::Deferred) => {}
            Ok(_) => log_warn!("unexpected hosts update result"),
            Err(error) if platform::stop_requested() => {
                log_info!("stop requested; update cycle cancelled: {error}");
                break;
            }
            Err(error) => {
                log_warn!("update cycle failed; retaining existing hosts entries: {error}")
            }
        }

        let elapsed = started.elapsed();
        let wait = config.interval().saturating_sub(elapsed);
        if platform::wait_for_stop(wait) {
            break;
        }
    }
    log_info!("ghar stopped");
    Ok(())
}

pub fn tick(
    config: &Config,
    dry_run: bool,
    respect_cooldown: bool,
) -> Result<UpdateResult, String> {
    let modes = match config.ip_version {
        IpVersion::Ipv4 => vec![IpVersion::Ipv4],
        IpVersion::Ipv6 => vec![IpVersion::Ipv6],
        IpVersion::Dual => {
            if ipv6::probe(config) {
                vec![IpVersion::Ipv4, IpVersion::Ipv6]
            } else {
                vec![IpVersion::Ipv4]
            }
        }
    };
    if respect_cooldown && platform::stop_requested() {
        return Err("stop requested during address-family probe".into());
    }
    log_debug!("DNS modes for this cycle: {modes:?}");
    if respect_cooldown && platform::stop_requested() {
        return Err("stop requested before DNS resolution".into());
    }
    let resolution = resolve_all(config, &modes);
    if respect_cooldown && platform::stop_requested() {
        return Err("stop requested after DNS resolution".into());
    }
    let selected = select_ips(
        &resolution.answers,
        config.selected_ips,
        config.allow_non_global,
    );
    let all_families_unusable = modes
        .iter()
        .all(|mode| resolution.preserve_families.contains(mode));
    if selected.is_empty() && all_families_unusable {
        return Err("no usable new addresses; retaining existing managed block".into());
    }
    if !selected.is_empty() {
        log_info!(
            "selected {} for {}: {}",
            selected.len(),
            config.hostname,
            selected
                .iter()
                .map(|ip| ip.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let result = hosts::update_with_failures(
        config,
        &selected,
        &resolution.preserve_families,
        dry_run,
        respect_cooldown,
    )?;
    if result == UpdateResult::Updated && !dry_run && config.flush_dns_cache {
        platform::flush_dns_cache();
    }
    Ok(result)
}

fn log_error_unavailable(error: &str) {
    // Logging can fail only during initialization; keep this fallback simple.
    eprintln!("[ERROR] {error}");
}
