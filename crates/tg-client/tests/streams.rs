//! Live streams of group calls, fetched from the data centre that serves them.

mod common;

use common::*;
use tg_client::{Client, GroupCall, GroupCallRef, StreamChunk, StreamPart};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

const CALL: GroupCallRef = GroupCallRef { id: 5, access_hash: 6 };

/// The stream's data centre: chunks by time, and how they went wrong.
async fn stream_dc(channels: Vec<(i32, i32, i64)>) -> FakeDc {
    FakeDc::start(4, move |call| {
        if call.is::<functions::phone::GetGroupCallStreamChannels>() {
            let request = functions::phone::GetGroupCallStreamChannels::from_bytes(&call.query).unwrap();
            assert_eq!(request.call, CALL.to_raw());
            let channels = channels
                .iter()
                .map(|(channel, scale, last_timestamp_ms)| {
                    types::GroupCallStreamChannel {
                        channel: *channel,
                        scale: *scale,
                        last_timestamp_ms: *last_timestamp_ms,
                    }
                    .into()
                })
                .collect();
            return result(enums::phone::GroupCallStreamChannels::from(
                types::phone::GroupCallStreamChannels { channels },
            ));
        }
        assert!(call.is::<functions::upload::GetFile>(), "an unexpected request");
        let request = functions::upload::GetFile::from_bytes(&call.query).unwrap();
        let enums::InputFileLocation::InputGroupCallStream(location) = &request.location else {
            panic!("not a stream")
        };
        match location.time_ms {
            2000 => vec![Action::Error(400, "TIME_TOO_BIG")],
            3000 => vec![Action::Error(403, "GROUPCALL_JOIN_MISSING")],
            4000 => vec![Action::Error(400, "GROUPCALL_INVALID")],
            time => result(enums::upload::File::from(types::upload::File {
                r#type: enums::storage::FileType::FileUnknown,
                mtime: 0,
                bytes: format!("{time}/{}/{:?}", location.scale, location.video_channel).into_bytes(),
            })),
        }
    })
    .await
}

async fn client(home: &FakeDc, stream: &FakeDc) -> Client {
    Client::connect(config(&[(2, home), (4, stream)]), session(2, &[2, 4]))
        .await
        .unwrap()
}

#[tokio::test]
async fn chunks_come_from_the_streams_data_centre() {
    let home = FakeDc::start(2, |_| panic!("the stream isn't asked of the home data centre")).await;
    let stream = stream_dc(vec![(2, 1, 900), (1, 0, 1500)]).await;
    let client = client(&home, &stream).await;

    assert_eq!(client.stream_live_edge(CALL, 4).await.unwrap(), Some(1500));
    assert_eq!(client.stream_channels_in(CALL, 4).await.unwrap().len(), 2);

    let audio = client.stream_chunk(CALL, 4, 1000, 0, StreamPart::Audio).await.unwrap();
    assert_eq!(audio, StreamChunk::Ready(b"1000/0/None".to_vec()));
    let video = StreamPart::Video { channel: 2, quality: 1 };
    let chunk = client.stream_chunk(CALL, 4, 1500, 1, video).await.unwrap();
    assert_eq!(chunk, StreamChunk::Ready(b"1500/1/Some(2)".to_vec()));
    let asked = requests::<functions::upload::GetFile>(&stream);
    assert_eq!((asked[0].offset, asked[0].limit), (0, 128 * 1024));
    assert_eq!(asked[1].limit, 512 * 1024);
    let enums::InputFileLocation::InputGroupCallStream(location) = &asked[1].location else {
        panic!("not a stream")
    };
    assert_eq!((location.video_channel, location.video_quality), (Some(2), Some(1)));

    // Too early, not joined, and other errors.
    let early = client.stream_chunk(CALL, 4, 2000, 0, StreamPart::Audio).await.unwrap();
    assert_eq!(early, StreamChunk::NotYet);
    let unjoined = client.stream_chunk(CALL, 4, 3000, 0, StreamPart::Audio).await.unwrap();
    assert_eq!(unjoined, StreamChunk::JoinFirst);
    assert!(client.stream_chunk(CALL, 4, 4000, 0, StreamPart::Audio).await.is_err());
}

#[tokio::test]
async fn the_live_edge_falls_back_to_the_first_channel_and_waits_for_any() {
    let home = FakeDc::start(2, |_| panic!("the stream isn't asked of the home data centre")).await;
    let stream = stream_dc(vec![(3, 1, 700), (2, 0, 900)]).await;
    let client = client(&home, &stream).await;
    assert_eq!(client.stream_live_edge(CALL, 4).await.unwrap(), Some(700));

    let nothing = stream_dc(Vec::new()).await;
    let client = self::client(&home, &nothing).await;
    assert_eq!(client.stream_live_edge(CALL, 4).await.unwrap(), None);
    let unset = stream_dc(vec![(1, 0, -1)]).await;
    let client = self::client(&home, &unset).await;
    assert_eq!(client.stream_live_edge(CALL, 4).await.unwrap(), None);
}

#[test]
fn a_call_says_where_its_stream_is() {
    let raw: enums::GroupCall = types::GroupCall {
        join_muted: false,
        can_change_join_muted: false,
        join_date_asc: false,
        schedule_start_subscribed: false,
        can_start_video: false,
        record_video_active: false,
        rtmp_stream: true,
        listeners_hidden: false,
        conference: false,
        creator: false,
        messages_enabled: false,
        can_change_messages_enabled: false,
        min: false,
        id: 5,
        access_hash: 6,
        participants_count: 0,
        title: None,
        stream_dc_id: Some(4),
        record_start_date: None,
        schedule_date: None,
        unmuted_video_count: None,
        unmuted_video_limit: 0,
        version: 1,
        invite_link: None,
        send_paid_messages_stars: None,
        default_send_as: None,
    }
    .into();
    let call = GroupCall::from_raw(&raw);
    assert_eq!((call.stream_dc_id, call.reference()), (Some(4), CALL));
}
