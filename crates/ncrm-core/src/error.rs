use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    /// The row asked for does not exist, or belongs to another studio.
    /// The two are deliberately indistinguishable.
    #[error("not found")]
    NotFound,

    /// A uniqueness rule was broken, for example a duplicate phone number,
    /// or the change collides with something (a room already booked, a full
    /// class). The text is a sentence for the person, never a constraint name.
    #[error("conflict: {0}")]
    Conflict(String),

    /// The input failed validation before or at the database. The text is a
    /// sentence for the person.
    #[error("invalid input: {0}")]
    Invalid(String),

    /// The acting staff member's role does not allow this.
    #[error("not allowed")]
    Forbidden,

    #[error("{0}")]
    PaymentRequired(String),

    /// The sign-in code is wrong, expired or already used. Deliberately one
    /// error for all three, so guesses learn nothing.
    #[error("that code is wrong or has expired")]
    InvalidCode,

    /// Too many wrong guesses on the current code; a new one is needed.
    #[error("too many wrong attempts; ask for a new code")]
    CodeLocked,

    /// Too many requests in a short time.
    #[error("too many requests; try again later")]
    RateLimited,

    /// Something outside ncrm (WhatsApp, a payment provider) didn't do
    /// its part. The text is safe to log: it never holds what was sent.
    #[error("{0}")]
    Unavailable(String),

    #[error(transparent)]
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(err: sqlx::Error) -> Self {
        if matches!(err, sqlx::Error::RowNotFound) {
            return Error::NotFound;
        }
        if let Some(db) = err.as_database_error() {
            let constraint = db.constraint().unwrap_or("");
            if db.is_unique_violation() {
                return Error::Conflict(unique_message(constraint).into());
            }
            if db.is_check_violation() {
                return Error::Invalid(check_message(constraint).into());
            }
            if db.is_foreign_key_violation() {
                return Error::Invalid(
                    "Something that refers to isn't in your studio any more.".into(),
                );
            }
        }
        Error::Database(err)
    }
}

/// What a broken uniqueness rule means, in words. The application checks
/// most of these first with a more specific message; these are the backstop
/// when two people do the same thing at the same moment.
fn unique_message(constraint: &str) -> &'static str {
    match constraint {
        "branches_org_id_name_key" => "There's already a branch with that name.",
        "staff_org_id_phone_key" => "Someone on the team already has that number.",
        "student_contacts_pkey" => "That number is already a contact for this student.",
        "rooms_org_id_branch_id_name_key" => "That branch already has a room with that name.",
        "plans_org_id_name_key" => "There's already a plan with that name.",
        "enrollments_one_open" => "They're already in that class.",
        "organizations_slug_key" => "That studio address is taken.",
        "organizations_wa_number_unique" => {
            "That WhatsApp number already belongs to another studio."
        }
        "organizations_meta_page_unique" => "That Meta Page ID already belongs to another studio.",
        "organizations_ig_account_unique" => {
            "That Instagram account already belongs to another studio."
        }
        "charges_one_per_month" => "That month's fee already exists for this class.",
        "payments_org_id_receipt_no_key" => "That receipt number was just taken. Try again.",
        "sessions_org_id_batch_id_on_date_starts_at_key" | "sessions_origin_uniq" => {
            "This class already has a meeting at that time."
        }
        "session_bookings_active_uniq" => {
            "They're already booked or on the waitlist for this class."
        }
        _ => "That already exists.",
    }
}

/// What a failed CHECK means, in words. Most input is validated with a
/// specific message before it reaches the database.
fn check_message(constraint: &str) -> &'static str {
    match constraint {
        "credit_moves_balance" => "That's more class credits than they have.",
        "plans_shape" => "That plan's classes and validity don't fit its kind.",
        "students_left_on_matches_status" => "A student who left needs the day they left.",
        "students_left_after_joining" => "They can't have left before they joined.",
        "payment_allocations_bounds" => "That's more than is left to pay.",
        "payment_allocations_voided" => "That payment or charge was cancelled.",
        "charge_adjustments_bounds" => "That's more than is left open on this charge.",
        "charge_adjustments_voided" => "A cancelled charge can't be discounted.",
        "fees_void_is_final" => "That was already cancelled and can't be changed.",
        "contacts_unlinked_before_delete" => "Move or unlink this contact's students first.",
        _ => "Some of that isn't allowed. Check the values and try again.",
    }
}
