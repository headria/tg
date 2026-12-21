//! The client: a session's connection, and requests on it.

use std::collections::HashMap;
use std::fmt;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, Mutex};
use tokio::time::{sleep, sleep_until};

use tg_crypto::AuthKey;
use tg_mtproto::mtp::Mtp;
use tg_tl::{enums, functions, CollectPeers, Deserializable, Identifiable, RemoteCall, Serializable};

pub use crate::connection::TransportKind;
pub use ai_tools::{Formatted, Rewrite, Rewritten, Tone, ToneEdit, ToneRef};
pub use feed::{
    FeedItem, FeedIter, FeedPosition, FeedSettings, ForYou, HiddenChannel, HiddenChannelIter, InterestCategory,
};
pub use sponsored::{AdReportResult, SponsoredMessage, SponsoredMessages};
pub use star_extras::{GiftValue, StarsSubscription, SubscriptionIter, UpgradePreview};
pub use takeout::{Takeout, TakeoutScope};
pub use wallet::{
    Counterparty, Nft, NftIter, OnrampOrder, PreparedTransfer, Wallet, WalletAddress, WalletState, WalletTransaction,
    WalletTransactionIter,
};
mod account;
mod ai_tools;
mod app_config;
mod auth;
mod boosts;
mod bot_extras;
mod bots;
mod business;
mod business_settings;
mod chat_extras;
mod chat_settings;
mod chat_tools;
mod chats;
mod checklists;
mod contacts;
mod direct_messages;
mod feed;
mod files;
mod folder_links;
mod folders;
mod games;
mod gift_auctions;
mod gift_collections;
mod group_calls;
mod invites;
mod media;
mod message_extras;
mod message_more;
mod message_tools;
mod start;
pub use message_more::{
    CalendarPeriod, ChatTheme, FactCheck, PeerReaction, PeerReactionIter, PollVote, PollVoteIter, SearchCalendar,
    SearchPosition, Transcription,
};
mod account_more;
mod bound;
mod message_cache;
mod messages;
mod music;
mod notifications;
mod payment_forms;
mod payments;
mod polls;
pub use account_more::{
    AutoSaveScope, BrowserSettings, DownloadPreset, EmojiListKind, GiftThemes, PushDevice, SensitiveContent, WebSignIn,
};
mod account_security;
pub use account_security::{
    EmailProof, EmailPurpose, EmailVerified, Passkey, PassportForm, PasswordReset, ReportReason, SentEmail,
    SessionSettings, SimInfo,
};
mod bot_tools;
pub use bot_tools::{
    AffiliateProgram, AttachMenuBot, BotApp, BotSettings, PopularBots, PreparedInline, PreparedMessage, PreviewInfo,
    PreviewMedia, UrlAuth, UrlAuthAnswer, UrlAuthTarget,
};
mod chat_more;
pub use chat_more::{
    CommunityLink, ContactToken, InactiveChat, LinkRequest, LinkRequests, MemberChats, MessageLink, Nearby,
    SavedPhoneContact, SponsoredPeer,
};
mod payments_more;
pub use payments_more::{
    BankCard, Collectible, CollectibleInfo, ConnectedProgram, ConnectedPrograms, ContactRequirement, GiftDeposit,
    GiveawayInfo, ProgramOrder, ResaleGifts, ResaleQuery, SuggestedPrograms,
};
mod story_more;
pub use story_more::{
    AlbumEdit, ContactPhoto, FoundStories, LatestStory, LiveStory, StoryAlbum, StoryInteraction, StoryInteractions,
    StorySearch,
};
mod auth_help;
pub use auth_help::{login_token_of, AppUpdate, Country, DeepLinkInfo, LangPack, LangString, NearestDc, UserNote};
mod rich_messages;
pub use rich_messages::{ImportKind, ReadMetric, RichCompose, ShareTheme, VoipModel};
mod secret_chats;
pub use secret_chats::{file_key_of, media_of, SecretChats, SecretEvent, SecretFile};
mod calls;
pub use calls::{CallKey, CallProtocol, CallRef, HangUp, IncomingCall, OutgoingCall};
pub mod call_emoji;
mod group_call_more;
pub use group_call_more::{CallDonor, JoinCall, NewConference, StreamChannel, StreamChunk, StreamPart};
mod service;
pub use service::ServerSalt;
mod sms_jobs;
pub use sms_jobs::{SmsJob, SmsJobsEligibility, SmsJobsStatus};
mod reaction_lists;
mod temp_keys;
pub use reaction_lists::{
    ArchivedKind, AvailableReaction, EmojiGroup, EmojiGroupKind, EmojiKeywords, FeaturedSets, PaidReactionPrivacy,
    ReactionTag,
};
mod privacy;
mod profile;
mod sponsored;
mod star_extras;
mod stats;
mod stickers;
mod stories;
mod story_tools;
mod takeout;
mod topics;
mod wallet;
mod wallet_keys;
pub use wallet_keys::{OwnershipProof, ProofChallenge, TonConnectRequest, WalletReplacement};

pub use account::{PasswordSet, QrLogin, Session};
pub use app_config::Json;
pub use auth::{LoginToken, PasswordToken, SignInError, SignUpToken, TermsOfService};
pub use boosts::{BoostIter, BoostStatus, MyBoost};
pub use bot_extras::{EphemeralMessage, EphemeralOptions, JoinRequestAnswer, NewWidget};
pub use bots::{BotInfo, CallbackAnswer, CommandScope, InlineAnswer, InlineArticle, InlineResult, InlineResults};
pub use business_settings::{
    AwayMessage, AwaySchedule, BusinessChatLink, BusinessIntro, BusinessLocation, BusinessProfile, ConnectedBot,
    GreetingMessage, QuickReply, Recipients, ResolvedChatLink, Timezone, WorkHours, MINUTES_PER_WEEK,
};
pub use chat_extras::{PeerSettings, ThemeBackdrop};
pub use chat_settings::SendAs;
pub use chat_tools::{Draft, ReportResult, SavedDialog, SavedDialogIter};
pub use chats::{
    AdminRights, ChatInfo, Dialog, DialogIter, FullChat, Member, MemberFilter, MemberIter, MemberStatus, Permissions,
};
pub use checklists::{Checklist, ChecklistTask, NewChecklist};
pub use contacts::{Contact, NewContact, UserStatus};
pub use direct_messages::SuggestedPost;
pub use files::{Download, FileLocation};
pub use folder_links::{FolderLink, FolderLinkInfo};
pub use folders::Folder;
pub use games::{HighScore, MenuButton};
pub use gift_auctions::{AcquiredGift, AuctionBid, AuctionRef, AuctionRound, AuctionState, BidLevel, GiftAuction};
pub use gift_collections::{GiftCollection, GiftCollectionEdit, ResaleGiftIter, ResaleOrder};
pub use group_calls::{CallMember, CallMemberIter, GroupCall, GroupCallRef};
pub use invites::{InviteAdmin, InviteLink, InviteLinkIter, InviteLinkSettings, Joiner, JoinerIter, Revoked};
pub use media::{AudioInfo, PaidMedia, PaidMediaItem, VideoInfo};
pub use message_extras::{MessageEffect, PostSearchLimits, SavedGif};
pub use message_tools::{AdminLogEvent, AdminLogIter, Discussion, MessageViews, WebApp, WebAppOptions};
pub use messages::{InputMessage, Message, MessageIter};
pub use music::{Song, SongIter};
pub use notifications::{NotifyScope, NotifySettings, Sound, TopPeerCategory, TopPeers};
pub use payment_forms::{GiftCode, PaymentCredentials, PaymentForm, PaymentReceipt, PaymentResult, ValidatedOrderInfo};
pub use payments::{
    Gift, GiftOptions, GiftRef, InvoiceRef, NewInvoice, OrderInfo, SavedGift, SavedGiftIter, ShippingAddress,
    ShippingOption, StarsAmount, StarsTransaction, TransactionIter, TransactionPeer, UniqueGift, STARS,
};
pub use polls::{AnswerVotes, NewPoll, PollResults, Reaction, ReactionCount};
pub use privacy::{PrivacyKey, PrivacyRule};
pub use profile::{Birthday, EmojiStatus, ProfileColor};
pub use start::{SignInPrompt, Terminal};
pub use stats::{
    ChannelStats, GroupStats, PostInteractions, PostStats, PublicForward, PublicForwardIter, StatsGraph, StatsValue,
    TopAdmin, TopPoster,
};
pub use stickers::{FoundStickers, NewSticker, Sticker, StickerSet, StickerSetKind};
pub use stories::{
    ChatStories, NewStory, Story, StoryEdit, StoryFeed, StoryIter, StoryPrivacy, StoryViewer, StoryViewerIter,
};
pub use story_tools::StoryViews;
pub use topics::{Topic, TopicEdit, TopicIter};

use crate::connection::{create_auth_key, Connector};
use crate::peers::{CachedPeer, ChatFlags, PeerCache, PeerId};
use crate::sender::{self, ConnectionEvent, Keying, RawUpdate, SenderHandle, TempKeys};
use crate::storage::Storage;
use crate::updates::{Action, MessageBox, Recovery, Update, UpdateState};
use crate::{dc, Error, SessionData};

/// How many times one request is sent before its error is returned, counting
/// the tries that flood waits, data centre changes and lost connections cost.
const MAX_ATTEMPTS: usize = 5;
/// How many updates wait to be read before new ones are dropped.
const UPDATE_QUEUE: usize = 4096;
/// How many connection events wait for a slow listener before the oldest
/// are dropped.
const CONNECTION_EVENTS: usize = 64;

/// What a [`Client`] needs to know to connect.
#[derive(Clone)]
pub struct Config {
    /// The application's id, from <https://my.telegram.org>.
    pub api_id: i32,
    /// The application's hash, from the same place. Login needs it.
    pub api_hash: String,
    /// What the account's list of devices shows for this client.
    pub device_model: String,
    pub system_version: String,
    pub app_version: String,
    pub system_lang_code: String,
    pub lang_pack: String,
    pub lang_code: String,
    /// Whether to use Telegram's test servers, which hold separate accounts.
    pub test_mode: bool,
    /// The data centre that a new session starts on. A session that has
    /// connected before goes back to where it was.
    pub dc_id: i32,
    pub transport: TransportKind,
    /// Hides the TCP framing behind obfuscation, for networks that block
    /// Telegram by how its connections start. Not with the full framing.
    pub obfuscate: bool,
    /// A proxy to connect through. See [`proxy`](crate::proxy).
    pub proxy: Option<crate::proxy::Proxy>,
    /// A request that the server asks to make again after a wait no longer
    /// than this is made again after the wait. Longer waits are returned as errors.
    pub flood_sleep_threshold: Duration,
    /// Whether to connect to Telegram's data centres over IPv6, at their
    /// built-in IPv6 addresses. [`dc_addresses`](Self::dc_addresses) still
    /// come first.
    pub ipv6: bool,
    /// How long a connection may take to open, and each step of the key exchange.
    pub connect_timeout: Duration,
    /// How often a TCP connection is checked with a ping. A connection
    /// whose ping has no answer by the next one is opened again.
    pub ping_interval: Duration,
    /// Addresses to use in place of the built-in ones, by data centre. Over
    /// HTTPS ([`TransportKind::Http`]), requests go to `http://address/api`
    /// instead, which Telegram serves too: MTProto's own encryption
    /// covers them.
    pub dc_addresses: HashMap<i32, SocketAddr>,
    /// Whether [`Client::next_update`] starts with what happened since the
    /// session's saved update state, as when the program was not running.
    /// Without it, updates start from now.
    pub catch_up: bool,
    /// How often a client from [`Client::connect_with`] saves its session
    /// to its storage, when something changed. Zero saves only on
    /// [`Client::save`].
    pub save_interval: Duration,
    /// Whether big, popular files may come from Telegram's CDN data centres
    /// when the server offers. Not over HTTPS, which the CDNs don't serve.
    pub cdn_downloads: bool,
    /// Perfect forward secrecy: when set, each connection's traffic goes
    /// under a temporary key that the server forgets after this long,
    /// bound to the permanent key, and the next one replaces it before
    /// then. The permanent key then only binds them, so a copy of it that
    /// leaks later can't read what they carried. A day is usual. Temporary
    /// keys are not saved with the session. Not for CDN connections.
    pub pfs: Option<Duration>,
    /// With [`pfs`](Self::pfs): once the next temporary key is ready, how
    /// long traffic stays under the last one for the answers of requests
    /// sent under it. Those still unanswered then go again under the new
    /// key.
    pub pfs_switch_wait: Duration,
    /// The data centres' public RSA keys, for servers that are not
    /// Telegram's. `None` uses Telegram's own.
    pub server_keys: Option<Vec<tg_crypto::rsa::PublicKey>>,
    /// How many times a request is made again after an error that may
    /// pass (the server's own errors, from 500 up, and its `-503` timeout;
    /// a request without an answer in time; a connection that can't be
    /// opened again), waiting [`retry_delay`](Self::retry_delay) before each
    /// time. Kurigram makes three. Messages carry random ids, so that one
    /// sent again is not sent twice.
    pub server_error_retries: u32,
    pub retry_delay: Duration,
    /// How long a request may wait for its answer before it fails with
    /// [`Error::TimedOut`]; `None` waits as long as it takes.
    pub request_timeout: Option<Duration>,
    /// How many file downloads and uploads may run at once (each with its
    /// parts in parallel); those over it wait their turn. `None` has no
    /// limit.
    pub max_concurrent_transmissions: Option<usize>,
    /// Extra parameters for `initConnection`, as Kurigram's
    /// `init_connection_params`, such as `{"tz_offset": 3600}`.
    pub init_params: Option<enums::JSONValue>,
    /// How a `&str` or `String` sent as a message is read for formatting,
    /// as Kurigram's `parse_mode`; `None` sends it as it is. Messages made
    /// with [`InputMessage::text`], `html` or `markdown` keep their own.
    pub parse_mode: Option<crate::text::ParseMode>,
    /// Sends every message without a link preview, as Kurigram's
    /// `link_preview_options` with previews off.
    pub no_webpage: bool,
    /// How many messages the client keeps as it last saw them, as
    /// Kurigram's `max_message_cache_size` (1000 by default; 0 keeps
    /// none): see [`Client::cached_message`] and [`Client::replied_message`].
    pub message_cache_size: usize,
    /// The platform that bots' web apps are opened for, as Kurigram's
    /// `client_platform`: `android` (the default), `ios`, `tdesktop`,
    /// `macos`, `web` and so on. Web apps may change how they look by it.
    pub platform: String,
    /// Asks the server to send no updates, as Kurigram's `no_updates`:
    /// each request goes inside `invokeWithoutUpdates`, and
    /// [`Client::next_update`] only has those in the answers to requests.
    /// For programs that only make requests.
    pub no_updates: bool,
}

impl Config {
    pub fn new(api_id: i32, api_hash: impl Into<String>) -> Self {
        Self {
            api_id,
            api_hash: api_hash.into(),
            device_model: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            system_version: std::env::consts::OS.to_owned(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            system_lang_code: "en".to_owned(),
            lang_pack: String::new(),
            lang_code: "en".to_owned(),
            test_mode: false,
            dc_id: dc::DEFAULT_DC,
            transport: TransportKind::default(),
            obfuscate: false,
            proxy: None,
            flood_sleep_threshold: Duration::from_secs(10),
            ipv6: false,
            connect_timeout: Duration::from_secs(15),
            ping_interval: Duration::from_secs(60),
            dc_addresses: HashMap::new(),
            catch_up: false,
            save_interval: Duration::from_secs(10),
            cdn_downloads: true,
            pfs: None,
            pfs_switch_wait: Duration::from_secs(10),
            server_keys: None,
            server_error_retries: 0,
            retry_delay: Duration::from_secs(1),
            request_timeout: None,
            max_concurrent_transmissions: None,
            init_params: None,
            parse_mode: None,
            no_webpage: false,
            message_cache_size: 1000,
            platform: "android".to_owned(),
            no_updates: false,
        }
    }

    /// The start of `invokeWithLayer(initConnection(query))`: everything
    /// before the query, which is the last field of both.
    fn init_prefix(&self) -> Arc<[u8]> {
        /// Stands where the query goes, and writes nothing.
        struct NoQuery;
        impl Serializable for NoQuery {
            fn serialize(&self, _: &mut Vec<u8>) {}
        }

        functions::InvokeWithLayer {
            layer: tg_tl::LAYER,
            query: functions::InitConnection {
                api_id: self.api_id,
                device_model: self.device_model.clone(),
                system_version: self.system_version.clone(),
                app_version: self.app_version.clone(),
                system_lang_code: self.system_lang_code.clone(),
                lang_pack: self.lang_pack.clone(),
                lang_code: self.lang_code.clone(),
                // Telegram wants to know which MTProxy a client came through.
                proxy: match &self.proxy {
                    Some(proxy @ crate::proxy::Proxy::MtProxy { .. }) => {
                        let (address, port) = proxy.address().rsplit_once(':').unwrap_or((proxy.address(), "443"));
                        Some(
                            tg_tl::types::InputClientProxy {
                                address: address.trim_start_matches('[').trim_end_matches(']').to_owned(),
                                port: port.parse().unwrap_or(443),
                            }
                            .into(),
                        )
                    }
                    _ => None,
                },
                params: self.init_params.clone(),
                query: NoQuery,
            },
        }
        .to_bytes()
        .into()
    }
}

impl fmt::Debug for Config {
    /// Leaves the application's hash out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("api_id", &self.api_id)
            .field("device_model", &self.device_model)
            .field("system_version", &self.system_version)
            .field("app_version", &self.app_version)
            .field("system_lang_code", &self.system_lang_code)
            .field("lang_pack", &self.lang_pack)
            .field("lang_code", &self.lang_code)
            .field("test_mode", &self.test_mode)
            .field("dc_id", &self.dc_id)
            .field("transport", &self.transport)
            .field("obfuscate", &self.obfuscate)
            .field("proxy", &self.proxy)
            .field("flood_sleep_threshold", &self.flood_sleep_threshold)
            .field("ipv6", &self.ipv6)
            .field("connect_timeout", &self.connect_timeout)
            .field("ping_interval", &self.ping_interval)
            .field("dc_addresses", &self.dc_addresses)
            .field("catch_up", &self.catch_up)
            .field("pfs", &self.pfs)
            .field("pfs_switch_wait", &self.pfs_switch_wait)
            .field("server_error_retries", &self.server_error_retries)
            .field("retry_delay", &self.retry_delay)
            .field("request_timeout", &self.request_timeout)
            .field("max_concurrent_transmissions", &self.max_concurrent_transmissions)
            .field("init_params", &self.init_params)
            .field("parse_mode", &self.parse_mode)
            .field("no_webpage", &self.no_webpage)
            .field("message_cache_size", &self.message_cache_size)
            .field("platform", &self.platform)
            .field("no_updates", &self.no_updates)
            .finish_non_exhaustive()
    }
}

/// A connection to Telegram as one session.
///
/// Cloning is cheap, and every clone uses the same connection. Requests can
/// be made from many tasks at once. The connection closes when the last
/// clone is dropped.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
    /// The business connection that this clone's requests go through.
    business: Option<Arc<business::Target>>,
    /// The takeout session that this clone's requests go through.
    takeout: Option<i64>,
}

struct Inner {
    config: Config,
    connector: Connector,
    init_prefix: Arc<[u8]>,
    state: Mutex<State>,
    updates_tx: mpsc::Sender<RawUpdate>,
    connections: tokio::sync::broadcast::Sender<ConnectionEvent>,
    updates: Mutex<Updates>,
    /// Set when the account changes, so that [`Client::next_update`] starts over.
    restart_updates: AtomicBool,
    /// Gaps to look for, from [`Client::recover_gaps`].
    recovery: std::sync::Mutex<Recovery>,
    /// Wakes [`Client::next_update`] when there is something to recover or
    /// the updates start over.
    updates_wake: tokio::sync::Notify,
    /// What is known about users, groups and channels. Held only briefly,
    /// never across an `await`.
    peers: std::sync::Mutex<PeerCache>,
    /// Where the session is kept, for a client from `connect_with`.
    storage: std::sync::OnceLock<Arc<dyn Storage>>,
    /// The session as last saved, to save only when it changed.
    saved: Mutex<Option<SessionData>>,
    /// The CDN data centres' keys and addresses, once asked for.
    cdn: Mutex<Cdn>,
    /// The data centre of each business connection seen, by its id.
    business_dcs: std::sync::Mutex<HashMap<String, i32>>,
    /// Turns for file transfers, with [`Config::max_concurrent_transmissions`].
    transfers: Option<Arc<tokio::sync::Semaphore>>,
    /// The messages seen last.
    messages: std::sync::Mutex<message_cache::MessageCache>,
}

/// What it takes to connect to a CDN data centre.
#[derive(Default)]
struct Cdn {
    keys: Option<Vec<tg_crypto::rsa::PublicKey>>,
    addresses: Option<HashMap<i32, SocketAddr>>,
}

/// What [`Client::next_update`] works with.
struct Updates {
    raw: mpsc::Receiver<RawUpdate>,
    mbox: MessageBox,
    started: bool,
}

struct State {
    session: SessionData,
    /// The data centre that requests go to.
    dc_id: i32,
    sender: Option<SenderHandle>,
    /// Connections to other data centres, for files that live there.
    others: HashMap<i32, SenderHandle>,
}

impl Client {
    /// Connects to the session's data centre, or to the configuration's for
    /// a new session, and creates an authorization key if there is none.
    ///
    /// Save [`session`](Self::session) afterwards to come back as the same session.
    pub async fn connect(config: Config, mut session: SessionData) -> Result<Self, Error> {
        if session.auth_keys.is_empty() {
            session.test_mode = config.test_mode;
        } else if session.test_mode != config.test_mode {
            return Err(Error::SessionModeMismatch);
        }
        let connector = Connector::new(
            config.transport,
            config.obfuscate,
            config.proxy.clone(),
            config.test_mode,
            config.ipv6,
            config.connect_timeout,
            config.dc_addresses.clone(),
        )?;
        let dc_id = session.dc_id.unwrap_or(config.dc_id);
        session.dc_id = Some(dc_id);
        let (updates_tx, updates_rx) = mpsc::channel(UPDATE_QUEUE);
        let mut peers = PeerCache::new();
        for peer in std::mem::take(&mut session.peers) {
            peers.insert(peer);
        }
        let message_cache_size = config.message_cache_size;
        let transfers = config
            .max_concurrent_transmissions
            .map(|limit| Arc::new(tokio::sync::Semaphore::new(limit.max(1))));
        let client = Self {
            inner: Arc::new(Inner {
                peers: std::sync::Mutex::new(peers),
                init_prefix: config.init_prefix(),
                config,
                connector,
                state: Mutex::new(State {
                    session,
                    dc_id,
                    sender: None,
                    others: HashMap::new(),
                }),
                updates_tx,
                connections: tokio::sync::broadcast::channel(CONNECTION_EVENTS).0,
                updates: Mutex::new(Updates {
                    raw: updates_rx,
                    mbox: MessageBox::new(std::time::Instant::now()),
                    started: false,
                }),
                restart_updates: AtomicBool::new(false),
                recovery: std::sync::Mutex::default(),
                updates_wake: tokio::sync::Notify::new(),
                storage: std::sync::OnceLock::new(),
                saved: Mutex::new(None),
                cdn: Mutex::new(Cdn::default()),
                business_dcs: std::sync::Mutex::new(HashMap::new()),
                transfers,
                messages: std::sync::Mutex::new(message_cache::MessageCache::new(message_cache_size)),
            }),
            business: None,
            takeout: None,
        };
        client.sender().await?;
        Ok(client)
    }

    /// [`connect`](Self::connect)s with the session from `storage`, and
    /// keeps it there: every [`Config::save_interval`] when something
    /// changed, and on [`save`](Self::save). See [`storage`](crate::storage).
    pub async fn connect_with(config: Config, storage: Arc<dyn Storage>) -> Result<Self, Error> {
        let loading = storage.clone();
        let session = tokio::task::spawn_blocking(move || loading.load())
            .await
            .map_err(|_| Error::Unexpected("loading the session panicked"))?
            .map_err(Error::Storage)?;
        let interval = config.save_interval;
        let client = Self::connect(config, session.clone()).await?;
        *client.inner.saved.lock().await = Some(session);
        let _ = client.inner.storage.set(storage);
        // A new key may have been made: keep it before anything else.
        client.save_if_changed().await?;
        if !interval.is_zero() {
            let weak = Arc::downgrade(&client.inner);
            tokio::spawn(async move {
                loop {
                    sleep(interval).await;
                    let Some(inner) = weak.upgrade() else { break };
                    let client = Client {
                        inner,
                        business: None,
                        takeout: None,
                    };
                    if let Err(error) = client.save_if_changed().await {
                        eprintln!("tg-client: {error}");
                    }
                }
            });
        }
        Ok(client)
    }

    /// Saves the session to the storage that [`connect_with`](Self::connect_with)
    /// was given. Does nothing for a client from [`connect`](Self::connect).
    pub async fn save(&self) -> Result<(), Error> {
        self.save_session(true).await
    }

    async fn save_if_changed(&self) -> Result<(), Error> {
        self.save_session(false).await
    }

    async fn save_session(&self, always: bool) -> Result<(), Error> {
        let Some(storage) = self.inner.storage.get().cloned() else {
            return Ok(());
        };
        // One save at a time, so that an older one never lands last.
        let mut saved = self.inner.saved.lock().await;
        let mut session = self.session().await;
        session.peers.sort_by_key(|peer| peer.id.bot_api_id());
        if !always && saved.as_ref() == Some(&session) {
            return Ok(());
        }
        let copy = session.clone();
        tokio::task::spawn_blocking(move || storage.save(&copy))
            .await
            .map_err(|_| Error::Unexpected("saving the session panicked"))?
            .map_err(Error::Storage)?;
        *saved = Some(session);
        Ok(())
    }

    /// Runs a request and returns its result.
    ///
    /// A short flood wait is waited out, and a request that the server sends
    /// to another data centre is made again there. See [`Config::flood_sleep_threshold`].
    ///
    /// Every user and chat in the result goes into the peer cache, with its
    /// access hash, for later requests to name.
    pub async fn invoke<R: RemoteCall>(&self, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let result = self.invoke_serialized(request.to_bytes()).await?;
        let result = R::Return::from_bytes(&result)?;
        self.peers().extend_from(&result);
        Ok(result)
    }

    /// [`invoke`](Self::invoke) for a request that is already serialized.
    /// Returns the serialized result.
    pub async fn invoke_serialized(&self, body: Vec<u8>) -> Result<Vec<u8>, Error> {
        let body = match self.takeout {
            Some(id) => {
                let mut wrapped = Vec::with_capacity(12 + body.len());
                functions::InvokeWithTakeout::<functions::help::GetConfig>::CONSTRUCTOR_ID.serialize(&mut wrapped);
                id.serialize(&mut wrapped);
                wrapped.extend_from_slice(&body);
                wrapped
            }
            None => body,
        };
        match &self.business {
            // Boxed: the business path comes back here to sign in on its data centre.
            Some(target) => Box::pin(self.invoke_for_business(target, body)).await,
            None if self.inner.config.no_updates => {
                let mut wrapped = functions::InvokeWithoutUpdates::<functions::help::GetConfig>::CONSTRUCTOR_ID
                    .to_le_bytes()
                    .to_vec();
                wrapped.extend_from_slice(&body);
                self.invoke_serialized_here(wrapped, true).await
            }
            None => self.invoke_serialized_here(body, true).await,
        }
    }

    /// Runs a request on the data centre that requests go to; with
    /// `take_updates`, the updates in its answer are handled as updates.
    async fn invoke_serialized_here(&self, body: Vec<u8>, take_updates: bool) -> Result<Vec<u8>, Error> {
        let mut attempt = 0;
        let mut retries = 0;
        loop {
            let (sender, dc_id) = match self.sender().await {
                Ok(found) => found,
                Err(error) if self.retry(&error, &mut retries) => {
                    sleep(self.inner.config.retry_delay).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let error = match self.send(&sender, body.clone()).await {
                Ok(result) => {
                    if take_updates {
                        self.take_updates_from(&result);
                    }
                    return Ok(result);
                }
                Err(error) if self.retry(&error, &mut retries) => {
                    sleep(self.inner.config.retry_delay).await;
                    continue;
                }
                Err(error) => error,
            };
            attempt += 1;
            if attempt == MAX_ATTEMPTS {
                return Err(error);
            }
            match &error {
                Error::Rpc(rpc) => {
                    if let Some(wait) = rpc
                        .wait()
                        .filter(|wait| *wait <= self.inner.config.flood_sleep_threshold)
                    {
                        sleep(wait).await;
                    } else if let Some(to) = rpc.migrate_to() {
                        self.migrate(dc_id, to).await?;
                    } else if !rpc.is("CONNECTION_NOT_INITED") && !rpc.is("AUTH_KEY_PERM_EMPTY") {
                        return Err(error);
                    }
                    // Otherwise the connection says which application this
                    // is, or binds a new temporary key, and the request goes again.
                }
                _ => return Err(error),
            }
        }
    }

    /// Connections to data centres opening and breaking, from now on. A
    /// listener that falls behind misses the oldest events.
    pub fn connection_events(&self) -> tokio::sync::broadcast::Receiver<ConnectionEvent> {
        self.inner.connections.subscribe()
    }

    /// Waits for the next update, in order.
    ///
    /// Updates are numbered, and one that arrives out of order waits for
    /// those before it. When they don't come, or the server says that
    /// updates were lost, this fetches the missed ones from the server
    /// before it goes on. With [`Config::catch_up`], it starts with what
    /// happened since the session last ran.
    ///
    /// Until the session is signed in, updates come as they arrive. Updates
    /// that nobody reads are dropped once a few thousand are waiting, and
    /// fetched again later.
    ///
    /// An error is from fetching missed updates. The next call tries again.
    pub async fn next_update(&self) -> Result<Update, Error> {
        let mut guard = self.inner.updates.lock().await;
        let updates = &mut *guard;
        loop {
            if self.inner.restart_updates.swap(false, Ordering::SeqCst) || !updates.started {
                self.start_updates(&mut updates.mbox).await?;
                updates.started = true;
            }
            let recovery = std::mem::take(&mut *self.inner.recovery.lock().expect("never poisoned"));
            if !recovery.is_empty() {
                updates.mbox.recover(&recovery);
            }
            if let Some(update) = updates.mbox.pop() {
                self.inner
                    .messages
                    .lock()
                    .expect("never poisoned")
                    .take_from(std::slice::from_ref(&update.update));
                let mut peers = self.peers();
                peers.extend_from(&*update.users);
                peers.extend_from(&*update.chats);
                return Ok(update);
            }
            let bot = self.inner.state.lock().await.session.bot;
            let action = {
                let peers = self.peers();
                updates
                    .mbox
                    .next_action(std::time::Instant::now(), bot, &|id| peers.channel_hash(id))
            };
            match action {
                Action::GetDifference(request) => {
                    let difference = self.invoke(&request).await?;
                    updates.mbox.apply_difference(difference, std::time::Instant::now());
                    self.save_update_state(&updates.mbox).await;
                }
                Action::GetChannelDifference(id, request) => {
                    match self.invoke(&request).await {
                        Ok(difference) => {
                            updates
                                .mbox
                                .apply_channel_difference(id, difference, std::time::Instant::now())
                        }
                        // The channel is gone or private, or banned this account.
                        Err(Error::Rpc(error)) if error.code == 400 || error.code == 403 => {
                            updates.mbox.forget_channel(id)
                        }
                        Err(error) => return Err(error),
                    }
                    self.save_update_state(&updates.mbox).await;
                }
                Action::Wait(deadline) => {
                    let deadline = deadline.map(tokio::time::Instant::from_std);
                    tokio::select! {
                        raw = updates.raw.recv() => {
                            match raw.expect("the client holds a sender") {
                                RawUpdate::Updates(raw) => updates.mbox.process(*raw, std::time::Instant::now()),
                                RawUpdate::NewSession => updates.mbox.new_session(),
                            }
                            self.save_update_state(&updates.mbox).await;
                        }
                        _ = sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now)), if deadline.is_some() => {}
                        () = self.inner.updates_wake.notified() => {}
                    }
                }
            }
        }
    }

    /// Sets the starting point of the updates: the saved state when
    /// catching up, or the server's current state.
    async fn start_updates(&self, mbox: &mut MessageBox) -> Result<(), Error> {
        let (user_id, saved) = {
            let state = self.inner.state.lock().await;
            (state.session.user_id, state.session.updates.clone())
        };
        mbox.set_self_id(user_id);
        if user_id.is_none() || self.inner.config.no_updates {
            mbox.stop_tracking();
            return Ok(());
        }
        let now = std::time::Instant::now();
        match saved {
            Some(saved) if self.inner.config.catch_up => mbox.set_state(saved, true, now),
            _ => match self.invoke(&functions::updates::GetState {}).await {
                Ok(enums::updates::State::State(state)) => {
                    let state = UpdateState {
                        pts: state.pts,
                        qts: state.qts,
                        date: state.date,
                        seq: state.seq,
                        channels: Default::default(),
                    };
                    mbox.set_state(state, false, now);
                }
                // Signed out from somewhere else.
                Err(Error::Rpc(error)) if error.code == 401 => mbox.stop_tracking(),
                Err(error) => return Err(error),
            },
        }
        self.save_update_state(mbox).await;
        Ok(())
    }

    async fn save_update_state(&self, mbox: &MessageBox) {
        if let Some(state) = mbox.state() {
            self.inner.state.lock().await.session.updates = Some(state.clone());
        }
    }

    /// A request's result that is an `Updates` goes in order with the rest,
    /// since it takes up numbers in the same sequences.
    fn take_updates_from(&self, result: &[u8]) {
        let Some(id) = result.get(..4) else {
            return;
        };
        let id = u32::from_le_bytes(id.try_into().expect("four bytes"));
        let is_updates = [
            tg_tl::types::UpdatesTooLong::CONSTRUCTOR_ID,
            tg_tl::types::UpdateShortMessage::CONSTRUCTOR_ID,
            tg_tl::types::UpdateShortChatMessage::CONSTRUCTOR_ID,
            tg_tl::types::UpdateShort::CONSTRUCTOR_ID,
            tg_tl::types::UpdatesCombined::CONSTRUCTOR_ID,
            tg_tl::types::Updates::CONSTRUCTOR_ID,
            tg_tl::types::UpdateShortSentMessage::CONSTRUCTOR_ID,
        ]
        .contains(&id);
        if is_updates {
            if let Ok(updates) = enums::Updates::from_bytes(result) {
                if self.business.is_none() {
                    self.inner
                        .messages
                        .lock()
                        .expect("never poisoned")
                        .take_from(message_cache::updates_in(&updates));
                }
                let _ = self.inner.updates_tx.try_send(RawUpdate::Updates(Box::new(updates)));
            }
        }
    }

    /// An update that this client made up from a request's answer, such as
    /// a deletion's place in the sequence, to go in order with the rest.
    pub(crate) fn feed_update(&self, update: enums::Update, date: i32) {
        if self.business.is_some() {
            // The business account's updates, not this one's.
            return;
        }
        let short = tg_tl::types::UpdateShort { update, date }.into();
        let _ = self.inner.updates_tx.try_send(RawUpdate::Updates(Box::new(short)));
    }

    /// Updates that came inside a request's answer rather than as it,
    /// such as those of `messages.invitedUsers`.
    pub(crate) fn feed_updates(&self, updates: enums::Updates) {
        if self.business.is_some() {
            return;
        }
        let _ = self.inner.updates_tx.try_send(RawUpdate::Updates(Box::new(updates)));
    }

    /// Waits for a file transfer's turn, when their number is limited.
    pub(crate) async fn transfer_turn(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        let transfers = self.inner.transfers.clone()?;
        Some(transfers.acquire_owned().await.expect("never closed"))
    }

    /// The account changed: updates start over.
    pub(crate) fn restart_updates(&self) {
        self.inner.restart_updates.store(true, Ordering::SeqCst);
        self.inner.updates_wake.notify_one();
    }

    /// Asks the server for the updates that may have been missed, as
    /// Kurigram's `recover_gaps` does: those outside channels and those of
    /// every channel whose place in its updates is known. They come through
    /// [`next_update`](Self::next_update) as any others, and the place in
    /// the updates moves on past them.
    ///
    /// Gaps are filled without this when they are noticed; this is for
    /// those that leave no sign, as when updates stopped coming for a
    /// while. Before the place in the updates is known, as before signing
    /// in, it does nothing.
    pub fn recover_gaps(&self) {
        let mut recovery = self.inner.recovery.lock().expect("never poisoned");
        recovery.common = true;
        recovery.all_channels = true;
        drop(recovery);
        self.inner.updates_wake.notify_one();
    }

    /// [`recover_gaps`](Self::recover_gaps) for some chats only: a channel
    /// (or supergroup) asks for its own updates, and a user or basic group
    /// for those outside channels, which they share.
    pub fn recover_gaps_in(&self, chats: &[PeerId]) {
        let mut recovery = self.inner.recovery.lock().expect("never poisoned");
        for chat in chats {
            recovery.add(*chat);
        }
        drop(recovery);
        self.inner.updates_wake.notify_one();
    }

    /// The data centre that requests go to.
    pub async fn dc_id(&self) -> i32 {
        self.inner.state.lock().await.dc_id
    }

    /// The session as it is now, to save. It changes when a key is created
    /// and when the session moves to another data centre.
    pub async fn session(&self) -> SessionData {
        let mut session = self.inner.state.lock().await.session.clone();
        session.peers = self.peers().iter().cloned().collect();
        session
    }

    /// The session as a session string, which Pyrogram and Kurigram read
    /// too. See [`SessionData::to_session_string`]: whoever has it can act
    /// as the account. `None` before the client has signed in.
    pub async fn export_session_string(&self) -> Option<String> {
        self.inner
            .state
            .lock()
            .await
            .session
            .to_session_string(self.inner.config.api_id)
    }

    /// The peer cache. Don't hold it across an `await`.
    pub(crate) fn peers(&self) -> std::sync::MutexGuard<'_, PeerCache> {
        // A panic while the cache was held leaves it whole: each change is one insert.
        self.inner.peers.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What the peer cache holds about a peer.
    pub fn cached_peer(&self, id: PeerId) -> Option<CachedPeer> {
        self.peers().get(id).cloned()
    }

    /// What the last full copy of a group or channel that this client saw
    /// said about it: whether this account made it or is an admin, and
    /// whether it is a forum. Kept only while the client runs.
    pub fn chat_flags(&self, chat: PeerId) -> Option<ChatFlags> {
        self.peers().chat_flags(chat)
    }

    /// A peer as requests name it, from the peer cache. The signed-in
    /// account itself is `inputPeerSelf`.
    ///
    /// A user or channel seen only in part, as authors in large groups can
    /// be, is named through the last message it was seen in. One that this
    /// client has never been sent has no known access hash, and is
    /// [`Error::PeerNotCached`]: find it first, such as
    /// with [`resolve_username`](Self::resolve_username) or by listing dialogs.
    pub async fn input_peer(&self, id: PeerId) -> Result<enums::InputPeer, Error> {
        if Some(id) == self.inner.state.lock().await.session.user_id.map(PeerId::User) {
            return Ok(enums::InputPeer::InputPeerSelf);
        }
        self.peers().input_peer(id).ok_or(Error::PeerNotCached(id))
    }

    /// Finds a user, group or channel by username, with or without `@`.
    /// Asks the server only when the cache doesn't know it. `None` when
    /// nobody has the username.
    pub async fn resolve_username(&self, username: &str) -> Result<Option<CachedPeer>, Error> {
        let username = username.trim_start_matches('@');
        if let Some(peer) = self.peers().by_username(username).filter(|peer| !peer.min) {
            return Ok(Some(peer.clone()));
        }
        let request = functions::contacts::ResolveUsername {
            username: username.to_owned(),
            referer: None,
        };
        match self.invoke(&request).await {
            Ok(enums::contacts::ResolvedPeer::ResolvedPeer(resolved)) => {
                Ok(self.cached_peer(PeerId::from_peer(&resolved.peer)))
            }
            Err(Error::Rpc(error)) if error.is("USERNAME_NOT_OCCUPIED") || error.is("USERNAME_INVALID") => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Finds a user by phone number. Asks the server only when the cache
    /// doesn't know it. `None` when the number has no account, or its owner
    /// doesn't let others find them by it.
    pub async fn resolve_phone(&self, phone: &str) -> Result<Option<CachedPeer>, Error> {
        if let Some(peer) = self.peers().by_phone(phone).filter(|peer| !peer.min) {
            return Ok(Some(peer.clone()));
        }
        let phone: String = phone.chars().filter(char::is_ascii_digit).collect();
        match self.invoke(&functions::contacts::ResolvePhone { phone }).await {
            Ok(enums::contacts::ResolvedPeer::ResolvedPeer(resolved)) => {
                Ok(self.cached_peer(PeerId::from_peer(&resolved.peer)))
            }
            Err(Error::Rpc(error)) if error.is("PHONE_NOT_OCCUPIED") || error.is("PHONE_NUMBER_INVALID") => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The signed-in account.
    pub async fn get_me(&self) -> Result<enums::User, Error> {
        let request = functions::users::GetUsers {
            id: vec![enums::InputUser::InputUserSelf],
        };
        self.invoke(&request)
            .await?
            .into_iter()
            .next()
            .ok_or(Error::Unexpected("no user in the answer to users.getUsers"))
    }

    /// Closes the connection. The next request opens it again.
    pub async fn disconnect(&self) {
        let mut state = self.inner.state.lock().await;
        state.sender = None;
        state.others.clear();
    }

    /// Closes the connection and opens it again at once, as Kurigram's
    /// `restart` does: for a connection that seems stuck.
    pub async fn reconnect(&self) -> Result<(), Error> {
        self.disconnect().await;
        self.ping().await.map(drop)
    }

    /// Runs a request on a given data centre, such as the one that holds a
    /// file. A connection there is opened on first use, with a key of its
    /// own, and signed in as the same account by copying the authorization
    /// over (`auth.exportAuthorization`, then `auth.importAuthorization`).
    pub async fn invoke_in_dc<R: RemoteCall>(&self, dc_id: i32, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        if dc_id == self.dc_id().await {
            return self.invoke(request).await;
        }
        let result = self.invoke_serialized_in_dc(dc_id, request.to_bytes()).await?;
        let result = R::Return::from_bytes(&result)?;
        self.peers().extend_from(&result);
        Ok(result)
    }

    async fn invoke_serialized_in_dc(&self, dc_id: i32, body: Vec<u8>) -> Result<Vec<u8>, Error> {
        let mut imported = false;
        let mut attempt = 0;
        let mut retries = 0;
        loop {
            let sender = match self.other_sender(dc_id).await {
                Ok(sender) => sender,
                Err(error) if self.retry(&error, &mut retries) => {
                    sleep(self.inner.config.retry_delay).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let error = match self.send(&sender, body.clone()).await {
                Ok(result) => return Ok(result),
                Err(error) if self.retry(&error, &mut retries) => {
                    sleep(self.inner.config.retry_delay).await;
                    continue;
                }
                Err(error) => error,
            };
            attempt += 1;
            if attempt == MAX_ATTEMPTS {
                return Err(error);
            }
            let Error::Rpc(rpc) = &error else {
                return Err(error);
            };
            let signed_in = self.inner.state.lock().await.session.user_id.is_some();
            if rpc.code == 401 && signed_in && !imported {
                // This key isn't signed in there yet.
                self.import_authorization(dc_id, &sender).await?;
                imported = true;
            } else if let Some(wait) = rpc
                .wait()
                .filter(|wait| *wait <= self.inner.config.flood_sleep_threshold)
            {
                sleep(wait).await;
            } else if !rpc.is("CONNECTION_NOT_INITED") && !rpc.is("AUTH_KEY_PERM_EMPTY") {
                return Err(error);
            }
        }
    }

    /// Sends a request on a connection, within the request timeout.
    async fn send(&self, sender: &SenderHandle, body: Vec<u8>) -> Result<Vec<u8>, Error> {
        match self.inner.config.request_timeout {
            Some(limit) => tokio::time::timeout(limit, sender.invoke(body, true))
                .await
                .unwrap_or(Err(Error::TimedOut)),
            None => sender.invoke(body, true).await,
        }
    }

    /// Whether to make a request again after this error: for errors that
    /// may pass, while retries are left. Counts the retry.
    fn retry(&self, error: &Error, retries: &mut u32) -> bool {
        let passing = match error {
            Error::Rpc(rpc) => rpc.code >= 500 || rpc.code == -503,
            Error::TimedOut | Error::Disconnected { .. } | Error::Io(_) => true,
            _ => false,
        };
        if !passing || *retries >= self.inner.config.server_error_retries {
            return false;
        }
        *retries += 1;
        true
    }

    /// Signs the connection to another data centre in as this account.
    async fn import_authorization(&self, dc_id: i32, sender: &SenderHandle) -> Result<(), Error> {
        let enums::auth::ExportedAuthorization::ExportedAuthorization(exported) =
            self.invoke(&functions::auth::ExportAuthorization { dc_id }).await?;
        let request = functions::auth::ImportAuthorization {
            id: exported.id,
            bytes: exported.bytes,
        };
        sender.invoke(request.to_bytes(), true).await?;
        Ok(())
    }

    /// The connection to a data centre that is not the session's own.
    async fn other_sender(&self, dc_id: i32) -> Result<SenderHandle, Error> {
        let mut state = self.inner.state.lock().await;
        if let Some(sender) = state.others.get(&dc_id).filter(|sender| !sender.is_closed()) {
            return Ok(sender.clone());
        }
        let sender = self.open(&mut state, dc_id).await?;
        state.others.insert(dc_id, sender.clone());
        Ok(sender)
    }

    /// The task that holds the connection to the current data centre,
    /// started if there is none or the last one gave up.
    async fn sender(&self) -> Result<(SenderHandle, i32), Error> {
        let mut state = self.inner.state.lock().await;
        let dc_id = state.dc_id;
        if let Some(sender) = state.sender.as_ref().filter(|sender| !sender.is_closed()) {
            return Ok((sender.clone(), dc_id));
        }
        let sender = self.open(&mut state, dc_id).await?;
        state.sender = Some(sender.clone());
        Ok((sender, dc_id))
    }

    /// Moves the session from one data centre to another, unless another
    /// task already moved it.
    async fn migrate(&self, from: i32, to: i32) -> Result<(), Error> {
        let mut state = self.inner.state.lock().await;
        if state.dc_id != from {
            return Ok(());
        }
        let sender = match state.others.remove(&to).filter(|sender| !sender.is_closed()) {
            Some(sender) => sender,
            None => self.open(&mut state, to).await?,
        };
        state.dc_id = to;
        state.session.dc_id = Some(to);
        state.sender = Some(sender);
        Ok(())
    }

    /// The platform that web apps are opened for.
    pub(crate) fn platform(&self) -> String {
        self.inner.config.platform.clone()
    }

    /// Whether downloads may ask for files from a CDN.
    pub(crate) fn cdn_supported(&self) -> bool {
        self.inner.config.cdn_downloads && self.inner.config.transport != TransportKind::Http
    }

    /// Runs a request on a CDN data centre. Its connection has a key of its
    /// own, made with the CDN's public keys, and is never signed in.
    pub(crate) async fn invoke_in_cdn<R: RemoteCall>(&self, dc_id: i32, request: &R) -> Result<R::Return, Error> {
        let body = request.to_bytes();
        let mut attempt = 0;
        loop {
            attempt += 1;
            let sender = self.cdn_sender(dc_id).await?;
            let error = match sender.invoke(body.clone(), true).await {
                Ok(result) => return Ok(R::Return::from_bytes(&result)?),
                Err(error) => error,
            };
            match &error {
                Error::Rpc(rpc) if attempt < MAX_ATTEMPTS => {
                    match rpc
                        .wait()
                        .filter(|wait| *wait <= self.inner.config.flood_sleep_threshold)
                    {
                        Some(wait) => sleep(wait).await,
                        None => return Err(error),
                    }
                }
                _ => return Err(error),
            }
        }
    }

    async fn cdn_sender(&self, dc_id: i32) -> Result<SenderHandle, Error> {
        if let Some(sender) = self
            .inner
            .state
            .lock()
            .await
            .others
            .get(&dc_id)
            .filter(|s| !s.is_closed())
        {
            return Ok(sender.clone());
        }
        // Learnt first, since asking takes the connection that `open` holds.
        let has_key = self.inner.state.lock().await.session.auth_keys.contains_key(&dc_id);
        let keys = if has_key { None } else { Some(self.cdn_keys().await?) };
        let address = match self.inner.connector.addresses.get(&dc_id) {
            Some(address) => *address,
            None => self.cdn_address(dc_id).await?,
        };
        let mut state = self.inner.state.lock().await;
        if let Some(sender) = state.others.get(&dc_id).filter(|s| !s.is_closed()) {
            return Ok(sender.clone());
        }
        let sender = self
            .open_with(&mut state, dc_id, Some(address), keys.as_deref())
            .await?;
        state.others.insert(dc_id, sender.clone());
        Ok(sender)
    }

    async fn cdn_keys(&self) -> Result<Vec<tg_crypto::rsa::PublicKey>, Error> {
        if let Some(keys) = &self.inner.cdn.lock().await.keys {
            return Ok(keys.clone());
        }
        let enums::CdnConfig::CdnConfig(config) = self.invoke(&functions::help::GetCdnConfig {}).await?;
        let keys: Vec<_> = config
            .public_keys
            .iter()
            .filter_map(|enums::CdnPublicKey::CdnPublicKey(key)| tg_crypto::rsa::PublicKey::from_pem(&key.public_key))
            .collect();
        self.inner.cdn.lock().await.keys = Some(keys.clone());
        Ok(keys)
    }

    async fn cdn_address(&self, dc_id: i32) -> Result<SocketAddr, Error> {
        if let Some(address) = self
            .inner
            .cdn
            .lock()
            .await
            .addresses
            .as_ref()
            .and_then(|a| a.get(&dc_id))
        {
            return Ok(*address);
        }
        let enums::Config::Config(config) = self.invoke(&functions::help::GetConfig {}).await?;
        let mut addresses = HashMap::new();
        for enums::DcOption::DcOption(option) in &config.dc_options {
            if !option.cdn || option.ipv6 {
                continue;
            }
            if let (Ok(ip), Ok(port)) = (
                option.ip_address.parse::<std::net::IpAddr>(),
                u16::try_from(option.port),
            ) {
                addresses.entry(option.id).or_insert(SocketAddr::new(ip, port));
            }
        }
        let address = addresses.get(&dc_id).copied();
        self.inner.cdn.lock().await.addresses = Some(addresses);
        address.ok_or(Error::UnknownDc(dc_id))
    }

    /// Connects to a data centre, with the session's key for it or a new one.
    async fn open(&self, state: &mut State, dc_id: i32) -> Result<SenderHandle, Error> {
        self.open_with(state, dc_id, None, None).await
    }

    /// [`open`](Self::open), at a given address, and with other public keys
    /// for the key exchange than Telegram's own.
    async fn open_with(
        &self,
        state: &mut State,
        dc_id: i32,
        address: Option<SocketAddr>,
        keys: Option<&[tg_crypto::rsa::PublicKey]>,
    ) -> Result<SenderHandle, Error> {
        let inner = &self.inner;
        let mut conn = inner.connector.connect_at(dc_id, address).await?;
        let dc = dc::key_exchange_dc(dc_id, inner.config.test_mode);
        let step_timeout = inner.config.connect_timeout;
        let server_keys = keys.map(<[_]>::to_vec).or_else(|| inner.config.server_keys.clone());
        let mtp = match state.session.auth_keys.get(&dc_id) {
            // The salt and the clock's offset are not kept. The server
            // corrects both on the first message, which is then sent again.
            Some(key) => Mtp::new(AuthKey::from_bytes(*key), 0, 0),
            None => {
                let finished = create_auth_key(&mut conn, dc, server_keys.clone(), step_timeout, None).await?;
                state.session.auth_keys.insert(dc_id, finished.auth_key.to_bytes());
                Mtp::new(finished.auth_key, finished.first_salt, finished.time_offset)
            }
        };
        // A CDN binds no keys: it never knows the account.
        let keying = match inner.config.pfs.filter(|_| keys.is_none()) {
            Some(lifetime) => {
                let temp_keys = TempKeys {
                    perm_key: mtp.session().auth_key().clone(),
                    lifetime,
                    dc,
                    server_keys,
                    step_timeout,
                    switch_wait: inner.config.pfs_switch_wait,
                };
                let bound = temp_keys.create(&mut conn, None).await?;
                Keying::Temporary(Box::new((temp_keys, bound)))
            }
            None => Keying::Permanent(Box::new(mtp)),
        };
        Ok(sender::spawn(
            dc_id,
            inner.connector.clone(),
            conn,
            keying,
            inner.config.ping_interval,
            inner.init_prefix.clone(),
            sender::Outlets {
                updates: inner.updates_tx.clone(),
                connections: inner.connections.clone(),
            },
        ))
    }
}
