//! Checks GitHub for a newer release of Spooly. Only the public release list is read: nothing
//! about the user or their data is sent.

use std::time::Duration;

/// Where the releases are published.
pub const RELEASES_PAGE: &str = "https://github.com/lostwizards/spooly/releases/latest";
const LATEST_API: &str = "https://api.github.com/repos/lostwizards/spooly/releases/latest";

/// The version of the latest release ("0.2.0", without the "v" of the tag).
pub fn latest_version() -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .user_agent("Spooly")
        .https_only(true)
        .build()
        .into();
    let mut resp = agent.get(LATEST_API).header("Accept", "application/vnd.github+json").call().map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = json["tag_name"].as_str().ok_or("no tag_name")?;
    Ok(tag.trim().trim_start_matches(['v', 'V']).to_string())
}

/// True when `latest` is a higher version than `current` ("0.10.0" > "0.9.3").
pub fn is_newer(latest: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        // Pre-release and build suffixes ("1.2.0-beta") are ignored.
        let core = v.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("");
        let mut p: Vec<u64> = core.split('.').map(|n| n.parse().unwrap_or(0)).collect();
        p.resize(3.max(p.len()), 0);
        p
    }
    let (mut a, mut b) = (parts(latest), parts(current));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("v0.10.0", "0.9.3"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }
}
