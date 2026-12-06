//! Every number of the Expenses tab, computed from the store for one period.

use crate::grouping;
use crate::id::Id;
use crate::model::*;
use crate::store::Store;
use crate::time::{distant_past, Date};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone, Utc};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MoneyPeriod {
    All,
    Year,
    Month,
}

impl MoneyPeriod {
    pub const ALL: [MoneyPeriod; 3] = [MoneyPeriod::All, MoneyPeriod::Year, MoneyPeriod::Month];

    /// First moment counted (None = everything): the start of the month 11 months ago, or the
    /// start of the day 29 days ago, in local time.
    pub fn start(self) -> Option<Date> {
        let today = Local::now().date_naive();
        let day = match self {
            MoneyPeriod::All => return None,
            MoneyPeriod::Year => add_months(NaiveDate::from_ymd_opt(today.year(), today.month(), 1)?, -11),
            MoneyPeriod::Month => today - Duration::days(29),
        };
        local_midnight(day)
    }

    /// Width of one bar of the spending chart: days for the 30-day view, months otherwise.
    pub fn by_day(self) -> bool {
        self == MoneyPeriod::Month
    }
}

fn add_months(d: NaiveDate, months: i32) -> NaiveDate {
    let total = d.year() * 12 + d.month0() as i32 + months;
    NaiveDate::from_ymd_opt(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, 1).unwrap_or(d)
}

fn local_midnight(day: NaiveDate) -> Option<Date> {
    Local.from_local_datetime(&day.and_hms_opt(0, 0, 0)?).earliest().map(|d| d.with_timezone(&Utc))
}

/// Start (local day or month) of the bucket a date falls in, as a local date.
pub fn bucket_of(date: Date, by_day: bool) -> NaiveDate {
    let local = date.with_timezone(&Local).date_naive();
    if by_day {
        local
    } else {
        NaiveDate::from_ymd_opt(local.year(), local.month(), 1).unwrap_or(local)
    }
}

/// One print (all its filament entries merged).
#[derive(Clone, Debug)]
pub struct PrintLine {
    pub id: String,
    /// First entry of the print: its title and date.
    pub entry: PrintHistoryEntry,
    pub grams: f64,
    pub cost: f64,
    /// false when part of the print has no cost.
    pub is_costed: bool,
    pub failed: bool,
}

impl PrintLine {
    fn new(id: String, entry: &PrintHistoryEntry) -> Self {
        PrintLine { id, entry: entry.clone(), grams: 0.0, cost: 0.0, is_costed: true, failed: false }
    }
    pub fn date(&self) -> Date {
        self.entry.date
    }
}

/// All the prints of one model (its plates and versions) and what they cost.
#[derive(Clone, Debug, Default)]
pub struct PrintGroupCost {
    pub key: String,
    pub name: String,
    /// Newest first.
    pub entries: Vec<PrintHistoryEntry>,
    pub cost: f64,
    pub grams: f64,
    pub prints: HashSet<String>,
    pub titles: Vec<String>,
    pub lines: Vec<PrintLine>,
}

impl PrintGroupCost {
    pub fn print_count(&self) -> usize {
        self.prints.len()
    }
    pub fn cover(&self) -> Option<&PrintHistoryEntry> {
        self.entries.iter().find(|e| e.cover_url.is_some()).or(self.entries.first())
    }
}

#[derive(Clone, Debug)]
pub struct Bucket {
    pub start: NaiveDate,
    pub cost: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Slice {
    pub name: String,
    pub cost: f64,
    pub grams: f64,
    pub color_hex: Option<String>,
    pub spool_number: Option<i64>,
    pub prints: HashSet<String>,
    pub lines: Vec<PrintLine>,
}

#[derive(Clone, Debug, Default)]
pub struct MoneyStats {
    pub total: f64,
    pub costed_grams: f64,
    /// Prints that really ran (not excluded, not in progress).
    pub print_count: usize,
    pub failed_count: usize,
    pub failed_cost: f64,
    pub uncosted_count: usize,
    pub uncosted_grams: f64,
    pub groups: Vec<PrintGroupCost>,
    pub lines: Vec<PrintLine>,
    /// Cost of the filament used by the prints, per day/month.
    pub buckets: Vec<Bucket>,
    /// Prices of the spools ordered, per day/month, on the same axis.
    pub purchase_buckets: Vec<Bucket>,
    pub by_material: Vec<Slice>,
    pub by_spool: Vec<Slice>,
    pub priciest_print: Option<(String, f64, Date)>,
    pub invested: f64,
    pub spools_bought: usize,
    pub remaining_value: f64,
    pub spools_without_price: usize,
    /// Money lost to failures, purges and tests, estimated from finished spools only.
    pub waste_estimate: f64,
    pub waste_estimate_grams: f64,
    pub finished_spools_counted: usize,
}

impl MoneyStats {
    pub fn average_per_print(&self) -> Option<f64> {
        (self.print_count > 0 && self.total > 0.0).then(|| self.total / self.print_count as f64)
    }
    pub fn average_per_kg(&self) -> Option<f64> {
        (self.costed_grams > 0.0).then(|| self.total / self.costed_grams * 1000.0)
    }
    pub fn priciest_bucket(&self) -> Option<&Bucket> {
        self.buckets.iter().filter(|b| b.cost > 0.0).max_by(|a, b| a.cost.total_cmp(&b.cost))
    }

    pub fn compute(store: &Store, period: MoneyPeriod) -> MoneyStats {
        let mut st = MoneyStats::default();
        let spools_by_id = store.spools_by_id();
        let start = period.start();
        let by_day = period.by_day();
        let mut entries: Vec<&PrintHistoryEntry> = store.history.iter().filter(|e| start.is_none_or(|s| e.date >= s)).collect();
        entries.sort_by(|a, b| b.date.cmp(&a.date));

        let mut groups: HashMap<String, PrintGroupCost> = HashMap::new();
        let mut print_costs: HashMap<String, (String, f64, Date)> = HashMap::new();
        let mut real = HashSet::new();
        let mut failed = HashSet::new();
        let mut materials: HashMap<String, Slice> = HashMap::new();
        let mut spool_slices: HashMap<Id, Slice> = HashMap::new();
        let mut bucket_sums: HashMap<NaiveDate, f64> = HashMap::new();
        let mut lines: HashMap<String, PrintLine> = HashMap::new();
        let mut names: HashMap<String, (String, String)> = HashMap::new();

        for e in &entries {
            let spool = e.costing_spool_id().and_then(|id| spools_by_id.get(&id).copied());
            let cost = spool.and_then(|s| e.cost_with(s));
            let value = cost.unwrap_or(0.0);
            let grams = e.charged_grams();
            let pid = e.print_id();

            if !e.excluded_from_stock {
                let line = lines.entry(pid.clone()).or_insert_with(|| PrintLine::new(pid.clone(), e));
                line.grams += grams;
                line.cost += value;
                if cost.is_none() && grams > 0.0 {
                    line.is_costed = false;
                }
                if e.outcome == PrintOutcome::Failed {
                    line.failed = true;
                }
            }
            if !e.excluded_from_stock && e.outcome != PrintOutcome::InProgress {
                real.insert(pid.clone());
                if e.outcome == PrintOutcome::Failed {
                    failed.insert(pid.clone());
                    st.failed_cost += value;
                }
            }
            if grams > 0.0 && cost.is_none() {
                st.uncosted_count += 1;
                st.uncosted_grams += grams;
            }
            st.total += value;
            if cost.is_some() {
                st.costed_grams += grams;
            }

            let (gkey, gname) = names
                .entry(e.object_name.clone())
                .or_insert_with(|| (store.title_info(&e.object_name).0, grouping::base_name(&e.object_name)))
                .clone();
            // Untitled prints have nothing in common: each one stays on its own.
            let key = if gkey.is_empty() { format!("untitled\n{pid}") } else { gkey };
            let g = groups.entry(key.clone()).or_insert_with(|| PrintGroupCost { key, name: gname, ..Default::default() });
            g.entries.push((*e).clone());
            g.cost += value;
            g.grams += grams;
            if !e.excluded_from_stock {
                g.prints.insert(pid.clone());
            }
            if !g.titles.contains(&e.object_name) {
                g.titles.push(e.object_name.clone());
            }

            if value <= 0.0 {
                continue;
            }
            let pc = print_costs.entry(pid.clone()).or_insert((e.object_name.clone(), 0.0, e.date));
            pc.1 += value;

            let material = if e.has_known_filament() {
                e.material.clone()
            } else {
                spool.map(|s| s.material.clone()).unwrap_or_else(|| e.material.clone())
            };
            let m = materials.entry(material.clone()).or_insert_with(|| Slice { name: material, ..Default::default() });
            m.cost += value;
            m.grams += grams;
            m.prints.insert(pid.clone());
            if let Some(s) = spool {
                let sl = spool_slices.entry(s.id).or_insert_with(|| Slice {
                    name: format!("#{} · {}", s.number, s.material),
                    color_hex: Some(s.color.clone()),
                    spool_number: Some(s.number),
                    ..Default::default()
                });
                sl.cost += value;
                sl.grams += grams;
            }
            *bucket_sums.entry(bucket_of(e.date, by_day)).or_default() += value;
        }

        st.print_count = real.len();
        st.failed_count = failed.len();
        let lines_for = |ids: &HashSet<String>| -> Vec<PrintLine> {
            let mut v: Vec<PrintLine> = ids.iter().filter_map(|i| lines.get(i).cloned()).collect();
            v.sort_by(|a, b| b.date().cmp(&a.date()).then(a.id.cmp(&b.id)));
            v
        };
        st.groups = groups
            .into_values()
            .map(|mut g| {
                g.lines = lines_for(&g.prints);
                g
            })
            .collect();
        st.groups.sort_by(|a, b| b.cost.total_cmp(&a.cost).then(a.key.cmp(&b.key)));
        st.lines = lines_for(&real);
        st.priciest_print = print_costs.into_values().max_by(|a, b| a.1.total_cmp(&b.1));
        st.by_material = materials
            .into_values()
            .map(|mut s| {
                s.lines = lines_for(&s.prints);
                s
            })
            .collect();
        st.by_material.sort_by(|a, b| b.cost.total_cmp(&a.cost));
        st.by_spool = spool_slices.into_values().collect();
        st.by_spool.sort_by(|a, b| b.cost.total_cmp(&a.cost));

        let mut purchase_sums: HashMap<NaiveDate, f64> = HashMap::new();
        let ordered: Vec<&FilamentSpool> = store.spools.iter().filter(|s| s.price.is_some() && s.order_date > distant_past()).collect();
        for s in &ordered {
            if start.is_none_or(|st| s.order_date >= st) {
                *purchase_sums.entry(bucket_of(s.order_date, by_day)).or_default() += s.price.unwrap_or(0.0);
            }
        }

        // Continuous axis: empty months/days are shown as zero, not skipped.
        let earliest = [entries.last().map(|e| e.date), ordered.iter().map(|s| s.order_date).min()].into_iter().flatten().min();
        if let Some(first) = start.or(earliest) {
            let mut cursor = bucket_of(first, by_day);
            let end = bucket_of(crate::time::now(), by_day);
            while cursor <= end && st.buckets.len() < 600 {
                st.buckets.push(Bucket { start: cursor, cost: bucket_sums.get(&cursor).copied().unwrap_or(0.0) });
                st.purchase_buckets.push(Bucket { start: cursor, cost: purchase_sums.get(&cursor).copied().unwrap_or(0.0) });
                cursor = if by_day { cursor + Duration::days(1) } else { add_months(cursor, 1) };
            }
        }

        // A finished spool belongs to the period when its last print does.
        let mut last_print: HashMap<Id, Date> = HashMap::new();
        for e in &store.history {
            if let Some(id) = e.assigned_spool_id {
                let d = last_print.entry(id).or_insert(e.date);
                if e.date > *d {
                    *d = e.date;
                }
            }
        }
        for s in &store.spools {
            if let (Some(per_gram), Some(lost)) = (s.cost_per_gram(), store.grams_lost_to_failures(s)) {
                if start.is_none_or(|st| last_print.get(&s.id).copied().unwrap_or_else(distant_past) >= st) {
                    st.waste_estimate += lost * per_gram;
                    st.waste_estimate_grams += lost;
                    st.finished_spools_counted += 1;
                }
            }
            if start.is_none_or(|st| s.order_date >= st) {
                match s.price {
                    Some(p) => {
                        st.invested += p;
                        st.spools_bought += 1;
                    }
                    None => st.spools_without_price += 1,
                }
            }
            if !s.is_archived {
                if let Some(per_gram) = s.cost_per_gram() {
                    st.remaining_value += s.remaining_grams.max(0.0) * per_gram;
                }
            }
        }
        st
    }
}

/// How much of one filament a project used.
#[derive(Clone, Debug)]
pub struct ProjectFilament {
    pub material: String,
    pub color: String,
    pub grams: f64,
}

/// What a project cost and used in a period.
#[derive(Clone, Debug)]
pub struct ProjectStats {
    pub project: PrintProject,
    pub prints_cost: f64,
    pub grams: f64,
    pub uncosted_grams: f64,
    pub baseplates_cost: f64,
    pub failed_count: usize,
    pub lines: Vec<PrintLine>,
    pub filaments: Vec<ProjectFilament>,
    pub extras: Vec<ProjectExtra>,
}

impl ProjectStats {
    pub fn extras_cost(&self) -> f64 {
        self.extras.iter().map(|e| e.cost).sum()
    }
    pub fn total(&self) -> f64 {
        self.prints_cost + self.extras_cost()
    }
    pub fn cover(&self) -> Option<&PrintHistoryEntry> {
        self.lines.iter().find(|l| l.entry.cover_url.is_some()).map(|l| &l.entry)
    }

    /// `entries`: the history of the period, newest first. `color_name` gives the display name of
    /// a filament color (translated by the UI).
    fn compute(
        project: &PrintProject,
        members: &HashSet<String>,
        entries: &[&PrintHistoryEntry],
        spools: &HashMap<Id, &FilamentSpool>,
        start: Option<Date>,
    ) -> ProjectStats {
        let mut st = ProjectStats {
            project: project.clone(),
            prints_cost: 0.0,
            grams: 0.0,
            uncosted_grams: 0.0,
            baseplates_cost: 0.0,
            failed_count: 0,
            lines: vec![],
            filaments: vec![],
            extras: project.extras.iter().filter(|x| start.is_none_or(|s| x.date >= s)).cloned().collect(),
        };
        let mut by_print: HashMap<String, PrintLine> = HashMap::new();
        let mut order = vec![];
        let mut filaments: Vec<ProjectFilament> = vec![];
        let mut failed = HashSet::new();
        for e in entries {
            let pid = e.print_id();
            if !members.contains(&pid) || e.excluded_from_stock {
                continue;
            }
            let spool = e.costing_spool_id().and_then(|id| spools.get(&id).copied());
            let cost = spool.and_then(|s| e.cost_with(s));
            let used = e.charged_grams();
            if !by_print.contains_key(&pid) {
                order.push(pid.clone());
            }
            let line = by_print.entry(pid.clone()).or_insert_with(|| PrintLine::new(pid.clone(), e));
            line.grams += used;
            line.cost += cost.unwrap_or(0.0);
            if cost.is_none() && used > 0.0 {
                line.is_costed = false;
            }
            if e.outcome == PrintOutcome::Failed {
                line.failed = true;
                failed.insert(pid.clone());
            }
            st.prints_cost += cost.unwrap_or(0.0);
            st.grams += used;
            if cost.is_none() {
                st.uncosted_grams += used;
            }
            if grouping::looks_like_baseplate(&e.object_name) {
                st.baseplates_cost += cost.unwrap_or(0.0);
            }
            if used > 0.0 {
                // A print with no filament of its own shows the one of its spool.
                let (material, color) = if e.has_known_filament() {
                    (e.material.clone(), e.color.clone())
                } else {
                    (
                        spool.map(|s| s.material.clone()).unwrap_or_else(|| e.material.clone()),
                        spool.map(|s| s.color.clone()).unwrap_or_else(|| e.color.clone()),
                    )
                };
                match filaments.iter_mut().find(|f| f.material == material && f.color == color) {
                    Some(f) => f.grams += used,
                    None => filaments.push(ProjectFilament { material, color, grams: used }),
                }
            }
        }
        st.lines = order.into_iter().filter_map(|p| by_print.remove(&p)).collect();
        st.failed_count = failed.len();
        filaments.sort_by(|a, b| b.grams.total_cmp(&a.grams));
        st.filaments = filaments;
        st
    }
}

/// Caches of the store's derived numbers, keyed by the data versions and the day.
#[derive(Default)]
pub struct Caches {
    pub(crate) titles: HashMap<String, (String, bool)>,
    pub(crate) members_version: (u64, u64),
    pub(crate) members: HashMap<Id, HashSet<String>>,
    money: HashMap<MoneyPeriod, (u64, NaiveDate, std::rc::Rc<MoneyStats>)>,
    projects: HashMap<MoneyPeriod, ((u64, u64), NaiveDate, std::rc::Rc<Vec<ProjectStats>>)>,
}

impl Store {
    /// The numbers of the Expenses tab, recomputed only when the data (or the day) changes.
    pub fn money_stats(&self, period: MoneyPeriod) -> std::rc::Rc<MoneyStats> {
        let today = Local::now().date_naive();
        if let Some((v, d, s)) = self.caches.borrow().money.get(&period) {
            if *v == self.data_version && *d == today {
                return s.clone();
            }
        }
        let stats = std::rc::Rc::new(MoneyStats::compute(self, period));
        self.caches.borrow_mut().money.insert(period, (self.data_version, today, stats.clone()));
        stats
    }

    /// Cost and filament use of every project in a period.
    pub fn project_stats(&self, period: MoneyPeriod) -> std::rc::Rc<Vec<ProjectStats>> {
        let today = Local::now().date_naive();
        let version = (self.data_version, self.projects_version);
        if let Some((v, d, s)) = self.caches.borrow().projects.get(&period) {
            if *v == version && *d == today {
                return s.clone();
            }
        }
        let spools = self.spools_by_id();
        let start = period.start();
        let mut entries: Vec<&PrintHistoryEntry> = self.history.iter().filter(|e| start.is_none_or(|s| e.date >= s)).collect();
        entries.sort_by(|a, b| b.date.cmp(&a.date));
        let stats: Vec<ProjectStats> =
            self.projects.iter().map(|p| ProjectStats::compute(p, &self.member_prints(p), &entries, &spools, start)).collect();
        let stats = std::rc::Rc::new(stats);
        self.caches.borrow_mut().projects.insert(period, (version, today, stats.clone()));
        stats
    }
}
