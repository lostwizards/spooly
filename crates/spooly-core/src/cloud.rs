//! Client for the UNOFFICIAL Bambu Lab cloud API (reverse-engineered by the community, the same
//! one the phone app uses). Not documented or guaranteed by Bambu Lab: if the endpoints change,
//! this client has to be updated. Blocking: call it from a background thread.

use crate::color;
use crate::model::PrintOutcome;
use crate::time::{self, Date};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const BASE: &str = "https://api.bambulab.com";
const PAGE_SIZE: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub enum CloudError {
    /// Network failure (offline, DNS, TLS…), with the underlying message.
    Network(String),
    InvalidResponse,
    WrongCredentials,
    SessionExpired,
    ServerError(u16),
}

impl std::fmt::Display for CloudError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CloudError::Network(m) => write!(f, "network error: {m}"),
            CloudError::InvalidResponse => write!(f, "unexpected response from the Bambu server"),
            CloudError::WrongCredentials => write!(f, "invalid email, password or code"),
            CloudError::SessionExpired => write!(f, "Bambu session expired"),
            CloudError::ServerError(s) => write!(f, "Bambu server error ({s})"),
        }
    }
}

impl std::error::Error for CloudError {}

pub enum LoginResult {
    Success {
        token: String,
    },
    /// Bambu emailed a 6-digit code: call `verify_code` next.
    VerificationCodeRequired,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteFilament {
    pub material: Option<String>,
    /// "#RRGGBB"
    pub color: Option<String>,
    pub grams: f64,
}

#[derive(Clone, Debug)]
pub struct RemoteTask {
    pub id: String,
    pub design_title: String,
    pub device_name: String,
    pub start: Date,
    pub end: Option<Date>,
    /// One element per filament actually used, never empty.
    pub filaments: Vec<RemoteFilament>,
    /// Remote cover link. It expires within an hour: download it during the same sync.
    pub cover_url: Option<String>,
    pub outcome: PrintOutcome,
}

/// A printer bound to the Bambu account. Only what the welcome shows is read from the answer:
/// the serial number and the LAN access code Bambu also sends are ignored.
#[derive(Clone, Debug, PartialEq)]
pub struct RemotePrinter {
    pub name: String,
    /// Product name: "A1", "A1 mini", "P1S", "X1 Carbon"…
    pub model: String,
    pub online: bool,
}

pub fn parse_printers(json: &Value) -> Vec<RemotePrinter> {
    json.get("devices")
        .and_then(Value::as_array)
        .map(|devices| {
            devices
                .iter()
                .map(|d| RemotePrinter {
                    name: d.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    model: non_empty(d.get("dev_product_name")).unwrap_or_default(),
                    online: d.get("online").and_then(Value::as_bool).unwrap_or(false),
                })
                .filter(|p| !p.name.is_empty() || !p.model.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub struct Client {
    agent: ureq::Agent,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

fn task_id(t: &Value) -> Option<String> {
    match t.get("id") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn non_empty(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

/// "000000FF" (RRGGBB + alpha) → "#000000".
fn normalized_hex(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    (hex.len() >= 6).then(|| color::normalized(raw))
}

/// Outcome from the task status. Observed values: 2 = finished, 3 = aborted/failed. Any other
/// status with no end time in the past means the print is still running.
pub fn outcome(status: Option<i64>, end: Option<Date>, now: Date) -> PrintOutcome {
    match status {
        Some(2) => PrintOutcome::Completed,
        Some(3) => PrintOutcome::Failed,
        _ => match end {
            Some(e) if e <= now => PrintOutcome::Completed,
            _ => PrintOutcome::InProgress,
        },
    }
}

/// Filaments used by a task. If every AMS slot has a weight they are used as they are
/// (zero-weight slots dropped); otherwise the whole weight goes on the first slot.
pub fn filaments(task: &Value, total_weight: f64) -> Vec<RemoteFilament> {
    let mapping: Vec<&Value> = task.get("amsDetailMapping").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
    let filament = |slot: Option<&Value>, grams: f64| {
        let reported =
            non_empty(slot.and_then(|s| s.get("targetFilamentType"))).or_else(|| non_empty(slot.and_then(|s| s.get("filamentType"))));
        // The preset ID tells PLA Matte from PLA, which the type alone does not.
        let preset = ["targetFilamentId", "filamentId", "trayInfoIdx"].iter().find_map(|k| non_empty(slot.and_then(|s| s.get(*k))));
        let material = crate::filament_ids::resolve_material(preset.as_deref(), reported);
        let color = non_empty(slot.and_then(|s| s.get("targetColor")))
            .or_else(|| non_empty(slot.and_then(|s| s.get("sourceColor"))))
            .and_then(|c| normalized_hex(&c));
        RemoteFilament { material, color, grams }
    };
    let weights: Vec<Option<f64>> = mapping.iter().map(|s| s.get("weight").and_then(number)).collect();
    if mapping.len() > 1 && weights.iter().all(Option::is_some) {
        let used: Vec<RemoteFilament> =
            mapping.iter().zip(weights.iter().flatten()).filter(|(_, w)| **w > 0.0).map(|(s, w)| filament(Some(s), *w)).collect();
        if !used.is_empty() {
            return used;
        }
    }
    vec![filament(mapping.first().copied(), total_weight)]
}

impl Client {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .user_agent("Spooly")
            // Never talk to Bambu (or fetch a cover) over plain HTTP, even after a redirect.
            .https_only(true)
            .build();
        Client { agent: config.into() }
    }

    fn post(&self, path: &str, body: Value) -> Result<(u16, Value), CloudError> {
        let mut resp = self
            .agent
            .post(&format!("{BASE}{path}"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| CloudError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    /// Only these statuses mean the credentials were refused.
    fn check_login_status(status: u16) -> Result<(), CloudError> {
        match status {
            200 => Ok(()),
            400 | 401 | 403 => Err(CloudError::WrongCredentials),
            s => Err(CloudError::ServerError(s)),
        }
    }

    /// Step 1: email + password.
    pub fn login(&self, email: &str, password: &str) -> Result<LoginResult, CloudError> {
        let (status, json) = self.post("/v1/user-service/user/login", json!({"account": email, "password": password, "apiError": ""}))?;
        Self::check_login_status(status)?;
        if let Some(token) = non_empty(json.get("accessToken")) {
            return Ok(LoginResult::Success { token });
        }
        if json.get("loginType").and_then(Value::as_str) == Some("verifyCode") {
            return Ok(LoginResult::VerificationCodeRequired);
        }
        Err(CloudError::WrongCredentials)
    }

    /// Asks Bambu to email the code again.
    pub fn send_verification_code(&self, email: &str) -> Result<(), CloudError> {
        self.post("/v1/user-service/user/sendemail/code", json!({"email": email, "type": "codeLogin"}))?;
        Ok(())
    }

    /// Step 2: verifies the 6-digit code and returns the access token.
    pub fn verify_code(&self, email: &str, code: &str) -> Result<String, CloudError> {
        let (status, json) = self.post("/v1/user-service/user/login", json!({"account": email, "code": code}))?;
        Self::check_login_status(status)?;
        non_empty(json.get("accessToken")).ok_or(CloudError::WrongCredentials)
    }

    /// The printers bound to the account.
    pub fn printers(&self, token: &str) -> Result<Vec<RemotePrinter>, CloudError> {
        let mut resp = self
            .agent
            .get(&format!("{BASE}/v1/iot-service/api/user/bind"))
            .header("Authorization", &format!("Bearer {token}"))
            .call()
            .map_err(|e| CloudError::Network(e.to_string()))?;
        match resp.status().as_u16() {
            200 => {}
            401 | 403 => return Err(CloudError::SessionExpired),
            s => return Err(CloudError::ServerError(s)),
        }
        let text = resp.body_mut().read_to_string().map_err(|e| CloudError::Network(e.to_string()))?;
        let json: Value = serde_json::from_str(&text).map_err(|_| CloudError::InvalidResponse)?;
        Ok(parse_printers(&json))
    }

    fn download_cover(&self, url: &str) -> Option<Vec<u8>> {
        let mut resp = self.agent.get(url).call().ok()?;
        if resp.status().as_u16() != 200 {
            return None;
        }
        resp.body_mut().with_config().limit(20 * 1024 * 1024).read_to_vec().ok()
    }

    /// Downloads covers with `workers` downloads always in flight (a new one starts as soon as
    /// one ends), calling `on_cover` on the worker thread for each one received, newest first.
    /// Best effort: failed downloads are skipped.
    pub fn download_covers(&self, requests: &[(String, String)], workers: usize, on_cover: impl Fn(&str, Vec<u8>) + Sync) {
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..workers.max(1).min(requests.len()) {
                scope.spawn(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((id, url)) = requests.get(i) else { break };
                    if let Some(data) = self.download_cover(url) {
                        on_cover(id, data);
                    }
                });
            }
        });
    }

    /// Downloads the task history, newest first, following the cursor pagination, and hands
    /// each page to `on_page` as soon as it arrives (with how many prints the cloud says it has
    /// in all), so the caller can show it right away. Covers are not downloaded: see
    /// `download_covers`. With `since`, the sync is incremental: paging stops at the first task
    /// that started at or before it. Returns the cloud's total.
    pub fn download_history(
        &self,
        token: &str,
        since: Option<Date>,
        max_pages: usize,
        mut on_page: impl FnMut(Vec<RemoteTask>, Option<i64>),
    ) -> Result<Option<i64>, CloudError> {
        let mut total = None;
        let now = time::now();
        // Bambu pages by `offset` (it ignores the `after` cursor and answers with the first page
        // again). A page with nothing new ends the paging, so a server change cannot loop.
        let mut seen: HashSet<String> = HashSet::new();
        let mut offset = 0;
        for page in 0..max_pages {
            let req = self
                .agent
                .get(&format!("{BASE}/v1/user-service/my/tasks"))
                .query("limit", PAGE_SIZE.to_string())
                .query("offset", offset.to_string())
                .header("Authorization", &format!("Bearer {token}"))
                .header("Content-Type", "application/json");
            let mut resp = req.call().map_err(|e| CloudError::Network(e.to_string()))?;
            let status = resp.status().as_u16();
            if status == 401 || status == 403 {
                return Err(CloudError::SessionExpired);
            }
            if status != 200 {
                return Err(CloudError::InvalidResponse);
            }
            // An unparseable page must fail the sync: returning what was read so far would count
            // as a successful sync and move the cutoff past tasks never imported.
            let text =
                resp.body_mut().with_config().limit(50 * 1024 * 1024).read_to_string().map_err(|e| CloudError::Network(e.to_string()))?;
            let json: Value = serde_json::from_str(&text).map_err(|_| CloudError::InvalidResponse)?;
            let tasks = json.get("hits").and_then(Value::as_array).ok_or(CloudError::InvalidResponse)?;
            if page == 0 {
                total = json.get("total").and_then(|t| t.as_i64().or_else(|| t.as_str().and_then(|s| s.parse().ok())));
            }
            if tasks.is_empty() {
                break;
            }
            if page > 0 && tasks.iter().filter_map(task_id).all(|id| seen.contains(&id)) {
                break;
            }
            offset += tasks.len();
            let mut page_tasks = vec![];
            let mut reached_cutoff = false;
            for t in tasks {
                let Some(id) = task_id(t) else { continue };
                if !seen.insert(id.clone()) {
                    continue;
                }
                let end = t.get("endTime").and_then(Value::as_str).and_then(time::parse).map(time::saved_precision);
                let Some(start) = t.get("startTime").and_then(Value::as_str).and_then(time::parse).map(time::saved_precision).or(end)
                else {
                    continue;
                };
                if let Some(since) = since {
                    if start <= since {
                        reached_cutoff = true;
                        break;
                    }
                }
                let status = t.get("status").and_then(|s| s.as_i64().or_else(|| s.as_str().and_then(|x| x.parse().ok())));
                let weight = t.get("weight").and_then(number).unwrap_or(0.0);
                page_tasks.push(RemoteTask {
                    id,
                    design_title: t.get("designTitle").and_then(Value::as_str).unwrap_or("").to_string(),
                    device_name: t.get("deviceName").and_then(Value::as_str).unwrap_or("").to_string(),
                    start,
                    end,
                    filaments: filaments(t, weight),
                    cover_url: non_empty(t.get("cover")),
                    outcome: outcome(status, end, now),
                });
            }
            on_page(page_tasks, total);
            // Not `tasks.len() < PAGE_SIZE`: the server may cap the page below the limit asked.
            // An empty page ends the history.
            if reached_cutoff {
                break;
            }
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_multi_filament_tasks() {
        let task = json!({"weight": 30, "amsDetailMapping": [
            {"targetFilamentType": "PLA", "targetColor": "00AE42FF", "weight": 20},
            {"filamentType": "PETG", "sourceColor": "000000FF", "weight": 10},
            {"filamentType": "PLA", "sourceColor": "FFFFFFFF", "weight": 0}
        ]});
        let f = filaments(&task, 30.0);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0], RemoteFilament { material: Some("PLA".into()), color: Some("#00AE42".into()), grams: 20.0 });
        assert_eq!(f[1].material.as_deref(), Some("PETG"));
        let single = json!({"weight": 12, "amsDetailMapping": []});
        assert_eq!(filaments(&single, 12.0), vec![RemoteFilament { material: None, color: None, grams: 12.0 }]);
        let matte = json!({"weight": 5, "amsDetailMapping": [{"filamentType": "PLA", "filamentId": "GFA01", "sourceColor": "FFFFFFFF"}]});
        assert_eq!(filaments(&matte, 5.0)[0].material.as_deref(), Some("PLA Matte"));
    }

    #[test]
    fn printers_keep_only_name_model_and_state() {
        let json = json!({"message": "success", "devices": [
            {"dev_id": "SERIAL", "dev_access_code": "12345678", "name": "A1 di Anna", "dev_product_name": "A1", "online": true},
            {"dev_id": "OTHER", "name": "", "dev_product_name": "P1S", "online": false}
        ]});
        let p = parse_printers(&json);
        assert_eq!(
            p,
            vec![
                RemotePrinter { name: "A1 di Anna".into(), model: "A1".into(), online: true },
                RemotePrinter { name: "".into(), model: "P1S".into(), online: false },
            ]
        );
        assert!(parse_printers(&json!({})).is_empty());
    }

    #[test]
    fn outcomes() {
        let now = time::now();
        assert_eq!(outcome(Some(2), None, now), PrintOutcome::Completed);
        assert_eq!(outcome(Some(3), None, now), PrintOutcome::Failed);
        assert_eq!(outcome(Some(4), None, now), PrintOutcome::InProgress);
        assert_eq!(outcome(None, Some(now), now), PrintOutcome::Completed);
    }
}
