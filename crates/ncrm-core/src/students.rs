//! Students and their contacts.
//!
//! A contact is someone with a phone number we message: an adult student
//! themselves (`relation = self`) or a parent or guardian. Contacts are
//! unique per phone within a studio, so adding a second child with the same
//! parent number links both children to one contact.
//!
//! Every change is written to the audit log in the same transaction.

use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Date, Month, OffsetDateTime};
use uuid::Uuid;

use crate::access::{Actor, Capability};
use crate::audit::{self, NewAuditEntry};
use crate::db::TenantTx;
use crate::{phone, validate, Error, Result};

/// Most contacts one student can have.
pub const MAX_CONTACTS: usize = 4;
/// Most students one list page returns.
pub const MAX_PAGE: i64 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "student_status", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum StudentStatus {
    Active,
    /// On a break; keeps their place but isn't expected in class.
    Paused,
    /// Stopped coming. Kept for history; never deleted by the app.
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[sqlx(type_name = "contact_relation", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// The student is an adult and is their own contact.
    #[sqlx(rename = "self")]
    #[serde(rename = "self")]
    Myself,
    Mother,
    Father,
    Guardian,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct Student {
    pub id: Uuid,
    pub org_id: Uuid,
    pub branch_id: Option<Uuid>,
    pub name: String,
    pub email: Option<String>,
    pub society: Option<String>,
    pub date_of_birth: Option<Date>,
    pub status: StudentStatus,
    pub notes: Option<String>,
    /// When they joined the studio. Staff can backdate it.
    pub joined_on: Date,
    /// The studio's date when this record was entered. `joined_on` earlier
    /// than this means the join date was backdated.
    pub entered_on: Date,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub version: i32,
    pub parental_consent_status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub erased_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ParentalConsent {
    pub id: Uuid,
    pub student_id: Uuid,
    pub guardian_contact_id: Option<Uuid>,
    pub method: String,
    pub status: String,
    pub proof_note: Option<String>,
    pub recorded_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConsentRequest {
    #[serde(default)]
    pub guardian_contact_id: Option<Uuid>,
    pub method: String,
    pub status: String,
    #[serde(default)]
    pub proof_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ErasureJob {
    pub id: Uuid,
    pub student_id: Uuid,
    pub requested_by: Uuid,
    pub reason: String,
    pub status: String,
    pub contacts_removed: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub executed_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewErasure {
    pub student_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct StudentProgress {
    pub id: Uuid,
    pub student_id: Uuid,
    pub batch_id: Option<Uuid>,
    pub batch_name: Option<String>,
    pub recorded_by: Uuid,
    pub recorded_by_name: String,
    pub skill: String,
    pub level: String,
    pub notes: Option<String>,
    pub recorded_on: Date,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewProgress {
    #[serde(default)]
    pub batch_id: Option<Uuid>,
    pub skill: String,
    pub level: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub recorded_on: Option<Date>,
}

/// A contact as linked to one student.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ContactLink {
    pub contact_id: Uuid,
    pub name: String,
    pub phone: String,
    pub relation: Relation,
    pub is_primary: bool,
    /// How many students this contact is linked to (siblings).
    pub student_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StudentDetail {
    #[serde(flatten)]
    pub student: Student,
    pub contacts: Vec<ContactLink>,
}

/// One row of the students list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct ContactSummary {
    pub id: Uuid,
    pub name: String,
    pub phone: String,
    pub student_count: i64,
    pub student_names: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RenameContact {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MergeContacts {
    pub source_contact_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct StudentListItem {
    pub id: Uuid,
    pub name: String,
    pub status: StudentStatus,
    pub branch_id: Option<Uuid>,
    pub branch_name: Option<String>,
    pub joined_on: Date,
    pub primary_contact_name: Option<String>,
    pub primary_contact_phone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewContact {
    pub name: String,
    /// As typed; normalized before saving.
    pub phone: String,
    pub relation: Relation,
    #[serde(default)]
    pub is_primary: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct NewStudent {
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub society: Option<String>,
    pub date_of_birth: Option<Date>,
    pub branch_id: Option<Uuid>,
    pub notes: Option<String>,
    /// `None` means today. An earlier date backdates the join.
    #[serde(default)]
    pub joined_on: Option<Date>,
    #[serde(default)]
    pub contacts: Vec<NewContact>,
}

/// The full editable profile, sent whole (PUT).
#[derive(Debug, Clone, Deserialize)]
pub struct StudentEdit {
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub society: Option<String>,
    pub date_of_birth: Option<Date>,
    pub branch_id: Option<Uuid>,
    pub status: StudentStatus,
    pub notes: Option<String>,
    pub joined_on: Date,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListQuery {
    /// Part of a name, or at least 4 digits of a contact's phone.
    pub q: Option<String>,
    pub status: Option<StudentStatus>,
    pub branch_id: Option<Uuid>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

const STUDENT_COLUMNS: &str =
    "id, org_id, branch_id, name, email, society, date_of_birth, status, notes, joined_on,
     studio_date(org_id, created_at) AS entered_on, created_at, updated_at,
     version, parental_consent_status, erased_at";

/// Add a student with their contacts.
pub async fn create(tx: &mut TenantTx, actor: Actor, new: NewStudent) -> Result<StudentDetail> {
    let id = create_via(tx, actor, new, "form").await?;
    get(tx, id).await
}

/// Create a student and return its id. `via` ("form", "import") is
/// recorded in the audit log.
pub(crate) async fn create_via(
    tx: &mut TenantTx,
    actor: Actor,
    new: NewStudent,
    via: &str,
) -> Result<Uuid> {
    actor.require(Capability::ManageStudents)?;
    let name = clean_name(&new.name)?;
    let email = validate::optional_email(new.email)?;
    let society = validate::optional(new.society, 120, "Society")?;
    let today = tx.studio_today().await?;
    check_dates(
        new.date_of_birth,
        joined_on_val(&new.joined_on, today),
        today,
    )?;
    let joined_on = new.joined_on.unwrap_or(today);
    let notes = clean_notes(new.notes)?;
    let contacts = clean_contacts(new.contacts)?;
    let consent_status = if is_minor(new.date_of_birth, today) {
        "pending"
    } else {
        "not_required"
    };

    let org_id = tx.org_id();
    crate::billing::enforce_student_quota(tx, 1).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO students
            (org_id, branch_id, name, email, society, date_of_birth, notes, joined_on, parental_consent_status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING id",
    )
    .bind(org_id)
    .bind(new.branch_id)
    .bind(&name)
    .bind(&email)
    .bind(&society)
    .bind(new.date_of_birth)
    .bind(notes)
    .bind(joined_on)
    .bind(consent_status)
    .fetch_one(tx.conn())
    .await?;

    for c in &contacts {
        link_contact(tx, id, c).await?;
    }

    let mut detail = json!({ "contacts": contacts.len(), "via": via });
    if joined_on < today {
        detail["backdated"] = json!(true);
    }
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.created".into(),
            entity: "student".into(),
            entity_id: Some(id),
            detail,
        },
    )
    .await?;
    Ok(id)
}

/// One student with their contacts.
pub async fn get(tx: &mut TenantTx, id: Uuid) -> Result<StudentDetail> {
    let student = sqlx::query_as::<_, Student>(sqlx::AssertSqlSafe(format!(
        "SELECT {STUDENT_COLUMNS} FROM students WHERE id = $1"
    )))
    .bind(id)
    .fetch_one(tx.conn())
    .await?;

    let contacts = sqlx::query_as::<_, ContactLink>(
        "SELECT c.id AS contact_id, c.name, c.phone, sc.relation, sc.is_primary,
                (SELECT count(*) FROM student_contacts x
                  WHERE x.org_id = c.org_id AND x.contact_id = c.id) AS student_count
           FROM student_contacts sc
           JOIN contacts c ON c.org_id = sc.org_id AND c.id = sc.contact_id
          WHERE sc.student_id = $1
          ORDER BY sc.is_primary DESC, sc.created_at, c.id",
    )
    .bind(id)
    .fetch_all(tx.conn())
    .await?;

    Ok(StudentDetail { student, contacts })
}

/// Search and page through students.
pub async fn list(tx: &mut TenantTx, query: ListQuery) -> Result<Page<StudentListItem>> {
    let limit = query.limit.unwrap_or(50).clamp(1, MAX_PAGE);
    let offset = query.offset.unwrap_or(0).clamp(0, 100_000);

    let q = query.q.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if q.is_some_and(|s| s.chars().count() > 80) {
        return Err(Error::Invalid("Search for at most 80 characters.".into()));
    }
    // Wildcards typed by the person are matched literally.
    let name_pattern = q.map(|s| escape_like(&s.to_lowercase()));
    let digits: Option<String> = q
        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter(|d| d.len() >= 4);

    const FILTER: &str = "
        ($1::text IS NULL
          OR lower(s.name) LIKE '%' || $1 || '%' ESCAPE '\\'
          OR ($2::text IS NOT NULL AND EXISTS (
                SELECT 1 FROM student_contacts x
                  JOIN contacts c ON c.org_id = x.org_id AND c.id = x.contact_id
                 WHERE x.org_id = s.org_id AND x.student_id = s.id
                   AND c.phone LIKE '%' || $2 || '%')))
        AND ($3::student_status IS NULL OR s.status = $3)
        AND ($4::uuid IS NULL OR s.branch_id = $4)";

    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM students s WHERE {FILTER}"
    )))
    .bind(&name_pattern)
    .bind(&digits)
    .bind(query.status)
    .bind(query.branch_id)
    .fetch_one(tx.conn())
    .await?;

    let items = sqlx::query_as::<_, StudentListItem>(sqlx::AssertSqlSafe(format!(
        "SELECT s.id, s.name, s.status, s.branch_id, b.name AS branch_name, s.joined_on,
                pc.name AS primary_contact_name, pc.phone AS primary_contact_phone
           FROM students s
           LEFT JOIN branches b ON b.org_id = s.org_id AND b.id = s.branch_id
           LEFT JOIN student_contacts sc
                  ON sc.org_id = s.org_id AND sc.student_id = s.id AND sc.is_primary
           LEFT JOIN contacts pc ON pc.org_id = sc.org_id AND pc.id = sc.contact_id
          WHERE {FILTER}
          ORDER BY lower(s.name), s.id
          LIMIT $5 OFFSET $6"
    )))
    .bind(&name_pattern)
    .bind(&digits)
    .bind(query.status)
    .bind(query.branch_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(tx.conn())
    .await?;

    Ok(Page {
        items,
        total,
        limit,
        offset,
    })
}

/// Replace a student's profile.
pub async fn update(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    edit: StudentEdit,
) -> Result<StudentDetail> {
    update_with_version(tx, actor, id, edit, None).await
}

/// Replace a student's profile with optional optimistic locking `expected_version`.
pub async fn update_with_version(
    tx: &mut TenantTx,
    actor: Actor,
    id: Uuid,
    edit: StudentEdit,
    expected_version: Option<i32>,
) -> Result<StudentDetail> {
    actor.require(Capability::ManageStudents)?;
    let name = clean_name(&edit.name)?;
    let email = validate::optional_email(edit.email)?;
    let society = validate::optional(edit.society, 120, "Society")?;
    let today = tx.studio_today().await?;
    check_dates(edit.date_of_birth, edit.joined_on, today)?;
    let notes = clean_notes(edit.notes)?;

    let before = sqlx::query_as::<_, Student>(sqlx::AssertSqlSafe(format!(
        "SELECT {STUDENT_COLUMNS} FROM students WHERE id = $1 FOR UPDATE"
    )))
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    if before.erased_at.is_some() {
        return Err(Error::Invalid(
            "This person's record was erased and cannot be edited.".into(),
        ));
    }
    if expected_version.is_some_and(|v| v != before.version) {
        return Err(Error::Conflict(
            "Someone else edited this student just now. Reload and try again.".into(),
        ));
    }
    if before.status != StudentStatus::Active && edit.status == StudentStatus::Active {
        crate::billing::enforce_student_quota(tx, 1).await?;
    }

    let consent_status = if is_minor(edit.date_of_birth, today) {
        if before.parental_consent_status == "not_required" {
            "pending".to_string()
        } else {
            before.parental_consent_status.clone()
        }
    } else if before.parental_consent_status == "pending" {
        "not_required".to_string()
    } else {
        before.parental_consent_status.clone()
    };

    let done = sqlx::query(
        "UPDATE students
            SET name = $2, date_of_birth = $3, branch_id = $4, status = $5, notes = $6,
                joined_on = $7, updated_at = now(), version = version + 1,
                parental_consent_status = $9,
                -- The day they left: set once when the status becomes
                -- 'left', kept through later edits, cleared if they return.
                left_on = CASE WHEN $5 = 'left'::student_status
                               THEN greatest(coalesce(left_on, $8), $7) END,
                email = $11,
                society = $12
          WHERE id = $1 AND ($10::integer IS NULL OR version = $10)",
    )
    .bind(id)
    .bind(&name)
    .bind(edit.date_of_birth)
    .bind(edit.branch_id)
    .bind(edit.status)
    .bind(&notes)
    .bind(edit.joined_on)
    .bind(today)
    .bind(&consent_status)
    .bind(expected_version)
    .bind(&email)
    .bind(&society)
    .execute(tx.conn())
    .await?;
    if done.rows_affected() == 0 {
        return Err(Error::Conflict(
            "Someone else edited this student just now. Reload and try again.".into(),
        ));
    }

    // Someone who leaves the studio leaves their classes too. (On a break,
    // they keep their place.)
    let mut classes_left = 0;
    if edit.status == StudentStatus::Left && before.status != StudentStatus::Left {
        classes_left = crate::enrollments::end_all_for_student(tx, id).await?;
    }

    let mut changed = Vec::new();
    let mut detail = serde_json::Map::new();
    if before.name != name {
        changed.push("name");
    }
    if before.email != email {
        changed.push("email");
    }
    if before.society != society {
        changed.push("society");
    }
    if before.date_of_birth != edit.date_of_birth {
        changed.push("date_of_birth");
    }
    if before.branch_id != edit.branch_id {
        changed.push("branch");
    }
    if before.status != edit.status {
        changed.push("status");
        detail.insert(
            "status".into(),
            json!({ "from": before.status, "to": edit.status }),
        );
    }
    if before.notes != notes {
        changed.push("notes");
    }
    if before.joined_on != edit.joined_on {
        changed.push("joined_on");
    }
    if classes_left > 0 {
        detail.insert("classes_left".into(), json!(classes_left));
    }
    detail.insert("changed".into(), json!(changed));
    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.updated".into(),
            entity: "student".into(),
            entity_id: Some(id),
            detail: serde_json::Value::Object(detail),
        },
    )
    .await?;
    get(tx, id).await
}

/// Link a contact to a student. An existing contact with the same number is
/// reused (and keeps its name), which is how siblings share a parent.
pub async fn add_contact(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    contact: NewContact,
) -> Result<StudentDetail> {
    actor.require(Capability::ManageStudents)?;
    let mut cleaned = clean_contacts(vec![contact])?;
    let mut contact = cleaned.remove(0);

    let existing = get(tx, student_id).await?;
    if existing.contacts.len() >= MAX_CONTACTS {
        return Err(Error::Invalid(format!(
            "A student can have at most {MAX_CONTACTS} contacts."
        )));
    }
    if existing.contacts.iter().any(|c| c.phone == contact.phone) {
        return Err(Error::Conflict(
            "That number is already a contact for this student.".into(),
        ));
    }
    if existing.contacts.is_empty() {
        contact.is_primary = true;
    }
    if contact.is_primary {
        sqlx::query("UPDATE student_contacts SET is_primary = false WHERE student_id = $1")
            .bind(student_id)
            .execute(tx.conn())
            .await?;
    }
    link_contact(tx, student_id, &contact).await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.contact_added".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({ "relation": contact.relation, "primary": contact.is_primary }),
        },
    )
    .await?;
    get(tx, student_id).await
}

/// Unlink a contact from a student. If it was the primary contact, the
/// longest-linked remaining contact becomes primary.
pub async fn remove_contact(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    contact_id: Uuid,
) -> Result<StudentDetail> {
    actor.require(Capability::ManageStudents)?;
    let removed: Option<bool> = sqlx::query_scalar(
        "DELETE FROM student_contacts WHERE student_id = $1 AND contact_id = $2
         RETURNING is_primary",
    )
    .bind(student_id)
    .bind(contact_id)
    .fetch_optional(tx.conn())
    .await?;
    let was_primary = removed.ok_or(Error::NotFound)?;

    if was_primary {
        sqlx::query(
            "UPDATE student_contacts SET is_primary = true
              WHERE (student_id, contact_id) = (
                    SELECT student_id, contact_id FROM student_contacts
                     WHERE student_id = $1 ORDER BY created_at, contact_id LIMIT 1)",
        )
        .bind(student_id)
        .execute(tx.conn())
        .await?;
    }

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.contact_removed".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({ "contact_id": contact_id }),
        },
    )
    .await?;
    get(tx, student_id).await
}

/// Count of students by status, for the home screen.
pub async fn count_active(tx: &mut TenantTx) -> Result<i64> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM students WHERE status = 'active'")
        .fetch_one(tx.conn())
        .await?;
    Ok(n)
}

async fn get_contact(tx: &mut TenantTx, id: Uuid) -> Result<ContactSummary> {
    sqlx::query_as::<_, ContactSummary>(
        "SELECT c.id, c.name, c.phone,
                count(sc.student_id)::bigint AS student_count,
                coalesce(array_agg(s.name ORDER BY s.name) FILTER (WHERE s.id IS NOT NULL), '{}'::text[]) AS student_names
           FROM contacts c
           LEFT JOIN student_contacts sc ON sc.org_id = c.org_id AND sc.contact_id = c.id
           LEFT JOIN students s ON s.org_id = sc.org_id AND s.id = sc.student_id
          WHERE c.id = $1
          GROUP BY c.id",
    )
    .bind(id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)
}

/// Search contacts in this studio by name or 4+ phone digits.
pub async fn list_contacts(
    tx: &mut TenantTx,
    actor: Actor,
    q: Option<&str>,
) -> Result<Vec<ContactSummary>> {
    actor.require(Capability::ManageStudents)?;
    let q = q.map(str::trim).filter(|s| !s.is_empty());
    if q.is_some_and(|s| s.chars().count() > 80) {
        return Err(Error::Invalid("Search for at most 80 characters.".into()));
    }
    let name_pattern = q.map(|s| escape_like(&s.to_lowercase()));
    let digits: Option<String> = q
        .map(|s| s.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter(|d| d.len() >= 4);

    let rows = sqlx::query_as::<_, ContactSummary>(
        "SELECT c.id, c.name, c.phone,
                count(sc.student_id)::bigint AS student_count,
                coalesce(array_agg(s.name ORDER BY s.name) FILTER (WHERE s.id IS NOT NULL), '{}'::text[]) AS student_names
           FROM contacts c
           LEFT JOIN student_contacts sc ON sc.org_id = c.org_id AND sc.contact_id = c.id
           LEFT JOIN students s ON s.org_id = sc.org_id AND s.id = sc.student_id
          WHERE ($1::text IS NULL
                 OR lower(c.name) LIKE '%' || $1 || '%' ESCAPE '\\'
                 OR ($2::text IS NOT NULL AND c.phone LIKE '%' || $2 || '%'))
          GROUP BY c.id
          ORDER BY lower(c.name), c.id
          LIMIT 100",
    )
    .bind(&name_pattern)
    .bind(&digits)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

/// Rename a contact across all students linked to it.
pub async fn rename_contact(
    tx: &mut TenantTx,
    actor: Actor,
    contact_id: Uuid,
    name: &str,
) -> Result<ContactSummary> {
    actor.require(Capability::ManageStudents)?;
    let name = clean_name(name)?;
    let updated: Option<Uuid> =
        sqlx::query_scalar("UPDATE contacts SET name = $2 WHERE id = $1 RETURNING id")
            .bind(contact_id)
            .bind(&name)
            .fetch_optional(tx.conn())
            .await?;
    if updated.is_none() {
        return Err(Error::NotFound);
    }

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "contact.renamed".into(),
            entity: "contact".into(),
            entity_id: Some(contact_id),
            detail: json!({ "changed": ["name"] }),
        },
    )
    .await?;
    get_contact(tx, contact_id).await
}

/// Merge `source_id` into `keep_id`, moving every student link without
/// duplicating `(student_id, contact_id)` or violating primary uniqueness,
/// then delete the now-unlinked `source_id`.
pub async fn merge_contacts(
    tx: &mut TenantTx,
    actor: Actor,
    keep_id: Uuid,
    source_id: Uuid,
) -> Result<ContactSummary> {
    actor.require(Capability::ManageStudents)?;
    if keep_id == source_id {
        return Err(Error::Invalid("Choose two different contacts.".into()));
    }
    let (first, second) = if keep_id < source_id {
        (keep_id, source_id)
    } else {
        (source_id, keep_id)
    };
    let locked: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM contacts WHERE id IN ($1, $2) ORDER BY id FOR UPDATE")
            .bind(first)
            .bind(second)
            .fetch_all(tx.conn())
            .await?;
    if locked.len() != 2 {
        return Err(Error::NotFound);
    }

    let source_links: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT student_id, is_primary FROM student_contacts
          WHERE contact_id = $1 ORDER BY created_at, student_id",
    )
    .bind(source_id)
    .fetch_all(tx.conn())
    .await?;

    let mut moved = 0usize;
    for (student_id, src_primary) in source_links {
        let keep_primary: Option<bool> = sqlx::query_scalar(
            "SELECT is_primary FROM student_contacts WHERE student_id = $1 AND contact_id = $2",
        )
        .bind(student_id)
        .bind(keep_id)
        .fetch_optional(tx.conn())
        .await?;
        match keep_primary {
            Some(already_primary) => {
                sqlx::query(
                    "DELETE FROM student_contacts WHERE student_id = $1 AND contact_id = $2",
                )
                .bind(student_id)
                .bind(source_id)
                .execute(tx.conn())
                .await?;
                if src_primary && !already_primary {
                    sqlx::query(
                        "UPDATE student_contacts SET is_primary = true
                          WHERE student_id = $1 AND contact_id = $2",
                    )
                    .bind(student_id)
                    .bind(keep_id)
                    .execute(tx.conn())
                    .await?;
                }
            }
            None => {
                sqlx::query(
                    "UPDATE student_contacts SET contact_id = $3
                      WHERE student_id = $1 AND contact_id = $2",
                )
                .bind(student_id)
                .bind(source_id)
                .bind(keep_id)
                .execute(tx.conn())
                .await?;
                moved += 1;
            }
        }
    }

    sqlx::query("DELETE FROM contacts WHERE id = $1")
        .bind(source_id)
        .execute(tx.conn())
        .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "contact.merged".into(),
            entity: "contact".into(),
            entity_id: Some(keep_id),
            detail: json!({ "merged_contact_id": source_id, "students_moved": moved }),
        },
    )
    .await?;
    get_contact(tx, keep_id).await
}

async fn link_contact(tx: &mut TenantTx, student_id: Uuid, c: &NewContact) -> Result<()> {
    let org_id = tx.org_id();
    // Reuse the contact if this number already exists in the studio. The
    // no-op update makes RETURNING give back the existing row.
    let contact_id: Uuid = sqlx::query_scalar(
        "INSERT INTO contacts (org_id, name, phone) VALUES ($1, $2, $3)
         ON CONFLICT (org_id, phone) DO UPDATE SET phone = EXCLUDED.phone
         RETURNING id",
    )
    .bind(org_id)
    .bind(c.name.trim())
    .bind(&c.phone)
    .fetch_one(tx.conn())
    .await?;

    sqlx::query(
        "INSERT INTO student_contacts (org_id, student_id, contact_id, relation, is_primary)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(org_id)
    .bind(student_id)
    .bind(contact_id)
    .bind(c.relation)
    .bind(c.is_primary)
    .execute(tx.conn())
    .await?;
    Ok(())
}

fn is_minor(dob: Option<Date>, today: Date) -> bool {
    let Some(d) = dob else { return false };
    let y = d.year() + 18;
    let bd = if d.month() == Month::February && d.day() == 29 && !time::util::is_leap_year(y) {
        Date::from_calendar_date(y, Month::March, 1)
    } else {
        Date::from_calendar_date(y, d.month(), d.day())
    };
    bd.is_ok_and(|b| today < b)
}

/// History of DPDP Rule 10 verifiable guardian consent records for one student.
pub async fn list_consents(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
) -> Result<Vec<ParentalConsent>> {
    actor.require(Capability::ManageStudents)?;
    let _ = get(tx, student_id).await?;
    let rows = sqlx::query_as::<_, ParentalConsent>(
        "SELECT id, student_id, guardian_contact_id, method, status, proof_note, recorded_by, created_at
           FROM parental_consents
          WHERE student_id = $1
          ORDER BY created_at DESC, id DESC",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

/// Record verifiable parental consent (DPDP Rules 2025, Rule 10) for a student.
pub async fn record_consent(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    req: ConsentRequest,
) -> Result<StudentDetail> {
    actor.require(Capability::ManageStudents)?;
    if !matches!(
        req.method.as_str(),
        "whatsapp_otp" | "signed_form" | "verified_guardian"
    ) {
        return Err(Error::Invalid(
            "Choose whatsapp_otp, signed_form, or verified_guardian.".into(),
        ));
    }
    if !matches!(req.status.as_str(), "pending" | "verified" | "withdrawn") {
        return Err(Error::Invalid(
            "Choose pending, verified, or withdrawn.".into(),
        ));
    }
    let proof_note = validate::optional(req.proof_note, 200, "Proof note")?;

    let student = sqlx::query_as::<_, Student>(sqlx::AssertSqlSafe(format!(
        "SELECT {STUDENT_COLUMNS} FROM students WHERE id = $1 FOR UPDATE"
    )))
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;
    if student.erased_at.is_some() {
        return Err(Error::Invalid(
            "This person's record was erased and cannot record consent.".into(),
        ));
    }

    if let Some(cid) = req.guardian_contact_id {
        let linked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM student_contacts WHERE student_id = $1 AND contact_id = $2)",
        )
        .bind(student_id)
        .bind(cid)
        .fetch_one(tx.conn())
        .await?;
        if !linked {
            return Err(Error::Invalid(
                "Choose a parent or guardian linked to this student.".into(),
            ));
        }
    }

    let consent_id: Uuid = sqlx::query_scalar(
        "INSERT INTO parental_consents
            (org_id, student_id, guardian_contact_id, method, status, proof_note, recorded_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(req.guardian_contact_id)
    .bind(&req.method)
    .bind(&req.status)
    .bind(&proof_note)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;

    sqlx::query(
        "UPDATE students
            SET parental_consent_status = $2,
                parental_consent_at = CASE WHEN $2 = 'verified' THEN now() ELSE parental_consent_at END,
                parental_consent_contact_id = coalesce($3, parental_consent_contact_id),
                version = version + 1,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(student_id)
    .bind(&req.status)
    .bind(req.guardian_contact_id)
    .execute(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.consent_updated".into(),
            entity: "student".into(),
            entity_id: Some(student_id),
            detail: json!({
                "consent_id": consent_id,
                "method": req.method,
                "status": req.status,
            }),
        },
    )
    .await?;

    get(tx, student_id).await
}

/// Owner-only audited erasure job: anonymizes personal data while keeping
/// append-only receipt/ledger numbers and shared sibling contacts intact.
pub async fn erase_person(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    reason: &str,
) -> Result<ErasureJob> {
    actor.require(Capability::ManageBilling)?;
    let reason = validate::required(reason, 200, "Reason")?;
    let today = tx.studio_today().await?;

    let student = sqlx::query_as::<_, Student>(sqlx::AssertSqlSafe(format!(
        "SELECT {STUDENT_COLUMNS} FROM students WHERE id = $1 FOR UPDATE"
    )))
    .bind(student_id)
    .fetch_optional(tx.conn())
    .await?
    .ok_or(Error::NotFound)?;

    if student.erased_at.is_some() {
        return Err(Error::Conflict(
            "This person's personal data was already erased.".into(),
        ));
    }

    let linked_contacts: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT c.id, c.phone
           FROM student_contacts sc
           JOIN contacts c ON c.org_id = sc.org_id AND c.id = sc.contact_id
          WHERE sc.student_id = $1
          ORDER BY c.id FOR UPDATE OF c",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;

    sqlx::query(
        "UPDATE enrollments SET ended_on = greatest($2, starts_on)
          WHERE student_id = $1 AND ended_on IS NULL",
    )
    .bind(student_id)
    .bind(today)
    .execute(tx.conn())
    .await?;

    sqlx::query("DELETE FROM session_bookings WHERE student_id = $1")
        .bind(student_id)
        .execute(tx.conn())
        .await?;
    sqlx::query("DELETE FROM student_breaks WHERE student_id = $1")
        .bind(student_id)
        .execute(tx.conn())
        .await?;

    sqlx::query("UPDATE parental_consents SET guardian_contact_id = NULL WHERE student_id = $1")
        .bind(student_id)
        .execute(tx.conn())
        .await?;

    let anon_name = format!("Erased person #{}", &student_id.simple().to_string()[..8]);
    sqlx::query(
        "UPDATE students
            SET name = $2,
                email = NULL,
                society = NULL,
                date_of_birth = NULL,
                notes = NULL,
                status = 'left',
                parental_consent_contact_id = NULL,
                parental_consent_at = NULL,
                parental_consent_status = 'withdrawn',
                erased_at = now(),
                left_on = coalesce(left_on, $3),
                version = version + 1,
                updated_at = now()
          WHERE id = $1",
    )
    .bind(student_id)
    .bind(&anon_name)
    .bind(today)
    .execute(tx.conn())
    .await?;

    sqlx::query("DELETE FROM student_contacts WHERE student_id = $1")
        .bind(student_id)
        .execute(tx.conn())
        .await?;

    let mut contacts_removed: i32 = 0;
    for (contact_id, phone) in linked_contacts {
        let other_students: i64 =
            sqlx::query_scalar("SELECT count(*) FROM student_contacts WHERE contact_id = $1")
                .bind(contact_id)
                .fetch_one(tx.conn())
                .await?;
        let other_guardian_refs: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM parental_consents WHERE guardian_contact_id = $1)",
        )
        .bind(contact_id)
        .fetch_one(tx.conn())
        .await?;
        if other_students == 0 && !other_guardian_refs {
            sqlx::query(
                "UPDATE fee_reminder_logs
                    SET message_id = NULL
                  WHERE message_id IN (
                        SELECT m.id FROM messages m
                        JOIN conversations c ON c.org_id = m.org_id AND c.id = m.conversation_id
                        WHERE c.phone = $1)",
            )
            .bind(&phone)
            .execute(tx.conn())
            .await?;
            sqlx::query(
                "UPDATE wallet_entries
                    SET message_id = NULL
                  WHERE message_id IN (
                        SELECT m.id FROM messages m
                        JOIN conversations c ON c.org_id = m.org_id AND c.id = m.conversation_id
                        WHERE c.phone = $1)",
            )
            .bind(&phone)
            .execute(tx.conn())
            .await?;
            sqlx::query("DELETE FROM conversations WHERE phone = $1")
                .bind(&phone)
                .execute(tx.conn())
                .await?;
            sqlx::query("DELETE FROM contacts WHERE id = $1")
                .bind(contact_id)
                .execute(tx.conn())
                .await?;
            contacts_removed += 1;
        }
    }

    let job = sqlx::query_as::<_, ErasureJob>(
        "INSERT INTO erasure_jobs (org_id, student_id, requested_by, reason, contacts_removed)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id, student_id, requested_by, reason, status, contacts_removed, executed_at",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(actor.staff_id)
    .bind(&reason)
    .bind(contacts_removed)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.erased".into(),
            entity: "erasure_job".into(),
            entity_id: Some(job.id),
            detail: json!({
                "student_id": student_id,
                "reason": reason,
                "contacts_removed": contacts_removed,
            }),
        },
    )
    .await?;

    Ok(job)
}

/// Owner-only list of completed person erasure jobs.
pub async fn list_erasure_jobs(tx: &mut TenantTx, actor: Actor) -> Result<Vec<ErasureJob>> {
    actor.require(Capability::ManageBilling)?;
    let rows = sqlx::query_as::<_, ErasureJob>(
        "SELECT id, student_id, requested_by, reason, status, contacts_removed, executed_at
           FROM erasure_jobs
          ORDER BY executed_at DESC, id DESC
          LIMIT 100",
    )
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

async fn ensure_progress_access(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    batch_id: Option<Uuid>,
) -> Result<()> {
    actor.require(Capability::ViewStudio)?;
    if actor.role.can(Capability::ManageStudents) {
        return Ok(());
    }
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(
             SELECT 1 FROM enrollments e
             JOIN batches b ON b.org_id = e.org_id AND b.id = e.batch_id
             WHERE e.student_id = $1
               AND ($2::uuid IS NULL OR e.batch_id = $2)
               AND b.instructor_id = $3
         ) OR EXISTS(
             SELECT 1 FROM attendance a
             JOIN sessions s ON s.org_id = a.org_id AND s.id = a.session_id
             WHERE a.student_id = $1
               AND ($2::uuid IS NULL OR s.batch_id = $2)
               AND s.instructor_id = $3
         )",
    )
    .bind(student_id)
    .bind(batch_id)
    .bind(actor.staff_id)
    .fetch_one(tx.conn())
    .await?;
    if !allowed {
        return Err(Error::Forbidden);
    }
    Ok(())
}

/// Skill milestones recorded for one student.
pub async fn list_progress(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
) -> Result<Vec<StudentProgress>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM students WHERE id = $1)")
        .bind(student_id)
        .fetch_one(tx.conn())
        .await?;
    if !exists {
        return Err(Error::NotFound);
    }
    ensure_progress_access(tx, actor, student_id, None).await?;
    let rows = sqlx::query_as::<_, StudentProgress>(
        "SELECT p.id, p.student_id, p.batch_id, b.name AS batch_name, p.recorded_by,
                st.name AS recorded_by_name, p.skill, p.level, p.notes, p.recorded_on, p.created_at
           FROM student_progress p
           JOIN staff st ON st.org_id = p.org_id AND st.id = p.recorded_by
           LEFT JOIN batches b ON b.org_id = p.org_id AND b.id = p.batch_id
          WHERE p.student_id = $1
          ORDER BY p.recorded_on DESC, p.created_at DESC, p.id DESC",
    )
    .bind(student_id)
    .fetch_all(tx.conn())
    .await?;
    Ok(rows)
}

/// Record a new skill milestone / evaluation for a student.
pub async fn add_progress(
    tx: &mut TenantTx,
    actor: Actor,
    student_id: Uuid,
    req: NewProgress,
) -> Result<StudentProgress> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM students WHERE id = $1 AND erased_at IS NULL)",
    )
    .bind(student_id)
    .fetch_one(tx.conn())
    .await?;
    if !exists {
        return Err(Error::NotFound);
    }
    ensure_progress_access(tx, actor, student_id, req.batch_id).await?;

    let skill = validate::required(&req.skill, 120, "Skill")?;
    if !matches!(
        req.level.as_str(),
        "emerging" | "developing" | "proficient" | "performance_ready"
    ) {
        return Err(Error::Invalid(
            "Choose emerging, developing, proficient, or performance_ready.".into(),
        ));
    }
    let notes = validate::optional(req.notes, 500, "Notes")?;
    let today = tx.studio_today().await?;
    let recorded_on = req.recorded_on.unwrap_or(today);
    if recorded_on > today || recorded_on.year() < 2000 {
        return Err(Error::Invalid("Progress date isn't possible.".into()));
    }
    if let Some(bid) = req.batch_id {
        let batch_ok: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM batches WHERE id = $1)")
                .bind(bid)
                .fetch_one(tx.conn())
                .await?;
        if !batch_ok {
            return Err(Error::NotFound);
        }
    }

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO student_progress
            (org_id, student_id, batch_id, recorded_by, skill, level, notes, recorded_on)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id",
    )
    .bind(tx.org_id())
    .bind(student_id)
    .bind(req.batch_id)
    .bind(actor.staff_id)
    .bind(&skill)
    .bind(&req.level)
    .bind(&notes)
    .bind(recorded_on)
    .fetch_one(tx.conn())
    .await?;

    audit::record(
        tx,
        NewAuditEntry {
            actor_staff_id: Some(actor.staff_id),
            action: "student.progress_recorded".into(),
            entity: "student_progress".into(),
            entity_id: Some(id),
            detail: json!({
                "student_id": student_id,
                "skill": skill,
                "level": req.level,
            }),
        },
    )
    .await?;

    let row = sqlx::query_as::<_, StudentProgress>(
        "SELECT p.id, p.student_id, p.batch_id, b.name AS batch_name, p.recorded_by,
                st.name AS recorded_by_name, p.skill, p.level, p.notes, p.recorded_on, p.created_at
           FROM student_progress p
           JOIN staff st ON st.org_id = p.org_id AND st.id = p.recorded_by
           LEFT JOIN batches b ON b.org_id = p.org_id AND b.id = p.batch_id
          WHERE p.id = $1",
    )
    .bind(id)
    .fetch_one(tx.conn())
    .await?;
    Ok(row)
}

fn joined_on_val(opt: &Option<Date>, today: Date) -> Date {
    opt.unwrap_or(today)
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    let len = name.chars().count();
    if len == 0 || len > 120 {
        return Err(Error::Invalid("Names must be 1 to 120 characters.".into()));
    }
    Ok(name.to_string())
}

fn clean_notes(notes: Option<String>) -> Result<Option<String>> {
    let notes = notes
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if notes.as_ref().is_some_and(|n| n.chars().count() > 2000) {
        return Err(Error::Invalid(
            "Notes can be at most 2000 characters.".into(),
        ));
    }
    Ok(notes)
}

/// Birth and join dates that could be real, judged by the studio's today.
pub(crate) fn check_dates(dob: Option<Date>, joined_on: Date, today: Date) -> Result<()> {
    if let Some(d) = dob {
        if d > today || d.year() < 1900 {
            return Err(Error::Invalid("That date of birth isn't possible.".into()));
        }
        if joined_on < d {
            return Err(Error::Invalid(
                "The joining date can't be before they were born.".into(),
            ));
        }
    }
    if joined_on > today {
        return Err(Error::Invalid(
            "The joining date can't be in the future.".into(),
        ));
    }
    if joined_on.year() < 2000 {
        return Err(Error::Invalid(
            "The joining date has to be in 2000 or later.".into(),
        ));
    }
    Ok(())
}

/// Normalize phones, check limits, and make sure exactly one contact is
/// primary when there are any.
fn clean_contacts(contacts: Vec<NewContact>) -> Result<Vec<NewContact>> {
    if contacts.len() > MAX_CONTACTS {
        return Err(Error::Invalid(format!(
            "A student can have at most {MAX_CONTACTS} contacts."
        )));
    }
    let mut out: Vec<NewContact> = Vec::with_capacity(contacts.len());
    for c in contacts {
        let name = clean_name(&c.name)?;
        let phone = phone::normalize(&c.phone)?;
        if out.iter().any(|o| o.phone == phone) {
            return Err(Error::Invalid("The same number is listed twice.".into()));
        }
        out.push(NewContact {
            name,
            phone,
            relation: c.relation,
            is_primary: c.is_primary,
        });
    }
    let primaries = out.iter().filter(|c| c.is_primary).count();
    if primaries > 1 {
        return Err(Error::Invalid(
            "Only one contact can be the main one.".into(),
        ));
    }
    if primaries == 0 {
        if let Some(first) = out.first_mut() {
            first.is_primary = true;
        }
    }
    Ok(out)
}

/// Escape `\`, `%` and `_` so they match literally in a LIKE pattern.
pub(crate) fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(phone: &str, primary: bool) -> NewContact {
        NewContact {
            name: "Parent".into(),
            phone: phone.into(),
            relation: Relation::Mother,
            is_primary: primary,
        }
    }

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(escape_like("100%_a\\b"), "100\\%\\_a\\\\b");
    }

    #[test]
    fn the_first_contact_becomes_primary_when_none_is_chosen() {
        let out = clean_contacts(vec![
            contact("9876543210", false),
            contact("9876543211", false),
        ])
        .unwrap();
        assert!(out[0].is_primary);
        assert!(!out[1].is_primary);
        assert_eq!(out[0].phone, "+919876543210");
    }

    #[test]
    fn contact_lists_are_checked() {
        assert!(clean_contacts(vec![
            contact("9876543210", true),
            contact("9876543211", true)
        ])
        .is_err());
        assert!(clean_contacts(vec![
            contact("9876543210", false),
            contact("+91 98765 43210", false)
        ])
        .is_err());
        let five = (0..5)
            .map(|i| contact(&format!("987654321{i}"), false))
            .collect();
        assert!(clean_contacts(five).is_err());
    }

    #[test]
    fn impossible_birth_and_join_dates_are_refused() {
        let today = Date::from_calendar_date(2026, time::Month::November, 23).unwrap();
        let day = |y, m, d| Date::from_calendar_date(y, m, d).unwrap();
        use time::Month::*;
        let tomorrow = today.next_day().unwrap();
        assert!(check_dates(Some(tomorrow), today, today).is_err());
        assert!(check_dates(Some(day(1899, December, 31)), today, today).is_err());
        assert!(check_dates(Some(day(2015, June, 1)), today, today).is_ok());
        assert!(check_dates(None, today, today).is_ok());
        // Backdating is fine; the future and the distant past aren't.
        assert!(check_dates(None, day(2024, March, 3), today).is_ok());
        assert!(check_dates(None, tomorrow, today).is_err());
        assert!(check_dates(None, day(1999, December, 31), today).is_err());
        // Joining before being born isn't.
        assert!(check_dates(Some(day(2015, June, 1)), day(2014, June, 1), today).is_err());
    }

    #[test]
    fn dates_travel_as_plain_iso_strings() {
        let d = Date::from_calendar_date(2015, time::Month::June, 1).unwrap();
        assert_eq!(serde_json::to_string(&d).unwrap(), "\"2015-06-01\"");
        let back: Date = serde_json::from_str("\"2015-06-01\"").unwrap();
        assert_eq!(back, d);
    }
}
