//! An async Telegram client.
//!
//! [`Client`] owns a connection to one data centre and runs requests on it:
//!
//! ```no_run
//! # async fn example() -> Result<(), tg_client::Error> {
//! use tg_client::{Client, Config, SessionData};
//! use tg_tl::functions;
//!
//! let config = Config::new(12345, "api hash");
//! let client = Client::connect(config, SessionData::default()).await?;
//! let config = client.invoke(&functions::help::GetConfig {}).await?;
//! # Ok(())
//! # }
//! ```
//!
//! It creates an authorization key when the session has none, tells the
//! server which application it is, waits out short flood waits, and follows
//! the server to another data centre when told to.
//!
//! It signs in as a bot or as a user, with a two-step verification password
//! when the account has one, and delivers updates in order, fetching the ones
//! that were missed. It downloads and uploads files, and sends, edits,
//! forwards, deletes, lists and searches messages, lists chats and their
//! members, runs groups and channels, and keeps contacts and the profile,
//! with formatting written as HTML or Markdown (see [`text`]). It reads and
//! writes the Bot API's file ids (see [`file_id`]), and runs handlers for
//! updates chosen by filters (see [`dispatcher`]).

mod client;
pub mod connection;
pub mod dc;
pub mod dispatcher;
mod errors;
mod events;
pub mod file_id;
pub mod filters;
pub mod keyboard;
pub mod peers;
pub mod proxy;
pub mod secret_chat;
mod sender;
pub use sender::ConnectionEvent;
mod session;
pub mod storage;
pub mod tdata;
pub mod text;
mod updates;

/// Waits until the program is asked to stop: Ctrl-C, or on Unix SIGTERM
/// too. For [`Dispatcher::run_until`](dispatcher::Dispatcher::run_until),
/// as Kurigram's `idle` is used.
pub async fn idle() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut terminate = signal(SignalKind::terminate()).expect("a SIGTERM handler");
        let mut interrupt = signal(SignalKind::interrupt()).expect("a SIGINT handler");
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

pub use client::call_emoji;
pub use client::ServerSalt;
pub use client::{file_key_of, media_of, SecretChats, SecretEvent, SecretFile};
pub use client::{login_token_of, AppUpdate, Country, DeepLinkInfo, LangPack, LangString, NearestDc, UserNote};
pub use client::{
    AcquiredGift, AdReportResult, AdminLogEvent, AdminLogIter, AdminRights, AnswerVotes, AuctionBid, AuctionRef,
    AuctionRound, AuctionState, AudioInfo, AwayMessage, AwaySchedule, BidLevel, Birthday, BoostIter, BoostStatus,
    BotInfo, BusinessChatLink, BusinessIntro, BusinessLocation, BusinessProfile, CallMember, CallMemberIter,
    CallbackAnswer, ChannelStats, ChatInfo, ChatStories, Checklist, ChecklistTask, Client, CommandScope, Config,
    ConnectedBot, Contact, Counterparty, Dialog, DialogIter, Discussion, Download, Draft, EmojiStatus,
    EphemeralMessage, EphemeralOptions, FeedItem, FeedIter, FeedPosition, FeedSettings, FileLocation, Folder,
    FolderLink, FolderLinkInfo, ForYou, Formatted, FoundStickers, FullChat, Gift, GiftAuction, GiftCode,
    GiftCollection, GiftCollectionEdit, GiftOptions, GiftRef, GiftValue, GreetingMessage, GroupCall, GroupCallRef,
    GroupStats, HiddenChannel, HiddenChannelIter, HighScore, InlineAnswer, InlineArticle, InlineResult, InlineResults,
    InputMessage, InterestCategory, InviteAdmin, InviteLink, InviteLinkIter, InviteLinkSettings, InvoiceRef,
    JoinRequestAnswer, Joiner, JoinerIter, Json, LoginToken, Member, MemberFilter, MemberIter, MemberStatus,
    MenuButton, Message, MessageEffect, MessageIter, MessageViews, MyBoost, NewChecklist, NewContact, NewInvoice,
    NewPoll, NewSticker, NewStory, NewWidget, Nft, NftIter, NotifyScope, NotifySettings, OnrampOrder, OrderInfo,
    OwnershipProof, PaidMedia, PaidMediaItem, PasswordSet, PasswordToken, PaymentCredentials, PaymentForm,
    PaymentReceipt, PaymentResult, PeerSettings, Permissions, PollResults, PostInteractions, PostSearchLimits,
    PostStats, PreparedTransfer, PrivacyKey, PrivacyRule, ProfileColor, ProofChallenge, PublicForward,
    PublicForwardIter, QrLogin, QuickReply, Reaction, ReactionCount, Recipients, ReportResult, ResaleGiftIter,
    ResaleOrder, ResolvedChatLink, Revoked, Rewrite, Rewritten, SavedDialog, SavedDialogIter, SavedGif, SavedGift,
    SavedGiftIter, SendAs, Session, ShippingAddress, ShippingOption, SignInError, SignInPrompt, SignUpToken, Song,
    SongIter, Sound, SponsoredMessage, SponsoredMessages, StarsAmount, StarsSubscription, StarsTransaction, StatsGraph,
    StatsValue, Sticker, StickerSet, StickerSetKind, Story, StoryEdit, StoryFeed, StoryIter, StoryPrivacy, StoryViewer,
    StoryViewerIter, StoryViews, SubscriptionIter, SuggestedPost, Takeout, TakeoutScope, Terminal, TermsOfService,
    ThemeBackdrop, Timezone, TonConnectRequest, Tone, ToneEdit, ToneRef, TopAdmin, TopPeerCategory, TopPeers,
    TopPoster, Topic, TopicEdit, TopicIter, TransactionIter, TransactionPeer, TransportKind, UniqueGift,
    UpgradePreview, UserStatus, ValidatedOrderInfo, VideoInfo, Wallet, WalletAddress, WalletReplacement, WalletState,
    WalletTransaction, WalletTransactionIter, WebApp, WebAppOptions, WorkHours, MINUTES_PER_WEEK, STARS,
};
pub use client::{
    AffiliateProgram, AttachMenuBot, BotApp, BotSettings, PopularBots, PreparedInline, PreparedMessage, PreviewInfo,
    PreviewMedia, UrlAuth, UrlAuthAnswer, UrlAuthTarget,
};
pub use client::{
    AlbumEdit, ContactPhoto, FoundStories, LatestStory, LiveStory, StoryAlbum, StoryInteraction, StoryInteractions,
    StorySearch,
};
pub use client::{
    ArchivedKind, AvailableReaction, EmojiGroup, EmojiGroupKind, EmojiKeywords, FeaturedSets, PaidReactionPrivacy,
    ReactionTag,
};
pub use client::{
    AutoSaveScope, BrowserSettings, DownloadPreset, EmailProof, EmailPurpose, EmailVerified, EmojiListKind, GiftThemes,
    Passkey, PassportForm, PasswordReset, PushDevice, ReportReason, SensitiveContent, SentEmail, SessionSettings,
    SimInfo, WebSignIn,
};
pub use client::{
    BankCard, Collectible, CollectibleInfo, ConnectedProgram, ConnectedPrograms, ContactRequirement, GiftDeposit,
    GiveawayInfo, ProgramOrder, ResaleGifts, ResaleQuery, SuggestedPrograms,
};
pub use client::{
    CalendarPeriod, ChatTheme, FactCheck, PeerReaction, PeerReactionIter, PollVote, PollVoteIter, SearchCalendar,
    SearchPosition, Transcription,
};
pub use client::{
    CallDonor, CallKey, CallProtocol, CallRef, HangUp, IncomingCall, JoinCall, NewConference, OutgoingCall,
    StreamChannel, StreamChunk, StreamPart,
};
pub use client::{
    CommunityLink, ContactToken, InactiveChat, LinkRequest, LinkRequests, MemberChats, MessageLink, Nearby,
    SavedPhoneContact, SponsoredPeer,
};
pub use client::{ImportKind, ReadMetric, RichCompose, ShareTheme, VoipModel};
pub use client::{SmsJob, SmsJobsEligibility, SmsJobsStatus};
pub use errors::{Error, RpcError};
pub use file_id::FileId;
pub use peers::{CachedPeer, ChatFlags, PeerCache, PeerId, PeerKind};
pub use session::SessionData;
pub use updates::{Update, UpdateState};

/// The examples in the README, compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
