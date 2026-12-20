//! Gift auctions, offers to buy unique gifts, and crafting gifts together.

use tg_tl::{enums, functions, types};

use super::messages::random_id;
use super::{Client, Gift, GiftOptions, GiftRef, SavedGiftIter, StarsAmount};
use crate::peers::PeerId;
use crate::{text, Error};

/// Which auction a request is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuctionRef {
    /// By the id of the gift it sells.
    Gift(i64),
    /// By its name in links.
    Slug(String),
}

impl AuctionRef {
    pub fn to_raw(&self) -> enums::InputStarGiftAuction {
        match self {
            Self::Gift(gift_id) => types::InputStarGiftAuction { gift_id: *gift_id }.into(),
            Self::Slug(slug) => types::InputStarGiftAuctionSlug { slug: slug.clone() }.into(),
        }
    }
}

/// The least bid that wins a place, from that place down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BidLevel {
    pub position: i32,
    pub amount: i64,
    pub date: i32,
}

/// One round of an auction. An extendable round goes on for `extend_window`
/// more seconds when a bid gets into the top `extend_top` near its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuctionRound {
    pub number: i32,
    /// In seconds.
    pub duration: i32,
    pub extend_top: Option<i32>,
    pub extend_window: Option<i32>,
}

/// How an auction stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuctionState {
    Running {
        /// Ask again with this version to hear only of a change.
        version: i32,
        start_date: i32,
        end_date: i32,
        /// In Stars.
        min_bid: i64,
        levels: Vec<BidLevel>,
        /// The users with the highest bids.
        top_bidders: Vec<PeerId>,
        next_round_at: i32,
        last_gift_number: i32,
        gifts_left: i32,
        current_round: i32,
        total_rounds: i32,
        rounds: Vec<AuctionRound>,
    },
    Finished {
        start_date: i32,
        end_date: i32,
        /// In Stars.
        average_price: i64,
        /// Of the gifts sold, how many are for sale again, on Telegram and
        /// on Fragment (with a link there).
        listed_count: Option<i32>,
        fragment_listed_count: Option<i32>,
        fragment_listed_url: Option<String>,
    },
    /// Nothing changed since the version asked about.
    NotModified,
}

impl AuctionState {
    pub fn from_raw(state: &enums::StarGiftAuctionState) -> Self {
        match state {
            enums::StarGiftAuctionState::StarGiftAuctionState(state) => Self::Running {
                version: state.version,
                start_date: state.start_date,
                end_date: state.end_date,
                min_bid: state.min_bid_amount,
                levels: state
                    .bid_levels
                    .iter()
                    .map(|level| {
                        let enums::AuctionBidLevel::AuctionBidLevel(level) = level;
                        BidLevel {
                            position: level.pos,
                            amount: level.amount,
                            date: level.date,
                        }
                    })
                    .collect(),
                top_bidders: state.top_bidders.iter().map(|&id| PeerId::User(id)).collect(),
                next_round_at: state.next_round_at,
                last_gift_number: state.last_gift_num,
                gifts_left: state.gifts_left,
                current_round: state.current_round,
                total_rounds: state.total_rounds,
                rounds: state
                    .rounds
                    .iter()
                    .map(|round| match round {
                        enums::StarGiftAuctionRound::StarGiftAuctionRound(round) => AuctionRound {
                            number: round.num,
                            duration: round.duration,
                            extend_top: None,
                            extend_window: None,
                        },
                        enums::StarGiftAuctionRound::Extendable(round) => AuctionRound {
                            number: round.num,
                            duration: round.duration,
                            extend_top: Some(round.extend_top),
                            extend_window: Some(round.extend_window),
                        },
                    })
                    .collect(),
            },
            enums::StarGiftAuctionState::Finished(state) => Self::Finished {
                start_date: state.start_date,
                end_date: state.end_date,
                average_price: state.average_price,
                listed_count: state.listed_count,
                fragment_listed_count: state.fragment_listed_count,
                fragment_listed_url: state.fragment_listed_url.clone(),
            },
            enums::StarGiftAuctionState::NotModified => Self::NotModified,
        }
    }
}

/// This account's part in an auction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuctionBid {
    /// Its bid, in Stars, when it placed one, and when.
    pub amount: Option<i64>,
    pub date: Option<i32>,
    /// The least that raising it may go to.
    pub min_amount: Option<i64>,
    /// Who the gift would go to.
    pub recipient: Option<PeerId>,
    /// The bid lost and its Stars came back.
    pub returned: bool,
    /// How many gifts it won.
    pub acquired_count: i32,
}

impl AuctionBid {
    pub fn from_raw(state: &enums::StarGiftAuctionUserState) -> Self {
        let enums::StarGiftAuctionUserState::StarGiftAuctionUserState(state) = state;
        Self {
            amount: state.bid_amount,
            date: state.bid_date,
            min_amount: state.min_bid_amount,
            recipient: state.bid_peer.as_ref().map(PeerId::from_peer),
            returned: state.returned,
            acquired_count: state.acquired_count,
        }
    }
}

/// A gift's auction.
#[derive(Debug, Clone, PartialEq)]
pub struct GiftAuction {
    pub gift: Gift,
    pub state: AuctionState,
    pub my_bid: AuctionBid,
    /// Seconds until it is worth asking again.
    pub timeout: Option<i32>,
}

/// A gift won at auction.
#[derive(Debug, Clone, PartialEq)]
pub struct AcquiredGift {
    /// Who it went to.
    pub recipient: PeerId,
    pub date: i32,
    /// The winning bid, in Stars.
    pub bid: i64,
    pub round: i32,
    pub position: i32,
    pub gift_number: Option<i32>,
    pub name_hidden: bool,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
}

impl AcquiredGift {
    pub fn from_raw(gift: &enums::StarGiftAuctionAcquiredGift) -> Self {
        let enums::StarGiftAuctionAcquiredGift::StarGiftAuctionAcquiredGift(gift) = gift;
        let (text, entities) = match &gift.message {
            Some(enums::TextWithEntities::TextWithEntities(message)) => {
                (message.text.clone(), message.entities.clone())
            }
            None => (String::new(), Vec::new()),
        };
        Self {
            recipient: PeerId::from_peer(&gift.peer),
            date: gift.date,
            bid: gift.bid_amount,
            round: gift.round,
            position: gift.pos,
            gift_number: gift.gift_num,
            name_hidden: gift.name_hidden,
            text,
            entities,
        }
    }

    /// The text that came with it, as HTML.
    pub fn html(&self) -> String {
        text::to_html(&self.text, &self.entities)
    }
}

impl Client {
    /// An auction and this account's bid in it. With the version of a
    /// state read before, the state is [`AuctionState::NotModified`]
    /// unless it changed; 0 always reads it.
    pub async fn gift_auction(&self, auction: AuctionRef, version: i32) -> Result<GiftAuction, Error> {
        let request = functions::payments::GetStarGiftAuctionState {
            auction: auction.to_raw(),
            version,
        };
        let enums::payments::StarGiftAuctionState::StarGiftAuctionState(answer) = self.invoke(&request).await?;
        Ok(GiftAuction {
            gift: Gift::from_raw(&answer.gift),
            state: AuctionState::from_raw(&answer.state),
            my_bid: AuctionBid::from_raw(&answer.user_state),
            timeout: Some(answer.timeout),
        })
    }

    /// The auctions that this account bids in.
    pub async fn active_gift_auctions(&self) -> Result<Vec<GiftAuction>, Error> {
        let request = functions::payments::GetStarGiftActiveAuctions { hash: 0 };
        match self.invoke(&request).await? {
            enums::payments::StarGiftActiveAuctions::StarGiftActiveAuctions(answer) => Ok(answer
                .auctions
                .iter()
                .map(|auction| {
                    let enums::StarGiftActiveAuctionState::StarGiftActiveAuctionState(auction) = auction;
                    GiftAuction {
                        gift: Gift::from_raw(&auction.gift),
                        state: AuctionState::from_raw(&auction.state),
                        my_bid: AuctionBid::from_raw(&auction.user_state),
                        timeout: None,
                    }
                })
                .collect()),
            // Only with a hash, which this doesn't send.
            enums::payments::StarGiftActiveAuctions::NotModified => Ok(Vec::new()),
        }
    }

    /// The gifts this account won at a gift's auction.
    pub async fn acquired_auction_gifts(&self, gift_id: i64) -> Result<Vec<AcquiredGift>, Error> {
        let request = functions::payments::GetStarGiftAuctionAcquiredGifts { gift_id };
        let enums::payments::StarGiftAuctionAcquiredGifts::StarGiftAuctionAcquiredGifts(answer) =
            self.invoke(&request).await?;
        Ok(answer.gifts.iter().map(AcquiredGift::from_raw).collect())
    }

    /// Bids this many Stars at a gift's auction, for this account or, with
    /// `recipient`, for someone else, with the options' text and hidden
    /// name. The Stars are held until the bid wins or comes back.
    pub async fn bid_on_gift(
        &self,
        gift_id: i64,
        stars: i64,
        recipient: Option<PeerId>,
        options: GiftOptions,
    ) -> Result<enums::Updates, Error> {
        let peer = match recipient {
            Some(recipient) => Some(self.input_peer(recipient).await?),
            None => None,
        };
        let message = if options.text.is_empty() {
            None
        } else {
            Some(
                types::TextWithEntities {
                    text: options.text,
                    entities: self.input_entities(&options.entities).await?.unwrap_or_default(),
                }
                .into(),
            )
        };
        let invoice = types::InputInvoiceStarGiftAuctionBid {
            hide_name: options.hide_name,
            update_bid: false,
            peer,
            gift_id,
            bid_amount: stars,
            message,
        };
        self.pay_stars_invoice(invoice.into()).await
    }

    /// Raises this account's bid at a gift's auction to this many Stars.
    pub async fn raise_gift_bid(&self, gift_id: i64, stars: i64) -> Result<enums::Updates, Error> {
        let invoice = types::InputInvoiceStarGiftAuctionBid {
            hide_name: false,
            update_bid: true,
            peer: None,
            gift_id,
            bid_amount: stars,
            message: None,
        };
        self.pay_stars_invoice(invoice.into()).await
    }

    /// Offers to buy a unique gift from its owner, by the gift's name in
    /// links, for a price that stands for `duration` seconds. `paid_stars`
    /// pays for the message where the owner charges for them.
    pub async fn offer_to_buy_gift(
        &self,
        owner: PeerId,
        slug: &str,
        price: StarsAmount,
        duration: i32,
        paid_stars: Option<i64>,
    ) -> Result<enums::Updates, Error> {
        let request = functions::payments::SendStarGiftOffer {
            peer: self.input_peer(owner).await?,
            slug: slug.to_owned(),
            price: price.to_raw(),
            duration,
            random_id: random_id(),
            allow_paid_stars: paid_stars,
        };
        self.invoke(&request).await
    }

    /// Accepts an offer to buy one of this account's gifts, by the message
    /// that brought it, selling the gift.
    pub async fn accept_gift_offer(&self, message_id: i32) -> Result<enums::Updates, Error> {
        self.resolve_gift_offer(message_id, false).await
    }

    /// Turns down an offer to buy one of this account's gifts.
    pub async fn decline_gift_offer(&self, message_id: i32) -> Result<enums::Updates, Error> {
        self.resolve_gift_offer(message_id, true).await
    }

    async fn resolve_gift_offer(&self, message_id: i32, decline: bool) -> Result<enums::Updates, Error> {
        let request = functions::payments::ResolveStarGiftOffer {
            decline,
            offer_msg_id: message_id,
        };
        self.invoke(&request).await
    }

    /// This account's gifts that may be crafted together with a gift, page
    /// by page.
    pub fn craftable_gifts(&self, gift_id: i64) -> SavedGiftIter {
        // They are this account's: only that the owner is a user matters
        // to how they are named.
        let mut gifts = self.saved_gifts(PeerId::User(0));
        gifts.craft = Some(gift_id);
        gifts
    }

    /// Crafts unique gifts together, which uses them up for a chance at a
    /// new one. A failure comes as an update.
    pub async fn craft_gifts(&self, gifts: &[GiftRef]) -> Result<enums::Updates, Error> {
        let mut stargift = Vec::with_capacity(gifts.len());
        for gift in gifts {
            stargift.push(self.input_gift(gift).await?);
        }
        self.invoke(&functions::payments::CraftStarGift { stargift }).await
    }
}
