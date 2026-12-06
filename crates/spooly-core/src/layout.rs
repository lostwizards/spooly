//! How the active spools are arranged in the Library: identical spools stacked, grouped in
//! material sections, laid out in two columns. Plain functions of the spools.

use crate::id::Id;
use crate::model::FilamentSpool;
use std::collections::HashMap;

/// One card of the library: a spool on its own, or several identical ones stacked. The first
/// spool is the one on top, the one the next print will use.
#[derive(Clone, Debug, PartialEq)]
pub struct SpoolStack {
    pub id: String,
    /// Never empty.
    pub spools: Vec<FilamentSpool>,
}

impl SpoolStack {
    pub fn top(&self) -> &FilamentSpool {
        &self.spools[0]
    }
    pub fn is_stack(&self) -> bool {
        self.spools.len() > 1
    }
    pub fn total_grams(&self) -> f64 {
        self.spools.iter().map(|s| s.remaining_grams).sum()
    }
    /// Where the stack goes in its section: where its first spool was put.
    pub fn position(&self) -> i64 {
        self.spools.iter().map(|s| s.library_order.unwrap_or(i64::MAX)).min().unwrap_or(i64::MAX)
    }
}

/// The cards of one material family ("PLA", "PETG", "TPU"…).
#[derive(Clone, Debug, PartialEq)]
pub struct LibrarySection {
    pub family: String,
    pub items: Vec<SpoolStack>,
}

impl LibrarySection {
    pub fn spool_count(&self) -> usize {
        self.items.iter().map(|i| i.spools.len()).sum()
    }
    pub fn total_grams(&self) -> f64 {
        self.items.iter().map(|i| i.total_grams()).sum()
    }
}

const LEFT_FAMILY: &str = "PLA";
const RIGHT_FAMILY: &str = "PETG";

/// Which spool of a stack goes on top: preferred, otherwise the most consumed.
fn goes_first(a: &FilamentSpool, b: &FilamentSpool) -> std::cmp::Ordering {
    b.is_preferred.cmp(&a.is_preferred).then(b.consumed_fraction().total_cmp(&a.consumed_fraction())).then(a.number.cmp(&b.number))
}

/// Identical spools together, except the ones taken out by hand, in the user's order.
pub fn stacks(spools: &[FilamentSpool]) -> Vec<SpoolStack> {
    let mut groups: HashMap<String, Vec<FilamentSpool>> = HashMap::new();
    let mut result = vec![];
    for s in spools {
        if s.is_unstacked {
            result.push(SpoolStack { id: s.id.to_string(), spools: vec![s.clone()] });
        } else {
            groups.entry(s.stack_key()).or_default().push(s.clone());
        }
    }
    for (key, mut members) in groups {
        members.sort_by(goes_first);
        result.push(SpoolStack { id: key, spools: members });
    }
    result.sort_by(|a, b| a.position().cmp(&b.position()).then(a.top().number.cmp(&b.top().number)));
    result
}

/// PLA, PETG, then the other families in alphabetical order. Empty families are left out.
pub fn sections(spools: &[FilamentSpool]) -> Vec<LibrarySection> {
    let items = stacks(spools);
    let mut others: Vec<String> =
        items.iter().map(|i| i.top().material_family()).filter(|f| f != LEFT_FAMILY && f != RIGHT_FAMILY).collect();
    others.sort();
    others.dedup();
    [LEFT_FAMILY.to_string(), RIGHT_FAMILY.to_string()]
        .into_iter()
        .chain(others)
        .filter_map(|family| {
            let members: Vec<SpoolStack> = items.iter().filter(|i| i.top().material_family() == family).cloned().collect();
            (!members.is_empty()).then_some(LibrarySection { family, items: members })
        })
        .collect()
}

/// PLA on the left, PETG on the right, each other family under the shorter column.
pub fn columns(sections: Vec<LibrarySection>) -> (Vec<LibrarySection>, Vec<LibrarySection>) {
    let mut left = vec![];
    let mut right = vec![];
    let height = |c: &Vec<LibrarySection>| c.iter().map(|s| s.items.len() + 1).sum::<usize>();
    for s in sections {
        match s.family.as_str() {
            LEFT_FAMILY => left.push(s),
            RIGHT_FAMILY => right.push(s),
            _ => {
                if height(&right) < height(&left) {
                    right.push(s)
                } else {
                    left.push(s)
                }
            }
        }
    }
    (left, right)
}

/// Spools of a section in their new order, after dropping `moved` where `target` is.
pub fn reordering(section: &LibrarySection, moved: &str, target: &str) -> Option<Vec<Id>> {
    if moved == target {
        return None;
    }
    let from = section.items.iter().position(|i| i.id == moved)?;
    let to = section.items.iter().position(|i| i.id == target)?;
    let mut items = section.items.clone();
    let item = items.remove(from);
    items.insert(to, item);
    Some(items.iter().flat_map(|i| i.spools.iter().map(|s| s.id)).collect())
}
