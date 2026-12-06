// SPDX-License-Identifier: Apache-2.0

//! The 80-byte card format consumed by the Hercules CKD image utility.

pub const CARD_BYTES: usize = 80;
pub const PAYLOAD_BYTES: usize = 56;
pub const IPL_READ_BYTES: usize = 0x7fff;

const TEXT: [u8; 4] = [0x02, 0xe3, 0xe7, 0xe3];
const END: [u8; 4] = [0x02, 0xc5, 0xd5, 0xc4];

pub fn cards(image: &[u8]) -> Option<impl Iterator<Item = [u8; CARD_BYTES]> + '_> {
    if image.is_empty() || image.len().div_ceil(PAYLOAD_BYTES) > IPL_READ_BYTES / PAYLOAD_BYTES {
        return None;
    }

    let text = image
        .chunks(PAYLOAD_BYTES)
        .enumerate()
        .map(|(index, bytes)| {
            let mut card = [0; CARD_BYTES];
            let offset = (index * PAYLOAD_BYTES) as u32;
            card[..4].copy_from_slice(&TEXT);
            card[5..8].copy_from_slice(&offset.to_be_bytes()[1..]);
            card[10..12].copy_from_slice(&(PAYLOAD_BYTES as u16).to_be_bytes());
            card[16..16 + bytes.len()].copy_from_slice(bytes);
            card
        });
    let mut end = [0; CARD_BYTES];
    end[..4].copy_from_slice(&END);
    Some(text.chain(core::iter::once(end)))
}

/// Return the bytes loaded by a contiguous, zero-origin IPL deck.
pub fn loaded_bytes(deck: &[u8]) -> Option<usize> {
    let (cards, remainder) = deck.as_chunks::<CARD_BYTES>();
    if !remainder.is_empty() || cards.len() < 2 {
        return None;
    }
    let text_cards = cards.len() - 1;
    let bytes = text_cards.checked_mul(PAYLOAD_BYTES)?;
    if bytes > IPL_READ_BYTES {
        return None;
    }

    for (index, card) in cards.iter().enumerate() {
        if index == text_cards {
            if card[..4] != END || card[5..8] != [0; 3] {
                return None;
            }
        } else {
            let offset = (index * PAYLOAD_BYTES) as u32;
            if card[..4] != TEXT
                || card[5..8] != offset.to_be_bytes()[1..]
                || card[10..12] != (PAYLOAD_BYTES as u16).to_be_bytes()
            {
                return None;
            }
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_padded_ipl_read_size() {
        let image = [0xa5; IPL_READ_BYTES];
        let last_full_card = IPL_READ_BYTES / PAYLOAD_BYTES * PAYLOAD_BYTES;
        assert!(cards(&image[..last_full_card]).is_some());
        assert!(cards(&image[..last_full_card + 1]).is_none());
    }

    #[test]
    fn validates_text_addresses_and_terminator() {
        let image = [0xa5; PAYLOAD_BYTES + 1];
        let mut deck = [0; 3 * CARD_BYTES];
        for (out, card) in deck
            .as_chunks_mut::<CARD_BYTES>()
            .0
            .iter_mut()
            .zip(cards(&image).unwrap())
        {
            *out = card;
        }
        assert_eq!(loaded_bytes(&deck), Some(2 * PAYLOAD_BYTES));
        assert_eq!(deck[CARD_BYTES + 16], 0xa5);
        assert_eq!(deck[CARD_BYTES + 17], 0);
        assert_eq!(loaded_bytes(&deck[..2 * CARD_BYTES]), None);
        deck[CARD_BYTES + 7] += 1;
        assert_eq!(loaded_bytes(&deck), None);
    }
}
