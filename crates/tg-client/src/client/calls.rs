//! One-to-one calls: the signalling and the key exchange, up to the key
//! and the servers to connect to. The sound and video go through a VoIP
//! library such as tgcalls, which takes it from there.

use tg_crypto::{dh, random_array, sha256};
use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::secret_chat::{key_fingerprint, SecretError};
use crate::Error;

/// Names a call in requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallRef {
    pub id: i64,
    pub access_hash: i64,
}

impl CallRef {
    pub fn to_raw(self) -> enums::InputPhoneCall {
        types::InputPhoneCall {
            id: self.id,
            access_hash: self.access_hash,
        }
        .into()
    }
}

/// What the VoIP library speaks, as both sides tell the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallProtocol {
    pub udp_p2p: bool,
    pub udp_reflector: bool,
    pub min_layer: i32,
    pub max_layer: i32,
    /// The versions of the library, newest first, such as "11.0.0".
    pub library_versions: Vec<String>,
}

impl Default for CallProtocol {
    /// Peer to peer and through reflectors, for layers 65 to 92: what
    /// tgcalls speaks. Set the library's versions.
    fn default() -> Self {
        Self {
            udp_p2p: true,
            udp_reflector: true,
            min_layer: 65,
            max_layer: 92,
            library_versions: Vec::new(),
        }
    }
}

impl CallProtocol {
    fn to_raw(&self) -> enums::PhoneCallProtocol {
        types::PhoneCallProtocol {
            udp_p2p: self.udp_p2p,
            udp_reflector: self.udp_reflector,
            min_layer: self.min_layer,
            max_layer: self.max_layer,
            library_versions: self.library_versions.clone(),
        }
        .into()
    }
}

/// Why a call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HangUp {
    Missed,
    Disconnect,
    HangUp,
    Busy,
    /// Moved to a conference call, by its link's slug.
    ToConference(String),
}

impl HangUp {
    fn to_raw(&self) -> enums::PhoneCallDiscardReason {
        match self {
            Self::Missed => enums::PhoneCallDiscardReason::Missed,
            Self::Disconnect => enums::PhoneCallDiscardReason::Disconnect,
            Self::HangUp => enums::PhoneCallDiscardReason::Hangup,
            Self::Busy => enums::PhoneCallDiscardReason::Busy,
            Self::ToConference(slug) => {
                types::PhoneCallDiscardReasonMigrateConferenceCall { slug: slug.clone() }.into()
            }
        }
    }
}

/// A call that this side made, until the other side accepts.
#[derive(Clone)]
pub struct OutgoingCall {
    pub call: CallRef,
    pub user_id: i64,
    pub video: bool,
    secret: [u8; 256],
    g_a: Vec<u8>,
    g: i32,
    prime: Vec<u8>,
    protocol: CallProtocol,
}

/// A call that this side accepted, until the other side confirms.
#[derive(Clone)]
pub struct IncomingCall {
    pub call: CallRef,
    pub user_id: i64,
    secret: [u8; 256],
    g_a_hash: Vec<u8>,
    g: i32,
    prime: Vec<u8>,
}

impl std::fmt::Debug for OutgoingCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutgoingCall")
            .field("call", &self.call)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for IncomingCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingCall")
            .field("call", &self.call)
            .field("user_id", &self.user_id)
            .finish_non_exhaustive()
    }
}

/// A call whose key both sides agree on: what the VoIP library needs.
#[derive(Clone, PartialEq)]
pub struct CallKey {
    pub call: CallRef,
    pub key: [u8; 256],
    pub fingerprint: i64,
    /// SHA-256 of the key and the caller's public value, which both apps
    /// show as emoji, so that the people can check them.
    pub key_hash: [u8; 32],
    /// Whether this side made the call.
    pub outgoing: bool,
    pub p2p_allowed: bool,
    pub video: bool,
    pub connections: Vec<enums::PhoneConnection>,
    pub protocol: enums::PhoneCallProtocol,
    /// The server's extra settings for the library, as JSON.
    pub custom_parameters: Option<String>,
}

impl CallKey {
    /// The four emoji that both apps show for the key, to read out and
    /// compare: the same on both sides unless someone is in between.
    pub fn emoji(&self) -> [&'static str; 4] {
        super::call_emoji::key_emoji(&self.key_hash)
    }
}

impl std::fmt::Debug for CallKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Without the key.
        f.debug_struct("CallKey")
            .field("call", &self.call)
            .field("fingerprint", &self.fingerprint)
            .field("outgoing", &self.outgoing)
            .finish_non_exhaustive()
    }
}

fn call_key(call: types::PhoneCall, key: [u8; 256], g_a: &[u8], outgoing: bool) -> Result<CallKey, Error> {
    let fingerprint = key_fingerprint(&key);
    if fingerprint != call.key_fingerprint {
        return Err(SecretError::KeyMismatch.into());
    }
    Ok(CallKey {
        call: CallRef {
            id: call.id,
            access_hash: call.access_hash,
        },
        key_hash: sha256(&[&key, g_a]),
        key,
        fingerprint,
        outgoing,
        p2p_allowed: call.p2p_allowed,
        video: call.video,
        connections: call.connections,
        protocol: call.protocol,
        custom_parameters: call.custom_parameters.map(|enums::DataJSON::DataJSON(json)| json.data),
    })
}

fn phone_call(answer: enums::phone::PhoneCall) -> enums::PhoneCall {
    let enums::phone::PhoneCall::PhoneCall(answer) = answer;
    answer.phone_call
}

impl IncomingCall {
    /// The key, once the caller confirms with its public value: from the
    /// `phoneCall` that the update brings. Refused if the public value
    /// isn't the one whose hash came first, or the key doesn't match.
    pub fn finish(self, call: types::PhoneCall) -> Result<CallKey, Error> {
        if call.id != self.call.id {
            return Err(Error::Unexpected("another call"));
        }
        if sha256(&[&call.g_a_or_b]).as_slice() != self.g_a_hash.as_slice() {
            return Err(SecretError::KeyMismatch.into());
        }
        let exchange =
            dh::exchange(self.g, &self.prime, &call.g_a_or_b, &self.secret).map_err(SecretError::KeyExchange)?;
        let g_a = call.g_a_or_b.clone();
        call_key(call, exchange.key, &g_a, false)
    }
}

impl Client {
    /// Checked parameters for a key exchange, and the server's random
    /// bytes mixed into a secret.
    async fn call_secret(&self) -> Result<(i32, Vec<u8>, [u8; 256]), Error> {
        let request = functions::messages::GetDhConfig {
            version: 0,
            random_length: 256,
        };
        let enums::messages::DhConfig::DhConfig(config) = self.invoke(&request).await? else {
            return Err(Error::Unexpected("unchanged parameters that were never sent"));
        };
        dh::check_params(config.g, &config.p).map_err(SecretError::KeyExchange)?;
        let mut secret = random_array::<256>();
        for (byte, r) in secret.iter_mut().zip(&config.random) {
            *byte ^= r;
        }
        Ok((config.g, config.p, secret))
    }

    /// A secret and its public value, in range.
    async fn public_value(&self) -> Result<(i32, Vec<u8>, [u8; 256], Vec<u8>), Error> {
        loop {
            let (g, prime, secret) = self.call_secret().await?;
            match dh::public_value(g, &prime, &secret) {
                Err(dh::Error::PublicValueRange) => continue,
                other => return Ok((g, prime, secret, other.map_err(SecretError::KeyExchange)?)),
            }
        }
    }

    /// Calls a user. The call rings until the other side accepts:
    /// [`Client::confirm_call`] it then, with what the update brings.
    pub async fn request_call(&self, user: PeerId, video: bool, protocol: CallProtocol) -> Result<OutgoingCall, Error> {
        let user_id = self.input_user(user).await?;
        let (g, prime, secret, g_a) = self.public_value().await?;
        let request = functions::phone::RequestCall {
            video,
            user_id,
            random_id: i32::from_le_bytes(random_array()),
            g_a_hash: sha256(&[&g_a]).to_vec(),
            protocol: protocol.to_raw(),
        };
        let call = match phone_call(self.invoke(&request).await?) {
            enums::PhoneCall::Waiting(call) => CallRef {
                id: call.id,
                access_hash: call.access_hash,
            },
            _ => return Err(Error::Unexpected("a call that is not ringing")),
        };
        Ok(OutgoingCall {
            call,
            user_id: user.id(),
            video,
            secret,
            g_a,
            g,
            prime,
            protocol,
        })
    }

    /// Confirms a call that the other side accepted, with its public value
    /// from the `phoneCallAccepted` update. Gives the key.
    pub async fn confirm_call(&self, call: OutgoingCall, g_b: &[u8]) -> Result<CallKey, Error> {
        let exchange = dh::exchange(call.g, &call.prime, g_b, &call.secret).map_err(SecretError::KeyExchange)?;
        let request = functions::phone::ConfirmCall {
            peer: call.call.to_raw(),
            g_a: call.g_a.clone(),
            key_fingerprint: key_fingerprint(&exchange.key),
            protocol: call.protocol.to_raw(),
        };
        match phone_call(self.invoke(&request).await?) {
            enums::PhoneCall::PhoneCall(confirmed) => call_key(confirmed, exchange.key, &call.g_a, true),
            enums::PhoneCall::Discarded(_) => Err(Error::Unexpected("the call ended")),
            _ => Err(Error::Unexpected("a call that is not ready")),
        }
    }

    /// Says that a call rings on this device.
    pub async fn received_call(&self, call: CallRef) -> Result<(), Error> {
        self.invoke(&functions::phone::ReceivedCall { peer: call.to_raw() })
            .await?;
        Ok(())
    }

    /// Accepts a call that rings: the `phoneCallRequested` that the update
    /// brings. [`IncomingCall::finish`] gives the key once the caller
    /// confirms.
    pub async fn accept_call(
        &self,
        call: &types::PhoneCallRequested,
        protocol: CallProtocol,
    ) -> Result<IncomingCall, Error> {
        let (g, prime, secret, g_b) = self.public_value().await?;
        let reference = CallRef {
            id: call.id,
            access_hash: call.access_hash,
        };
        let request = functions::phone::AcceptCall {
            peer: reference.to_raw(),
            g_b,
            protocol: protocol.to_raw(),
        };
        match phone_call(self.invoke(&request).await?) {
            enums::PhoneCall::Discarded(_) => return Err(Error::Unexpected("the call ended")),
            enums::PhoneCall::Empty(_) => return Err(Error::Unexpected("no such call")),
            _ => {}
        }
        Ok(IncomingCall {
            call: reference,
            user_id: call.admin_id,
            secret,
            g_a_hash: call.g_a_hash.clone(),
            g,
            prime,
        })
    }

    /// Ends a call, or declines one that rings. `duration` is in seconds;
    /// `connection_id` is the library's, or 0.
    pub async fn hang_up(
        &self,
        call: CallRef,
        reason: HangUp,
        duration: i32,
        connection_id: i64,
        video: bool,
    ) -> Result<(), Error> {
        let request = functions::phone::DiscardCall {
            video,
            peer: call.to_raw(),
            duration,
            reason: reason.to_raw(),
            connection_id,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Rates a call from 1 to 5, with a comment; `user_initiative` when
    /// the person chose to rather than being asked.
    pub async fn rate_call(
        &self,
        call: CallRef,
        rating: i32,
        comment: &str,
        user_initiative: bool,
    ) -> Result<(), Error> {
        let request = functions::phone::SetCallRating {
            user_initiative,
            peer: call.to_raw(),
            rating,
            comment: comment.to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Sends the library's debug report for a call, as JSON.
    pub async fn save_call_debug(&self, call: CallRef, json: &str) -> Result<(), Error> {
        let request = functions::phone::SaveCallDebug {
            peer: call.to_raw(),
            debug: types::DataJSON { data: json.to_owned() }.into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Uploads the library's log of a call.
    pub async fn save_call_log(&self, call: CallRef, log: Vec<u8>) -> Result<(), Error> {
        let file = self.upload_bytes("call.log", log).await?;
        let request = functions::phone::SaveCallLog {
            peer: call.to_raw(),
            file,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Passes the library's signalling data to the other side.
    pub async fn send_call_signaling(&self, call: CallRef, data: Vec<u8>) -> Result<(), Error> {
        let request = functions::phone::SendSignalingData {
            peer: call.to_raw(),
            data,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The server's settings for the VoIP library, as JSON.
    pub async fn call_config(&self) -> Result<String, Error> {
        let enums::DataJSON::DataJSON(json) = self.invoke(&functions::phone::GetCallConfig {}).await?;
        Ok(json.data)
    }
}
