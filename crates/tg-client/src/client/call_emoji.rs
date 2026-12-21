//! The emoji that both sides of a call show for its key, so that the
//! people in it can check that nobody is in between.

/// The emoji that a call's key is shown with, in the order that the apps
/// pick them.
pub const EMOJI: [&str; 333] = [
    "😉", "😍", "😛", "😭", "😱", "😡", "😎", "😴", "😵", "😈", "😬", "😇", "😏", "👮", "👷", "💂", "👶", "👨", "👩",
    "👴", "👵", "😻", "😽", "🙀", "👺", "🙈", "🙉", "🙊", "💀", "👽", "💩", "🔥", "💥", "💤", "👂", "👀", "👃", "👅",
    "👄", "👍", "👎", "👌", "👊", "✌", "✋", "👐", "👆", "👇", "👉", "👈", "🙏", "👏", "💪", "🚶", "🏃", "💃", "👫",
    "👪", "👬", "👭", "💅", "🎩", "👑", "👒", "👟", "👞", "👠", "👕", "👗", "👖", "👙", "👜", "👓", "🎀", "💄", "💛",
    "💙", "💜", "💚", "💍", "💎", "🐶", "🐺", "🐱", "🐭", "🐹", "🐰", "🐸", "🐯", "🐨", "🐻", "🐷", "🐮", "🐗", "🐴",
    "🐑", "🐘", "🐼", "🐧", "🐥", "🐔", "🐍", "🐢", "🐛", "🐝", "🐜", "🐞", "🐌", "🐙", "🐚", "🐟", "🐬", "🐋", "🐐",
    "🐊", "🐫", "🍀", "🌹", "🌻", "🍁", "🌾", "🍄", "🌵", "🌴", "🌳", "🌞", "🌚", "🌙", "🌎", "🌋", "⚡", "☔", "❄",
    "⛄", "🌀", "🌈", "🌊", "🎓", "🎆", "🎃", "👻", "🎅", "🎄", "🎁", "🎈", "🔮", "🎥", "📷", "💿", "💻", "☎", "📡",
    "📺", "📻", "🔉", "🔔", "⏳", "⏰", "⌚", "🔒", "🔑", "🔎", "💡", "🔦", "🔌", "🔋", "🚿", "🚽", "🔧", "🔨", "🚪",
    "🚬", "💣", "🔫", "🔪", "💊", "💉", "💰", "💵", "💳", "✉", "📫", "📦", "📅", "📁", "✂", "📌", "📎", "✒", "✏", "📐",
    "📚", "🔬", "🔭", "🎨", "🎬", "🎤", "🎧", "🎵", "🎹", "🎻", "🎺", "🎸", "👾", "🎮", "🃏", "🎲", "🎯", "🏈", "🏀",
    "⚽", "⚾", "🎾", "🎱", "🏉", "🎳", "🏁", "🏇", "🏆", "🏊", "🏄", "☕", "🍼", "🍺", "🍷", "🍴", "🍕", "🍔", "🍟",
    "🍗", "🍱", "🍚", "🍜", "🍡", "🍳", "🍞", "🍩", "🍦", "🎂", "🍰", "🍪", "🍫", "🍭", "🍯", "🍎", "🍏", "🍊", "🍋",
    "🍒", "🍇", "🍉", "🍓", "🍑", "🍌", "🍐", "🍍", "🍆", "🍅", "🌽", "🏡", "🏥", "🏦", "⛪", "🏰", "⛺", "🏭", "🗻",
    "🗽", "🎠", "🎡", "⛲", "🎢", "🚢", "🚤", "⚓", "🚀", "✈", "🚁", "🚂", "🚋", "🚎", "🚌", "🚙", "🚗", "🚕", "🚛",
    "🚨", "🚔", "🚒", "🚑", "🚲", "🚠", "🚜", "🚦", "⚠", "🚧", "⛽", "🎰", "🗿", "🎪", "🎭", "🇯🇵", "🇰🇷", "🇩🇪", "🇨🇳",
    "🇺🇸", "🇫🇷", "🇪🇸", "🇮🇹", "🇷🇺", "🇬🇧", "1⃣", "2⃣", "3⃣", "4⃣", "5⃣", "6⃣", "7⃣", "8⃣", "9⃣", "0⃣", "🔟", "❗", "❓", "♥", "♦",
    "💯", "🔗", "🔱", "🔴", "🔵", "🔶", "🔷",
];

/// The four emoji for a call's key hash (SHA-256 of the key and the
/// caller's public value): each from 8 bytes of it, read big-endian
/// without the top bit, modulo the number of emoji.
pub fn key_emoji(key_hash: &[u8; 32]) -> [&'static str; 4] {
    std::array::from_fn(|part| {
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&key_hash[part * 8..part * 8 + 8]);
        let value = u64::from_be_bytes(bytes) & (u64::MAX >> 1);
        EMOJI[(value % EMOJI.len() as u64) as usize]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_picks_four_emoji() {
        assert_eq!(key_emoji(&[0; 32]), [EMOJI[0]; 4]);
        let mut hash = [0u8; 32];
        // The top bit doesn't count; 333 wraps to the first.
        hash[0] = 0x80;
        hash[7] = 1;
        hash[8..16].copy_from_slice(&333u64.to_be_bytes());
        hash[16..24].copy_from_slice(&332u64.to_be_bytes());
        hash[24..32].copy_from_slice(&u64::MAX.to_be_bytes());
        let max = ((u64::MAX >> 1) % 333) as usize;
        assert_eq!(key_emoji(&hash), [EMOJI[1], EMOJI[0], EMOJI[332], EMOJI[max]]);
        assert_eq!((EMOJI[0], EMOJI[332]), ("\u{1F609}", "\u{1F537}"));
        // SHA-256 of "tg call", worked out apart from this code.
        let hash: [u8; 32] = std::array::from_fn(|i| {
            let hex = "6188f865fdebc6bc46a34a27a099d2bf16b81bea647a8eccdb83c593461c8a09";
            u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()
        });
        assert_eq!(key_emoji(&hash), ["\u{1F3E1}", "\u{1F3C4}", "\u{1F36F}", "\u{1F4BF}"]);
        let mut seen = std::collections::HashSet::new();
        assert!(EMOJI.iter().all(|emoji| seen.insert(*emoji)), "each emoji once");
    }
}
