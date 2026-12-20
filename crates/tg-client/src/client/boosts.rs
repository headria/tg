//! Boosts: Premium users lend channels and groups their boosts, which
//! unlock levels with more features.

use std::collections::VecDeque;

use tg_tl::{enums, functions};

use super::Client;
use crate::events::ChatBoost;
use crate::peers::PeerId;
use crate::Error;

/// How many boosts one request lists at most.
const BATCH: usize = 100;

/// A channel's or group's boost level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoostStatus {
    pub level: i32,
    /// The boosts that it has.
    pub boosts: i32,
    /// The boosts that reached the current level.
    pub current_level_boosts: i32,
    /// The boosts that reach the next level, if there is one.
    pub next_level_boosts: Option<i32>,
    /// Boosts that came from gifted Premium subscriptions.
    pub gift_boosts: Option<i32>,
    /// The link that asks for boosts.
    pub url: String,
    /// This account boosts it.
    pub boosted: bool,
    /// The account's boost slots that boost it.
    pub my_slots: Vec<i32>,
}

/// One of this account's boost slots, and what it boosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MyBoost {
    pub slot: i32,
    pub chat: Option<PeerId>,
    pub date: i32,
    pub expires: i32,
    /// Until when it can't boost another chat.
    pub cooldown_until: Option<i32>,
}

impl MyBoost {
    fn list(boosts: enums::premium::MyBoosts) -> Vec<Self> {
        let enums::premium::MyBoosts::MyBoosts(boosts) = boosts;
        boosts
            .my_boosts
            .iter()
            .map(|enums::MyBoost::MyBoost(boost)| Self {
                slot: boost.slot,
                chat: boost.peer.as_ref().map(PeerId::from_peer),
                date: boost.date,
                expires: boost.expires,
                cooldown_until: boost.cooldown_until_date,
            })
            .collect()
    }
}

impl Client {
    /// A channel's or group's boost level, as one of its admins sees it.
    pub async fn boost_status(&self, chat: PeerId) -> Result<BoostStatus, Error> {
        let request = functions::premium::GetBoostsStatus {
            peer: self.input_peer(chat).await?,
        };
        let enums::premium::BoostsStatus::BoostsStatus(status) = self.invoke(&request).await?;
        Ok(BoostStatus {
            level: status.level,
            boosts: status.boosts,
            current_level_boosts: status.current_level_boosts,
            next_level_boosts: status.next_level_boosts,
            gift_boosts: status.gift_boosts,
            url: status.boost_url,
            boosted: status.my_boost,
            my_slots: status.my_boost_slots.unwrap_or_default(),
        })
    }

    /// The boosts that a channel or group has, newest first; `gifts` for
    /// only those from gifted Premium subscriptions.
    pub fn boosts(&self, chat: PeerId, gifts: bool) -> BoostIter {
        BoostIter {
            client: self.clone(),
            chat,
            gifts,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// The boosts that one user gives a channel or group.
    pub async fn user_boosts(&self, chat: PeerId, user: PeerId) -> Result<Vec<ChatBoost>, Error> {
        let request = functions::premium::GetUserBoosts {
            peer: self.input_peer(chat).await?,
            user_id: self.input_user(user).await?,
        };
        let enums::premium::BoostsList::BoostsList(list) = self.invoke(&request).await?;
        Ok(list
            .boosts
            .iter()
            .map(|boost| ChatBoost::from_raw(chat, boost))
            .collect())
    }

    /// This account's boost slots.
    pub async fn my_boosts(&self) -> Result<Vec<MyBoost>, Error> {
        Ok(MyBoost::list(self.invoke(&functions::premium::GetMyBoosts {}).await?))
    }

    /// Boosts a channel or group with these slots, or with a free one.
    /// A slot that boosts another chat moves over. Returns the slots as
    /// they are now.
    pub async fn boost(&self, chat: PeerId, slots: Option<&[i32]>) -> Result<Vec<MyBoost>, Error> {
        let request = functions::premium::ApplyBoost {
            slots: slots.map(<[i32]>::to_vec),
            peer: self.input_peer(chat).await?,
        };
        Ok(MyBoost::list(self.invoke(&request).await?))
    }
}

/// A chat's boosts, page by page. See [`Client::boosts`].
pub struct BoostIter {
    client: Client,
    chat: PeerId,
    gifts: bool,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<ChatBoost>,
    done: bool,
}

impl BoostIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<ChatBoost>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let boost = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&boost, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(boost)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::premium::GetBoostsList {
            gifts: self.gifts,
            peer: self.client.input_peer(self.chat).await?,
            offset: self.offset.clone(),
            limit: limit as i32,
        };
        let enums::premium::BoostsList::BoostsList(page) = self.client.invoke(&request).await?;
        match page.next_offset {
            Some(offset) if !page.boosts.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        let chat = self.chat;
        self.buffer
            .extend(page.boosts.iter().map(|boost| ChatBoost::from_raw(chat, boost)));
        Ok(())
    }
}
