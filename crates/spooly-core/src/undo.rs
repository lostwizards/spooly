//! Field-level undo. A step records the records a manual change touched (before and after, as
//! JSON). Undoing it reverts only the FIELDS it changed, so whatever happened to those records
//! since (a sync, typing elsewhere) is kept.

use crate::id::Id;
use crate::msg::Msg;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::time::Instant;

pub trait Record: Clone + PartialEq + Serialize + DeserializeOwned {
    fn record_id(&self) -> Id;
    /// JSON keys that undo never puts back (derived values).
    const DERIVED: &'static [&'static str] = &[];
}

#[derive(Clone, Debug)]
pub struct Change {
    pub id: Id,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct UndoStep {
    pub label: Msg,
    /// Consecutive changes with the same key are one step (typing in a field).
    pub coalesce_key: Option<String>,
    pub date: Instant,
    pub spools: Vec<Change>,
    pub history: Vec<Change>,
    pub deleted_spools: Vec<Change>,
    pub queue: Vec<Change>,
    pub projects: Vec<Change>,
}

impl UndoStep {
    pub fn is_empty(&self) -> bool {
        self.spools.is_empty()
            && self.history.is_empty()
            && self.deleted_spools.is_empty()
            && self.queue.is_empty()
            && self.projects.is_empty()
    }
}

fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Every record that changed, appeared (before = None) or disappeared (after = None).
pub fn changes<T: Record>(old: &[T], new: &[T]) -> Vec<Change> {
    let mut old_by_id: HashMap<Id, &T> = HashMap::new();
    for r in old {
        old_by_id.entry(r.record_id()).or_insert(r);
    }
    let mut new_by_id: HashMap<Id, &T> = HashMap::new();
    for r in new {
        new_by_id.entry(r.record_id()).or_insert(r);
    }
    let mut result = vec![];
    for r in old {
        let id = r.record_id();
        if old_by_id.get(&id).map(|x| std::ptr::eq(*x, r)) != Some(true) {
            continue;
        }
        match new_by_id.get(&id) {
            Some(n) if *n == r => {}
            other => result.push(Change { id, before: Some(to_value(r)), after: other.map(|n| to_value(*n)) }),
        }
    }
    for r in new {
        let id = r.record_id();
        if !old_by_id.contains_key(&id) && new_by_id.get(&id).map(|x| std::ptr::eq(*x, r)) == Some(true) {
            result.push(Change { id, before: None, after: Some(to_value(r)) });
        }
    }
    result
}

/// Two consecutive changes as one: the first "before", the last "after".
pub fn merged(older: &[Change], newer: &[Change]) -> Vec<Change> {
    let mut result = older.to_vec();
    for change in newer {
        if let Some(existing) = result.iter_mut().find(|c| c.id == change.id) {
            existing.after = change.after.clone();
        } else {
            result.push(change.clone());
        }
    }
    result.retain(|c| c.before != c.after);
    result
}

/// Applies (or reverts) changes to `current`, field by field.
pub fn applying<T: Record>(changes: &[Change], current: &mut Vec<T>, reverting: bool) {
    for change in changes {
        let (from, to) = if reverting { (&change.after, &change.before) } else { (&change.before, &change.after) };
        let index = current.iter().position(|r| r.record_id() == change.id);
        match (from, to) {
            (Some(Value::Object(from)), Some(Value::Object(to))) => {
                // Gone in the meantime (a sync dropped it): it stays gone.
                let Some(index) = index else { continue };
                let Value::Object(mut now) = to_value(&current[index]) else { continue };
                apply_fields(&mut now, from, to, T::DERIVED);
                if let Ok(updated) = serde_json::from_value::<T>(Value::Object(now)) {
                    current[index] = updated;
                }
            }
            (None, Some(to)) => {
                if index.is_none() {
                    if let Ok(record) = serde_json::from_value::<T>(to.clone()) {
                        current.push(record);
                    }
                }
            }
            (Some(_), None) => {
                if let Some(index) = index {
                    current.remove(index);
                }
            }
            _ => {}
        }
    }
}

fn apply_fields(now: &mut Map<String, Value>, from: &Map<String, Value>, to: &Map<String, Value>, derived: &[&str]) {
    let keys: Vec<&String> = from.keys().chain(to.keys()).collect();
    for key in keys {
        if derived.contains(&key.as_str()) || from.get(key) == to.get(key) {
            continue;
        }
        match to.get(key) {
            Some(v) => {
                now.insert(key.clone(), v.clone());
            }
            None => {
                now.remove(key);
            }
        }
    }
}

/// What the undo notice shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// A change was made (or redone): it can be undone.
    Done(Msg),
    /// A change was undone: it can be redone.
    Undone(Msg),
}
