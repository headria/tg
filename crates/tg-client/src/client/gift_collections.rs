//! Collections that a profile sorts its gifts into, and unique gifts put
//! up for resale.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::{Client, Gift, GiftRef, StarsAmount, Sticker};
use crate::peers::PeerId;
use crate::Error;

const BATCH: usize = 100;

/// A named group of gifts on a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct GiftCollection {
    pub id: i32,
    pub title: String,
    /// The sticker shown for it.
    pub icon: Option<Sticker>,
    pub gift_count: i32,
}

impl GiftCollection {
    pub fn from_raw(collection: &enums::StarGiftCollection) -> Self {
        let enums::StarGiftCollection::StarGiftCollection(collection) = collection;
        Self {
            id: collection.collection_id,
            title: collection.title.clone(),
            icon: collection.icon.as_ref().and_then(Sticker::from_raw),
            gift_count: collection.gifts_count,
        }
    }
}

/// Changes to a collection. What is left as `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GiftCollectionEdit {
    pub title: Option<String>,
    pub add: Option<Vec<GiftRef>>,
    pub remove: Option<Vec<GiftRef>>,
    /// The collection's gifts in their new order.
    pub order: Option<Vec<GiftRef>>,
}

/// How resale listings are sorted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ResaleOrder {
    /// The newest listings first.
    #[default]
    Date,
    /// The cheapest first.
    Price,
    /// By the gifts' numbers.
    Number,
}

impl Client {
    async fn input_gifts(&self, gifts: &Option<Vec<GiftRef>>) -> Result<Option<Vec<enums::InputSavedStarGift>>, Error> {
        let Some(gifts) = gifts else {
            return Ok(None);
        };
        let mut input = Vec::with_capacity(gifts.len());
        for gift in gifts {
            input.push(self.input_gift(gift).await?);
        }
        Ok(Some(input))
    }

    /// The collections of a user's or channel's gifts, in order.
    pub async fn gift_collections(&self, owner: PeerId) -> Result<Vec<GiftCollection>, Error> {
        let request = functions::payments::GetStarGiftCollections {
            peer: self.input_peer(owner).await?,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::payments::StarGiftCollections::StarGiftCollections(answer) => {
                answer.collections.iter().map(GiftCollection::from_raw).collect()
            }
            enums::payments::StarGiftCollections::NotModified => Vec::new(),
        })
    }

    /// Makes a collection of this account's, or a channel's, gifts.
    pub async fn create_gift_collection(
        &self,
        owner: PeerId,
        title: &str,
        gifts: &[GiftRef],
    ) -> Result<GiftCollection, Error> {
        let request = functions::payments::CreateStarGiftCollection {
            peer: self.input_peer(owner).await?,
            title: title.to_owned(),
            stargift: self.input_gifts(&Some(gifts.to_vec())).await?.unwrap_or_default(),
        };
        Ok(GiftCollection::from_raw(&self.invoke(&request).await?))
    }

    /// Renames a collection, adds gifts to it, takes some out or orders them.
    pub async fn edit_gift_collection(
        &self,
        owner: PeerId,
        collection_id: i32,
        edit: GiftCollectionEdit,
    ) -> Result<GiftCollection, Error> {
        let request = functions::payments::UpdateStarGiftCollection {
            peer: self.input_peer(owner).await?,
            collection_id,
            title: edit.title,
            delete_stargift: self.input_gifts(&edit.remove).await?,
            add_stargift: self.input_gifts(&edit.add).await?,
            order: self.input_gifts(&edit.order).await?,
        };
        Ok(GiftCollection::from_raw(&self.invoke(&request).await?))
    }

    /// Puts a profile's collections in this order.
    pub async fn reorder_gift_collections(&self, owner: PeerId, order: &[i32]) -> Result<(), Error> {
        let request = functions::payments::ReorderStarGiftCollections {
            peer: self.input_peer(owner).await?,
            order: order.to_vec(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes a collection. Its gifts stay.
    pub async fn delete_gift_collection(&self, owner: PeerId, collection_id: i32) -> Result<(), Error> {
        let request = functions::payments::DeleteStarGiftCollection {
            peer: self.input_peer(owner).await?,
            collection_id,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Unique gifts of one kind that their owners put up for sale.
    pub fn resale_gifts(&self, gift_id: i64, order: ResaleOrder) -> ResaleGiftIter {
        ResaleGiftIter {
            client: self.clone(),
            gift_id,
            order,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Puts a unique gift up for sale at a price, or with `None`, takes it off.
    pub async fn set_gift_price(&self, gift: &GiftRef, price: Option<StarsAmount>) -> Result<(), Error> {
        let request = functions::payments::UpdateStarGiftPrice {
            stargift: self.input_gift(gift).await?,
            resell_amount: price.unwrap_or_default().to_raw(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Buys a unique gift on sale, by its slug, for this account or as a
    /// gift for another. With `ton`, pays its price in TON.
    pub async fn buy_resale_gift(&self, slug: &str, to: PeerId, ton: bool) -> Result<enums::Updates, Error> {
        let invoice = types::InputInvoiceStarGiftResale {
            ton,
            show_name: false,
            slug: slug.to_owned(),
            to_id: self.input_peer(to).await?,
            message: None,
        };
        self.pay_stars_invoice(invoice.into()).await
    }
}

/// Gifts on sale, page by page. See [`Client::resale_gifts`].
pub struct ResaleGiftIter {
    client: Client,
    gift_id: i64,
    order: ResaleOrder,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<Gift>,
    done: bool,
}

impl ResaleGiftIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<Gift>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let gift = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&gift, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(gift)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::payments::GetResaleStarGifts {
            sort_by_price: self.order == ResaleOrder::Price,
            sort_by_num: self.order == ResaleOrder::Number,
            for_craft: false,
            stars_only: false,
            ton_only: false,
            fragment_only: false,
            attributes_hash: None,
            gift_id: self.gift_id,
            attributes: None,
            offset: self.offset.clone(),
            limit: limit as i32,
        };
        let enums::payments::ResaleStarGifts::ResaleStarGifts(page) = self.client.invoke(&request).await?;
        match page.next_offset {
            Some(offset) if !page.gifts.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        self.buffer.extend(page.gifts.iter().map(Gift::from_raw));
        Ok(())
    }
}
