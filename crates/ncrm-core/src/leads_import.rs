//! Bulk import of studio leads / calling data from Excel (.xlsx) or CSV sheets.
//!
//! Reuses `import`'s defensive spreadsheet readers (`check_zip`, cell caps,
//! UTF-8 CSV checks) and shares the dry-run `preview` -> atomic `commit`
//! lifecycle with intra-file & database phone/email deduplication.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::import::{self, ColumnUse, Sheet, Value};
use crate::leads::{self, LeadSource, LeadStatus, NewLead};
use crate::reports::ExportTable;
use crate::{validate, Error, Result};

pub const MAX_LEAD_ROWS: usize = 5000;
const HEADER_SEARCH_ROWS: usize = 10;

const NO_NAME_COLUMN: &str =
    "We couldn't find a Name or Contact Name column. Put column titles in the first row.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LeadCol {
    Name,
    OpportunityName,
    Phone,
    Email,
    Society,
    Branch,
    Style,
    Source,
    SourceTag,
    Stage,
    ExpectedRevenue,
    Priority,
    Notes,
}

impl LeadCol {
    fn label(self) -> &'static str {
        match self {
            LeadCol::Name => "Name",
            LeadCol::OpportunityName => "Opportunity name",
            LeadCol::Phone => "Phone",
            LeadCol::Email => "Email",
            LeadCol::Society => "Society",
            LeadCol::Branch => "Branch",
            LeadCol::Style => "Dance style",
            LeadCol::Source => "Source",
            LeadCol::SourceTag => "Source tag",
            LeadCol::Stage => "Stage",
            LeadCol::ExpectedRevenue => "Expected revenue",
            LeadCol::Priority => "Priority",
            LeadCol::Notes => "Notes",
        }
    }
}

const LEAD_TITLES: &[(LeadCol, &[&str])] = &[
    (
        LeadCol::Name,
        &[
            "name",
            "contact name",
            "lead name",
            "student name",
            "full name",
            "prospect name",
        ],
    ),
    (
        LeadCol::OpportunityName,
        &[
            "opportunity",
            "opportunity name",
            "enquiry",
            "inquiry",
            "subject",
            "title",
        ],
    ),
    (
        LeadCol::Phone,
        &[
            "phone",
            "mobile",
            "whatsapp",
            "phone number",
            "mobile number",
            "whatsapp number",
            "contact number",
            "contact no",
            "mobile no",
            "phone no",
        ],
    ),
    (LeadCol::Email, &["email", "e mail", "email address"]),
    (
        LeadCol::Society,
        &["society", "residential society", "apartment", "locality"],
    ),
    (
        LeadCol::Branch,
        &["branch", "preferred branch", "centre", "center", "location"],
    ),
    (
        LeadCol::Style,
        &["dance style", "style", "interested style", "batch", "class"],
    ),
    (LeadCol::Source, &["source", "lead source", "channel"]),
    (LeadCol::SourceTag, &["tag", "source tag", "tags", "medium"]),
    (LeadCol::Stage, &["stage", "status", "pipeline stage"]),
    (
        LeadCol::ExpectedRevenue,
        &[
            "expected revenue",
            "revenue",
            "expected fee",
            "amount",
            "value",
        ],
    ),
    (LeadCol::Priority, &["priority", "rating", "stars"]),
    (LeadCol::Notes, &["notes", "note", "remarks", "comments"]),
];

fn field_for(title: &str) -> Option<LeadCol> {
    let norm = import::normalize_title(title);
    LEAD_TITLES
        .iter()
        .find(|(_, names)| names.contains(&norm.as_str()))
        .map(|(col, _)| *col)
}

struct Header {
    index: usize,
    columns: HashMap<usize, LeadCol>,
    used: Vec<ColumnUse>,
    ignored: Vec<String>,
}

fn find_header(rows: &[(u32, Vec<Value>)]) -> Option<Header> {
    for (index, (_, cells)) in rows.iter().enumerate().take(HEADER_SEARCH_ROWS) {
        let titles: Vec<String> = cells.iter().map(Value::shown).collect();
        if !titles.iter().any(|t| field_for(t) == Some(LeadCol::Name)) {
            continue;
        }
        let mut columns = HashMap::new();
        let mut seen = HashSet::new();
        let mut used = Vec::new();
        let mut ignored = Vec::new();
        for (col, title) in titles.iter().enumerate() {
            if title.is_empty() {
                continue;
            }
            match field_for(title) {
                Some(f) if seen.insert(f) => {
                    columns.insert(col, f);
                    used.push(ColumnUse {
                        title: title.clone(),
                        used_as: f.label().into(),
                    });
                }
                _ => ignored.push(title.clone()),
            }
        }
        return Some(Header {
            index,
            columns,
            used,
            ignored,
        });
    }
    None
}

/// Read an uploaded `.xlsx` or `.csv` lead list cleanly.
pub fn read_lead_sheet(bytes: &[u8]) -> Result<Sheet> {
    let sheet = import::read_raw_sheet(bytes)?;
    let header = find_header(&sheet.rows).ok_or_else(|| Error::Invalid(NO_NAME_COLUMN.into()))?;
    if sheet.rows.len().saturating_sub(header.index + 1) > MAX_LEAD_ROWS {
        return Err(Error::Invalid(format!(
            "That sheet has more than {MAX_LEAD_ROWS} leads. Split it into smaller files."
        )));
    }
    Ok(sheet)
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LeadImportOptions {
    pub branch_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadImportOutcome {
    Ready,
    AlreadyHere,
    Repeated,
    CannotImport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeadPreviewRow {
    pub row: u32,
    pub name: String,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub source: LeadSource,
    pub status: LeadStatus,
    pub outcome: LeadImportOutcome,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeadPreview {
    pub sheet_name: Option<String>,
    pub columns: Vec<ColumnUse>,
    pub ignored_columns: Vec<String>,
    pub total: usize,
    pub ready: usize,
    pub already_here: usize,
    pub repeated: usize,
    pub cannot_import: usize,
    pub rows: Vec<LeadPreviewRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeadImportResult {
    pub added: usize,
    pub skipped: usize,
}

struct PlannedLead {
    preview: LeadPreviewRow,
    new_lead: Option<NewLead>,
}

fn parse_source(raw: &str) -> LeadSource {
    match import::normalize_title(raw).as_str() {
        "whatsapp" | "wa" => LeadSource::Whatsapp,
        "instagram" | "ig" | "ig student" | "ig dm" => LeadSource::Instagram,
        "meta" | "meta lead ad" | "meta ad" | "facebook" | "fb" => LeadSource::MetaLeadAd,
        "call" | "calling" | "phone" | "cold call" => LeadSource::Call,
        "email" | "mail" => LeadSource::Email,
        "form" | "website" | "web" | "web form" => LeadSource::Form,
        "walk in" | "walkin" | "desk" => LeadSource::WalkIn,
        _ => LeadSource::WalkIn,
    }
}

fn parse_stage(raw: &str) -> LeadStatus {
    match import::normalize_title(raw).as_str() {
        "qualified" | "contacted" => LeadStatus::Qualified,
        "trial booked" | "trial scheduled" => LeadStatus::TrialBooked,
        "trial attended" => LeadStatus::TrialAttended,
        "follow up" | "followup" => LeadStatus::FollowUp,
        "lost" => LeadStatus::Lost,
        _ => LeadStatus::New,
    }
}

fn parse_revenue_paise(cell: &Value) -> Option<i64> {
    match cell {
        Value::Empty => None,
        Value::Number(n) if *n >= 0.0 && *n <= 10_000_000.0 => Some((*n * 100.0).round() as i64),
        Value::Text(s) => {
            let clean: String = s
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            clean
                .parse::<f64>()
                .ok()
                .filter(|n| *n >= 0.0 && *n <= 10_000_000.0)
                .map(|n| (n * 100.0).round() as i64)
        }
        _ => None,
    }
}

fn parse_priority(cell: &Value) -> i16 {
    match cell {
        Value::Number(n) if (1.0..=5.0).contains(n) => n.round() as i16,
        Value::Text(s) => {
            let lower = s.trim().to_ascii_lowercase();
            match lower.as_str() {
                "high" | "hot" | "urgent" => 5,
                "medium" | "warm" => 3,
                "low" | "cold" => 1,
                _ => s
                    .trim()
                    .parse::<i16>()
                    .ok()
                    .filter(|p| (1..=5).contains(p))
                    .unwrap_or(2),
            }
        }
        _ => 2,
    }
}

pub async fn preview(
    tx: &mut TenantTx,
    actor: Actor,
    sheet: &Sheet,
    options: &LeadImportOptions,
) -> Result<LeadPreview> {
    actor.require(Capability::ManageStudents)?;
    let (prev, _) = plan(tx, sheet, options).await?;
    Ok(prev)
}

pub async fn commit(
    tx: &mut TenantTx,
    actor: Actor,
    sheet: &Sheet,
    options: &LeadImportOptions,
) -> Result<LeadImportResult> {
    actor.require(Capability::ManageStudents)?;
    tx.lock_studio("leads_import").await?;
    let (prev, planned) = plan(tx, sheet, options).await?;

    let mut added = 0usize;
    for item in planned
        .into_iter()
        .filter(|p| p.preview.outcome == LeadImportOutcome::Ready)
    {
        let Some(new_lead) = item.new_lead else {
            continue;
        };
        let status = item.preview.status;
        let created = leads::capture(tx, new_lead).await?;
        if status != LeadStatus::New && status != LeadStatus::Converted {
            leads::update_status(tx, actor, created.id, status, None).await?;
        }
        added += 1;
    }

    let skipped = prev.total - added;
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "leads.imported".into(),
            entity: "studio_lead".into(),
            entity_id: None,
            detail: json!({
                "rows": prev.total,
                "added": added,
                "skipped": skipped,
            }),
        },
    )
    .await?;

    Ok(LeadImportResult { added, skipped })
}

async fn plan(
    tx: &mut TenantTx,
    sheet: &Sheet,
    options: &LeadImportOptions,
) -> Result<(LeadPreview, Vec<PlannedLead>)> {
    let header = find_header(&sheet.rows).ok_or_else(|| Error::Invalid(NO_NAME_COLUMN.into()))?;
    let data = &sheet.rows[header.index + 1..];
    if data.len() > MAX_LEAD_ROWS {
        return Err(Error::Invalid(format!(
            "That sheet has more than {MAX_LEAD_ROWS} leads. Split it into smaller files."
        )));
    }

    let branches: Vec<(Uuid, String, bool)> =
        sqlx::query_as("SELECT id, name, active FROM branches")
            .fetch_all(tx.conn())
            .await?;
    let default_branch = match options.branch_id {
        None => None,
        Some(id) => match branches.iter().find(|(b, _, _)| *b == id) {
            Some((id, _, true)) => Some(*id),
            Some((_, name, false)) => {
                return Err(Error::Invalid(format!(
                    "{name} is closed. Choose an open branch."
                )));
            }
            None => return Err(Error::Invalid("Choose one of your branches.".into())),
        },
    };

    let existing: Vec<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT phone, lower(email) FROM studio_leads")
            .fetch_all(tx.conn())
            .await?;
    let mut known_phones: HashSet<String> = HashSet::new();
    let mut known_emails: HashSet<String> = HashSet::new();
    for (p, e) in existing {
        if let Some(p) = p {
            known_phones.insert(p);
        }
        if let Some(e) = e {
            known_emails.insert(e);
        }
    }

    let mut seen_phones: HashSet<String> = HashSet::new();
    let mut seen_emails: HashSet<String> = HashSet::new();
    let mut planned = Vec::with_capacity(data.len());

    for (row_number, cells) in data {
        let get = |col: LeadCol| -> Value {
            header
                .columns
                .iter()
                .find(|(_, c)| **c == col)
                .and_then(|(idx, _)| cells.get(*idx).cloned())
                .unwrap_or(Value::Empty)
        };
        let mut notes = Vec::new();
        let name = get(LeadCol::Name)
            .shown()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let phone = match import::parse_phone(&get(LeadCol::Phone)) {
            None => None,
            Some(Ok(p)) => Some(p),
            Some(Err(raw)) => {
                notes.push(format!("\"{raw}\" isn't a usable phone number."));
                None
            }
        };
        let email = {
            let raw = get(LeadCol::Email).shown();
            if raw.trim().is_empty() {
                None
            } else {
                match validate::optional_email(Some(raw.clone())) {
                    Ok(v) => v,
                    Err(_) => {
                        notes.push(format!("\"{}\" isn't a valid email.", raw.trim()));
                        None
                    }
                }
            }
        };

        let branch_cell = get(LeadCol::Branch).shown();
        let mut branch_id = default_branch;
        if !branch_cell.trim().is_empty() {
            let wanted = branch_cell.trim().to_lowercase();
            if let Some((bid, _, true)) = branches
                .iter()
                .find(|(_, n, _)| n.trim().to_lowercase() == wanted)
            {
                branch_id = Some(*bid);
            } else {
                notes.push(format!(
                    "No open branch called \"{branch_cell}\"; left unassigned."
                ));
            }
        }

        let source_raw = get(LeadCol::Source).shown();
        let source = parse_source(&source_raw);
        let stage_raw = get(LeadCol::Stage).shown();
        let status = parse_stage(&stage_raw);

        let mut outcome = LeadImportOutcome::Ready;
        if name.is_empty() || name.chars().count() > 120 {
            outcome = LeadImportOutcome::CannotImport;
            notes.insert(0, "Row needs a valid name (1-120 chars).".into());
        } else if phone.is_none() && email.is_none() {
            outcome = LeadImportOutcome::CannotImport;
            notes.insert(0, "Row needs a phone number or email address.".into());
        } else if phone.as_ref().is_some_and(|p| seen_phones.contains(p))
            || email.as_ref().is_some_and(|e| seen_emails.contains(e))
        {
            outcome = LeadImportOutcome::Repeated;
            notes.insert(0, "Duplicate phone or email earlier in this file.".into());
        } else if phone.as_ref().is_some_and(|p| known_phones.contains(p))
            || email.as_ref().is_some_and(|e| known_emails.contains(e))
        {
            outcome = LeadImportOutcome::AlreadyHere;
            notes.insert(0, "Already exists in leads.".into());
        }

        if outcome == LeadImportOutcome::Ready {
            if let Some(ref p) = phone {
                seen_phones.insert(p.clone());
            }
            if let Some(ref e) = email {
                seen_emails.insert(e.clone());
            }
        }

        let opp = validate::optional(
            Some(get(LeadCol::OpportunityName).shown()),
            120,
            "Opportunity",
        )
        .ok()
        .flatten();
        let society = validate::optional(Some(get(LeadCol::Society).shown()), 120, "Society")
            .ok()
            .flatten();
        let style = validate::optional(Some(get(LeadCol::Style).shown()), 80, "Style")
            .ok()
            .flatten();
        let tag = validate::optional(Some(get(LeadCol::SourceTag).shown()), 80, "Source tag")
            .ok()
            .flatten()
            .or_else(|| {
                (!source_raw.trim().is_empty() && source == LeadSource::WalkIn)
                    .then(|| source_raw.trim().chars().take(80).collect())
            });
        let lead_notes = validate::optional(Some(get(LeadCol::Notes).shown()), 500, "Notes")
            .ok()
            .flatten();
        let expected_revenue_paise = parse_revenue_paise(&get(LeadCol::ExpectedRevenue));
        let priority = parse_priority(&get(LeadCol::Priority));

        let new_lead = (outcome == LeadImportOutcome::Ready).then(|| NewLead {
            name: name.clone(),
            phone: phone.clone(),
            email: email.clone(),
            opportunity_name: opp,
            expected_revenue_paise,
            priority: Some(priority),
            society,
            source,
            source_tag: tag,
            interested_style: style,
            notes: lead_notes,
            branch_id,
            external_lead_id: None,
            ig_user_id: None,
        });

        planned.push(PlannedLead {
            preview: LeadPreviewRow {
                row: *row_number,
                name,
                phone,
                email,
                source,
                status,
                outcome,
                notes,
            },
            new_lead,
        });
    }

    let count = |o: LeadImportOutcome| planned.iter().filter(|p| p.preview.outcome == o).count();
    let preview = LeadPreview {
        sheet_name: sheet.name.clone(),
        columns: header.used,
        ignored_columns: header.ignored,
        total: planned.len(),
        ready: count(LeadImportOutcome::Ready),
        already_here: count(LeadImportOutcome::AlreadyHere),
        repeated: count(LeadImportOutcome::Repeated),
        cannot_import: count(LeadImportOutcome::CannotImport),
        rows: planned.iter().map(|p| p.preview.clone()).collect(),
    };
    Ok((preview, planned))
}

fn template_table() -> ExportTable {
    ExportTable {
        sheet_name: "Leads",
        headers: vec![
            "Name",
            "Opportunity Name",
            "Phone",
            "Email",
            "Residential Society",
            "Branch",
            "Dance Style",
            "Source",
            "Source Tag",
            "Stage",
            "Expected Revenue",
            "Priority",
            "Notes",
        ],
        rows: vec![vec![
            "Priya Sharma".into(),
            "Kathak Evening Batch Enquiry".into(),
            "9876543210".into(),
            "priya@example.com".into(),
            "Supertech Livingston".into(),
            "Main Branch".into(),
            "Kathak".into(),
            "Instagram".into(),
            "IG-student".into(),
            "New Enquiry".into(),
            "3000".into(),
            "4".into(),
            "Interested in Tuesday/Thursday evening slots".into(),
        ]],
    }
}

pub fn template_csv() -> Result<String> {
    template_table().to_csv()
}

pub fn template_xlsx() -> Result<Vec<u8>> {
    template_table().to_xlsx()
}
