use std::fs;
use std::path::{Path, PathBuf};

use mavericks_ipc::session::HandoffMetrics;
use mavericks_session_broker::HandoffStore;

/// Probe information discovered for a single DRM card under `/sys/class/drm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrmCardProbe {
    pub card_name: String,
    pub dev_node: String,
    pub driver: Option<String>,
    pub connected_connectors: Vec<String>,
}

/// Summary of host DRM/KMS readiness for future bare-metal Option A validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrmProbeReport {
    pub cards: Vec<DrmCardProbe>,
    pub primary_driver: String,
    pub kms_ready: bool,
}

/// Extracts the kernel driver name from a sysfs `device/driver` symlink target.
pub fn parse_driver_name(symlink_target: &Path) -> Option<String> {
    symlink_target
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Returns `true` when `entry_name` identifies a primary DRM card node (e.g. `card0`),
/// excluding connector entries (`card0-DP-1`) and render nodes (`renderD128`).
pub fn is_primary_drm_card_name(entry_name: &str) -> bool {
    let Some(suffix) = entry_name.strip_prefix("card") else {
        return false;
    };
    !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
}

/// Probes `/sys/class/drm` and `/dev/dri` without failing in headless environments.
pub fn probe_drm() -> DrmProbeReport {
    probe_drm_in(Path::new("/sys/class/drm"), Path::new("/dev/dri"))
}

/// Probes DRM card sysfs and device directories at explicit paths (testable seam).
pub fn probe_drm_in(sys_drm_root: &Path, dev_dri_root: &Path) -> DrmProbeReport {
    let Ok(entries) = fs::read_dir(sys_drm_root) else {
        return DrmProbeReport {
            cards: Vec::new(),
            primary_driver: "none".to_string(),
            kms_ready: false,
        };
    };

    let mut all_names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    all_names.sort();

    let mut cards = Vec::new();
    for card_name in all_names
        .iter()
        .filter(|name| is_primary_drm_card_name(name))
    {
        let card_sys = sys_drm_root.join(card_name);
        let driver = fs::read_link(card_sys.join("device/driver"))
            .ok()
            .and_then(|target| parse_driver_name(&target));

        let dev_path = dev_dri_root.join(card_name);
        let dev_node = if dev_path.exists() {
            dev_path.display().to_string()
        } else {
            format!("missing ({})", dev_path.display())
        };

        let connector_prefix = format!("{card_name}-");
        let connected_connectors = all_names
            .iter()
            .filter(|name| name.starts_with(&connector_prefix))
            .filter(|name| {
                fs::read_to_string(sys_drm_root.join(name).join("status"))
                    .map(|status| status.trim() == "connected")
                    .unwrap_or(false)
            })
            .cloned()
            .collect();

        cards.push(DrmCardProbe {
            card_name: card_name.clone(),
            dev_node,
            driver,
            connected_connectors,
        });
    }

    let primary_driver = cards
        .iter()
        .find_map(|c| c.driver.clone())
        .unwrap_or_else(|| "none".to_string());
    let kms_ready = cards
        .iter()
        .any(|c| c.driver.is_some() && !c.dev_node.starts_with("missing "));

    DrmProbeReport {
        cards,
        primary_driver,
        kms_ready,
    }
}

/// Formats a human-readable report for `--probe-drm`.
pub fn format_drm_probe(report: &DrmProbeReport) -> String {
    let mut lines = vec![
        "Mavericks DRM / Option A Hardware Probe".to_string(),
        format!("  Primary GPU driver : {}", report.primary_driver),
        format!(
            "  DRM/KMS nodes ready: {}",
            if report.kms_ready { "yes" } else { "no" }
        ),
        format!("  Detected cards     : {}", report.cards.len()),
    ];

    for card in &report.cards {
        let driver = card.driver.as_deref().unwrap_or("unknown");
        let connectors = if card.connected_connectors.is_empty() {
            "none connected".to_string()
        } else {
            card.connected_connectors.join(", ")
        };
        lines.push(format!(
            "    - {}: node={} driver={} connectors=[{}]",
            card.card_name, card.dev_node, driver, connectors
        ));
    }

    lines.join("\n")
}

/// Persists Option A spike [`HandoffMetrics`] either into a `HandoffStore` directory
/// or directly to a JSON file path.
pub fn record_handoff_metrics(
    target: &Path,
    metrics: &HandoffMetrics,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    if target.is_dir() {
        let store = HandoffStore::in_dir(target);
        store.write_metrics(metrics)?;
        return Ok(store.metrics_path().to_path_buf());
    }

    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(metrics)?;
    fs::write(target, format!("{json}\n"))?;
    Ok(target.to_path_buf())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use mavericks_ipc::session::HandoffMetrics;

    use super::{
        format_drm_probe, is_primary_drm_card_name, parse_driver_name, probe_drm_in,
        record_handoff_metrics,
    };

    #[test]
    fn parses_sysfs_driver_symlink_and_filters_card_names() {
        assert_eq!(
            parse_driver_name(Path::new("../../../../bus/pci/drivers/amdgpu")).as_deref(),
            Some("amdgpu")
        );
        assert_eq!(parse_driver_name(Path::new("")), None);

        assert!(is_primary_drm_card_name("card0"));
        assert!(is_primary_drm_card_name("card12"));
        assert!(!is_primary_drm_card_name("card0-DP-1"));
        assert!(!is_primary_drm_card_name("renderD128"));
    }

    #[test]
    fn probes_mock_sysfs_and_records_handoff_metrics() {
        let root = std::env::temp_dir().join(format!(
            "mavericks-compositor-spike-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);

        let sys_drm = root.join("sys/class/drm");
        let dev_dri = root.join("dev/dri");
        fs::create_dir_all(sys_drm.join("card0/device")).unwrap();
        fs::create_dir_all(sys_drm.join("card0-DP-1")).unwrap();
        fs::create_dir_all(&dev_dri).unwrap();
        fs::write(dev_dri.join("card0"), b"").unwrap();
        fs::write(sys_drm.join("card0-DP-1/status"), b"connected\n").unwrap();
        symlink(
            Path::new("../../../bus/pci/drivers/i915"),
            sys_drm.join("card0/device/driver"),
        )
        .unwrap();

        let report = probe_drm_in(&sys_drm, &dev_dri);
        assert_eq!(report.primary_driver, "i915");
        assert!(report.kms_ready);
        assert_eq!(report.cards.len(), 1);
        assert_eq!(
            report.cards[0].connected_connectors,
            vec!["card0-DP-1".to_string()]
        );

        let formatted = format_drm_probe(&report);
        assert!(formatted.contains("i915"));
        assert!(formatted.contains("card0-DP-1"));

        let metrics = HandoffMetrics {
            auth_to_first_frame_ms: 42,
            blank_duration_ms: 0,
            modeset_flash_observed: false,
            input_routed_ok: true,
            gpu_driver: report.primary_driver,
            notes: "unit test spike".to_string(),
        };
        let out_file = root.join("metrics/handoff_metrics.json");
        let written = record_handoff_metrics(&out_file, &metrics).unwrap();
        let decoded: HandoffMetrics =
            serde_json::from_str(&fs::read_to_string(written).unwrap()).unwrap();
        assert_eq!(decoded, metrics);

        let _ = fs::remove_dir_all(&root);
    }
}
