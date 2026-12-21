//! SMS jobs, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, SmsJob, SmsJobsEligibility, SmsJobsStatus};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::smsjobs::IsEligibleToJoin>() {
            result(enums::smsjobs::EligibilityToJoin::from(
                types::smsjobs::EligibleToJoin {
                    terms_url: "https://telegram.org/tos/sms".into(),
                    monthly_sent_sms: 150,
                },
            ))
        } else if call.is::<functions::smsjobs::GetStatus>() {
            result(enums::smsjobs::Status::from(types::smsjobs::Status {
                allow_international: true,
                recent_sent: 3,
                recent_since: 1_700_000_100,
                recent_remains: 7,
                total_sent: 40,
                total_since: 1_600_000_000,
                last_gift_slug: Some("gift".into()),
                terms_url: "https://telegram.org/tos/sms".into(),
            }))
        } else if call.is::<functions::smsjobs::GetSmsJob>() {
            let request = functions::smsjobs::GetSmsJob::from_bytes(&call.query).unwrap();
            if request.job_id == "gone" {
                return vec![Action::Error(400, "SMSJOB_ID_INVALID")];
            }
            result(enums::SmsJob::from(types::SmsJob {
                job_id: request.job_id,
                phone_number: "+00000000000".into(),
                text: "Your code: 00000".into(),
            }))
        } else if call.is::<functions::smsjobs::Join>()
            || call.is::<functions::smsjobs::Leave>()
            || call.is::<functions::smsjobs::UpdateSettings>()
            || call.is::<functions::smsjobs::FinishJob>()
        {
            result(true)
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![CachedPeer {
        id: PeerId::User(ADA),
        kind: PeerKind::User,
        access_hash: Some(ADA * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn eligibility_joining_and_leaving() {
    let dc = fake().await;
    let client = client(&dc).await;

    assert_eq!(
        client.sms_jobs_eligibility().await.unwrap(),
        SmsJobsEligibility {
            terms_url: "https://telegram.org/tos/sms".into(),
            monthly_sent_sms: 150,
        }
    );
    client.join_sms_jobs().await.unwrap();
    client.leave_sms_jobs().await.unwrap();
    assert_eq!(requests::<functions::smsjobs::IsEligibleToJoin>(&dc).len(), 1);
    assert_eq!(requests::<functions::smsjobs::Join>(&dc).len(), 1);
    assert_eq!(requests::<functions::smsjobs::Leave>(&dc).len(), 1);
}

#[tokio::test]
async fn settings_and_status() {
    let dc = fake().await;
    let client = client(&dc).await;

    client.set_sms_jobs_international(true).await.unwrap();
    client.set_sms_jobs_international(false).await.unwrap();
    assert_eq!(
        requests::<functions::smsjobs::UpdateSettings>(&dc)
            .iter()
            .map(|r| r.allow_international)
            .collect::<Vec<_>>(),
        [true, false]
    );

    assert_eq!(
        client.sms_jobs_status().await.unwrap(),
        SmsJobsStatus {
            allow_international: true,
            recent_sent: 3,
            recent_since: 1_700_000_100,
            recent_remains: 7,
            total_sent: 40,
            total_since: 1_600_000_000,
            last_gift_slug: Some("gift".into()),
            terms_url: "https://telegram.org/tos/sms".into(),
        }
    );
}

#[tokio::test]
async fn jobs_are_read_and_finished() {
    let dc = fake().await;
    let client = client(&dc).await;

    assert_eq!(
        client.sms_job("job1").await.unwrap(),
        SmsJob {
            id: "job1".into(),
            phone_number: "+00000000000".into(),
            text: "Your code: 00000".into(),
        }
    );
    assert!(client.sms_job("gone").await.is_err());
    assert_eq!(
        requests::<functions::smsjobs::GetSmsJob>(&dc)
            .into_iter()
            .map(|r| r.job_id)
            .collect::<Vec<_>>(),
        ["job1", "gone"]
    );

    client.finish_sms_job("job1", None).await.unwrap();
    client.finish_sms_job("job2", Some("NO_SIGNAL")).await.unwrap();
    assert_eq!(
        requests::<functions::smsjobs::FinishJob>(&dc)
            .into_iter()
            .map(|r| (r.job_id, r.error))
            .collect::<Vec<_>>(),
        [("job1".into(), None), ("job2".into(), Some("NO_SIGNAL".into()))]
    );
}
