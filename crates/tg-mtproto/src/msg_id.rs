//! Message identifiers.
//!
//! A message id is roughly the Unix time multiplied by 2^32. The server
//! refuses ids that are too far from its own clock, that don't grow, or, from
//! a client, that aren't divisible by four.

use std::time::{SystemTime, UNIX_EPOCH};

/// Makes message ids that grow, from a clock that may not.
#[derive(Debug, Clone, Default)]
pub struct MsgIdGenerator {
    /// What to add to the local clock to get the server's time, in seconds.
    time_offset: i32,
    last: i64,
}

impl MsgIdGenerator {
    pub fn new(time_offset: i32) -> Self {
        Self { time_offset, last: 0 }
    }

    pub fn time_offset(&self) -> i32 {
        self.time_offset
    }

    /// Corrects the clock, after the server said that an id was too old or too new.
    pub fn set_time_offset(&mut self, time_offset: i32) {
        self.time_offset = time_offset;
    }

    /// The offset that makes the local clock agree with a message id that the
    /// server made.
    pub fn offset_from_server_msg_id(server_msg_id: i64) -> i32 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        ((server_msg_id >> 32) - now) as i32
    }

    /// The next id from the system clock.
    pub fn generate(&mut self) -> i64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        self.next_at(now.as_secs(), now.subsec_nanos())
    }

    /// The next id at a given time. The low two bits are zero, as a client's
    /// have to be.
    pub fn next_at(&mut self, secs: u64, nanos: u32) -> i64 {
        let secs = secs as i64 + self.time_offset as i64;
        let mut id = (secs << 32) | ((nanos as i64) << 2);
        if id <= self.last {
            id = self.last + 4;
        }
        self.last = id;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_grow_and_are_divisible_by_four() {
        let mut ids = MsgIdGenerator::new(0);
        let a = ids.next_at(1_700_000_000, 5);
        let b = ids.next_at(1_700_000_000, 5);
        let c = ids.next_at(1_600_000_000, 0);
        let d = ids.next_at(1_700_000_001, 0);
        assert_eq!(a >> 32, 1_700_000_000);
        assert!(a < b && b < c && c < d);
        for id in [a, b, c, d] {
            assert_eq!(id % 4, 0);
        }
    }

    #[test]
    fn offset_moves_the_clock() {
        let mut ids = MsgIdGenerator::new(-100);
        assert_eq!(ids.next_at(1_700_000_000, 0) >> 32, 1_699_999_900);
    }

    #[test]
    fn real_clock_ids_grow() {
        let mut ids = MsgIdGenerator::new(0);
        let mut last = 0;
        for _ in 0..1000 {
            let id = ids.generate();
            assert!(id > last);
            last = id;
        }
    }
}
