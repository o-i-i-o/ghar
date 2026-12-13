use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::config::Config;

/// Returns true only when the configured IPv6 ping exits successfully.
/// Any spawn, DNS, packet-loss or timeout problem means "do not use IPv6".
pub fn probe(config: &Config) -> bool {
    let program = config
        .ipv6_probe_command
        .clone()
        .unwrap_or_else(|| PathBuf::from("ping"));
    let timeout = config.ipv6_probe_timeout();
    let mut command = Command::new(&program);

    #[cfg(windows)]
    {
        command.args([
            "-6",
            "-n",
            "1",
            "-w",
            &config.ipv6_probe_timeout_ms.to_string(),
            &config.ipv6_probe_host,
        ]);
    }
    #[cfg(not(windows))]
    {
        // iputils and BusyBox accept -W in whole seconds. Round up so a
        // 1500 ms probe gets a two-second reply timeout.
        let seconds = config.ipv6_probe_timeout_ms.div_ceil(1000).to_string();
        command.args(["-6", "-c", "1", "-W", &seconds, &config.ipv6_probe_host]);
    }

    let result = (|| -> Result<bool, String> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
        let started = Instant::now();
        // Allow time for the ping utility to resolve the probe host as well
        // as wait for its echo reply; this guard prevents an orphaned process.
        let deadline = timeout.saturating_add(Duration::from_secs(3));
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status.success()),
                Ok(None) => {
                    if crate::platform::stop_requested() {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("stop requested during IPv6 probe".into());
                    }
                    if started.elapsed() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(format!("IPv6 probe exceeded {} ms", deadline.as_millis()));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("cannot wait for IPv6 probe: {error}"));
                }
            }
        }
    })();

    match result {
        Ok(true) => {
            log_debug!("IPv6 probe to {} succeeded", config.ipv6_probe_host);
            true
        }
        Ok(false) => {
            log_debug!(
                "IPv6 probe to {} failed; using IPv4 only this cycle",
                config.ipv6_probe_host
            );
            false
        }
        Err(error) => {
            log_warn!("{error}; using IPv4 only this cycle");
            false
        }
    }
}
