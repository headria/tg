//! SMS jobs: users who join send SMS messages for Telegram, such as login
//! codes, from their own phones, and get Premium gift codes for it.

use tg_tl::{enums, functions};

use super::Client;
use crate::Error;

/// Whether this account may join SMS jobs: it may when Telegram answers
/// with this, and the request fails otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsJobsEligibility {
    /// The terms to agree to before joining.
    pub terms_url: String,
    /// How many SMS messages a member sends in a month.
    pub monthly_sent_sms: i32,
}

impl From<enums::smsjobs::EligibilityToJoin> for SmsJobsEligibility {
    fn from(raw: enums::smsjobs::EligibilityToJoin) -> Self {
        let enums::smsjobs::EligibilityToJoin::EligibleToJoin(raw) = raw;
        Self {
            terms_url: raw.terms_url,
            monthly_sent_sms: raw.monthly_sent_sms,
        }
    }
}

/// This account's place in SMS jobs: its settings and how many messages it
/// sent. Times are Unix times.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsJobsStatus {
    /// Whether jobs may send SMS messages to other countries.
    pub allow_international: bool,
    /// The messages sent since `recent_since`, and how many more may be sent
    /// in that period.
    pub recent_sent: i32,
    pub recent_since: i32,
    pub recent_remains: i32,
    /// The messages sent since `total_since`, when the account joined.
    pub total_sent: i32,
    pub total_since: i32,
    /// The slug of the last Premium gift code earned, if any.
    pub last_gift_slug: Option<String>,
    /// The terms that the account agreed to.
    pub terms_url: String,
}

impl From<enums::smsjobs::Status> for SmsJobsStatus {
    fn from(raw: enums::smsjobs::Status) -> Self {
        let enums::smsjobs::Status::Status(raw) = raw;
        Self {
            allow_international: raw.allow_international,
            recent_sent: raw.recent_sent,
            recent_since: raw.recent_since,
            recent_remains: raw.recent_remains,
            total_sent: raw.total_sent,
            total_since: raw.total_since,
            last_gift_slug: raw.last_gift_slug,
            terms_url: raw.terms_url,
        }
    }
}

/// An SMS message to send: a job that Telegram gave this account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsJob {
    pub id: String,
    /// The number to send the message to.
    pub phone_number: String,
    pub text: String,
}

impl From<enums::SmsJob> for SmsJob {
    fn from(raw: enums::SmsJob) -> Self {
        let enums::SmsJob::SmsJob(raw) = raw;
        Self {
            id: raw.job_id,
            phone_number: raw.phone_number,
            text: raw.text,
        }
    }
}

impl Client {
    /// Asks whether this account may join SMS jobs. The request fails when
    /// it may not.
    pub async fn sms_jobs_eligibility(&self) -> Result<SmsJobsEligibility, Error> {
        Ok(self.invoke(&functions::smsjobs::IsEligibleToJoin {}).await?.into())
    }

    /// Joins SMS jobs, agreeing to their terms.
    pub async fn join_sms_jobs(&self) -> Result<(), Error> {
        self.invoke(&functions::smsjobs::Join {}).await.map(drop)
    }

    /// Leaves SMS jobs.
    pub async fn leave_sms_jobs(&self) -> Result<(), Error> {
        self.invoke(&functions::smsjobs::Leave {}).await.map(drop)
    }

    /// Sets whether jobs may send SMS messages to other countries.
    pub async fn set_sms_jobs_international(&self, allow: bool) -> Result<(), Error> {
        self.invoke(&functions::smsjobs::UpdateSettings {
            allow_international: allow,
        })
        .await
        .map(drop)
    }

    /// Reads this account's settings and counts in SMS jobs.
    pub async fn sms_jobs_status(&self) -> Result<SmsJobsStatus, Error> {
        Ok(self.invoke(&functions::smsjobs::GetStatus {}).await?.into())
    }

    /// Reads a job by its id, as an update named it.
    pub async fn sms_job(&self, id: &str) -> Result<SmsJob, Error> {
        let request = functions::smsjobs::GetSmsJob { job_id: id.to_owned() };
        Ok(self.invoke(&request).await?.into())
    }

    /// Says that a job is done: sent, or with `error`, why it could not be.
    pub async fn finish_sms_job(&self, id: &str, error: Option<&str>) -> Result<(), Error> {
        self.invoke(&functions::smsjobs::FinishJob {
            job_id: id.to_owned(),
            error: error.map(str::to_owned),
        })
        .await
        .map(drop)
    }
}
