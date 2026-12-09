#![cfg(feature = "draw")]
//! commit-reveal：揭示值与结果都对时核对通过，承诺、揭示值、结果或池子任一被改都失败；同一种子的抽取结果确定且与平台无关，已公开的承诺始终可复算核对。

use kxed_utils::draw::{Commitment, DrawError, Reveal, Seed};

fn deck() -> Vec<u8> {
    (0..52).collect()
}

#[test]
fn a_revealed_draw_verifies_against_its_commitment() {
    let (commitment, reveal) = Commitment::new(Seed::random().unwrap());
    let hand = reveal.pick_without_replacement(&deck(), 3).unwrap();
    commitment.verify(&reveal, &deck(), &hand).unwrap();
    let mut shuffled = deck();
    reveal.shuffle(&mut shuffled);
    commitment.verify(&reveal, &deck(), &shuffled).unwrap();
    assert_eq!(shuffled[..3], hand[..], "a pick is the head of the shuffle");
    let published: Commitment = commitment.to_string().parse().unwrap();
    let revealed = Reveal::from_hex(&reveal.to_hex()).unwrap();
    published.verify(&revealed, &deck(), &hand).unwrap();
}

#[test]
fn any_tampering_fails_the_verification() {
    let (commitment, reveal) = Commitment::new(Seed::random().unwrap());
    let hand = reveal.pick_without_replacement(&deck(), 3).unwrap();
    let result = |verified: Result<(), DrawError>| verified.unwrap_err();
    let mut swapped = hand.clone();
    swapped.swap(0, 1);
    assert_eq!(
        result(commitment.verify(&reveal, &deck(), &swapped)),
        DrawError::ResultMismatch
    );
    let mut replaced = hand.clone();
    replaced[2] = (0..52).find(|card| !hand.contains(card)).unwrap();
    assert_eq!(
        result(commitment.verify(&reveal, &deck(), &replaced)),
        DrawError::ResultMismatch
    );
    let (_, other) = Commitment::new(Seed::random().unwrap());
    assert_eq!(
        result(commitment.verify(&other, &deck(), &hand)),
        DrawError::RevealMismatch
    );
    let mut flipped = commitment.as_bytes().to_owned();
    flipped[0] ^= 1;
    let forged: Commitment = const_hex::encode(flipped).parse().unwrap();
    assert_eq!(
        result(forged.verify(&reveal, &deck(), &hand)),
        DrawError::RevealMismatch
    );
    let reordered: Vec<u8> = deck().into_iter().rev().collect();
    assert_eq!(
        result(commitment.verify(&reveal, &reordered, &hand)),
        DrawError::ResultMismatch
    );
    assert_eq!(
        result(commitment.verify(&reveal, &hand[..2], &hand)),
        DrawError::ResultMismatch
    );
}

#[test]
fn the_seeded_draw_is_a_fixed_function_of_the_seed() {
    let reveal = || Commitment::new(Seed::from_bytes([7; 32])).1;
    let mut order: Vec<u8> = (0..10).collect();
    reveal().shuffle(&mut order);
    assert_eq!(order, GOLDEN_ORDER);
    assert_eq!(
        Commitment::new(Seed::from_bytes([7; 32])).0.to_string(),
        GOLDEN_COMMITMENT
    );
    let mut again: Vec<u8> = (0..10).collect();
    reveal().shuffle(&mut again);
    assert_eq!(again, order);
}

const GOLDEN_ORDER: [u8; 10] = [3, 2, 6, 1, 4, 5, 7, 0, 8, 9];
const GOLDEN_COMMITMENT: &str = "f240dc7769552f78728272d31980fe5a1bf5881df3643adf0adc701e287af4bd";

#[test]
fn witnesses_round_trip_as_hex_and_reject_other_text() {
    let (commitment, reveal) = Commitment::new(Seed::random().unwrap());
    assert_eq!(commitment.to_string().len(), 64);
    assert_eq!(
        commitment.to_string().parse::<Commitment>().unwrap(),
        commitment
    );
    assert_eq!(Reveal::from_hex(&reveal.to_hex()).unwrap(), reveal);
    for bad in ["", "zz", &"0".repeat(63), &"g".repeat(64)] {
        assert_eq!(
            bad.parse::<Commitment>().unwrap_err(),
            DrawError::InvalidHex,
            "{bad}"
        );
        assert_eq!(
            Reveal::from_hex(bad).unwrap_err(),
            DrawError::InvalidHex,
            "{bad}"
        );
    }
    assert_eq!(format!("{reveal:?}"), "Reveal(Seed(..))");
}
