use realm_domain::{CharacterMode, Difficulty, Edition, ModeCombination, Progression};

use super::*;
use crate::header::checksum;

/// The save a real 1.14d client uploaded right after creating the character.
const NEW_BARBARIAN: &str = include_str!("vectors/new-barbarian.hex");
/// The same character after one game.
const PLAYED_BARBARIAN: &str = include_str!("vectors/played-barbarian.hex");

const CHECKSUM: std::ops::Range<usize> = 0x0C..0x10;
/// Created and last played.
const TIME_STAMPS: std::ops::Range<usize> = 0x2C..0x34;
const BARBARIAN: u8 = 4;

fn bytes(hex: &str) -> Vec<u8> {
    let digits: Vec<u8> = hex
        .chars()
        .filter_map(|c| c.to_digit(16))
        .map(|digit| digit as u8)
        .collect();
    digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect()
}

fn reseal(save: &mut [u8]) {
    let sum = checksum(save);
    save[CHECKSUM].copy_from_slice(&sum.to_le_bytes());
}

#[test]
fn a_new_character_matches_the_clients_except_for_the_time_stamps() {
    let real = bytes(NEW_BARBARIAN);
    let mut ours = new_character("Testbarb", BARBARIAN, false, true, false).unwrap();
    assert_eq!(ours.len(), real.len());
    ours[TIME_STAMPS].copy_from_slice(&real[TIME_STAMPS]);
    reseal(&mut ours);
    assert_eq!(ours, real);
}

#[test]
fn reads_the_saves_of_the_real_client() {
    let new = inspect(&bytes(NEW_BARBARIAN)).unwrap();
    assert_eq!(
        (new.size, new.name.as_str(), new.class, new.level),
        (335, "Testbarb", BARBARIAN, 1)
    );
    assert!(new.status.is_new() && new.status.expansion());
    assert!(!new.status.hardcore() && !new.status.ladder() && !new.status.dead());

    let played = inspect(&bytes(PLAYED_BARBARIAN)).unwrap();
    assert_eq!((played.size, played.level), (975, 1));
    assert!(!played.status.is_new());
    assert_eq!(played.status.highest_difficulty(), Difficulty::Normal);
    assert_eq!(played.appearance[..], bytes(PLAYED_BARBARIAN)[0x88..0xA8]);
}

#[test]
fn flags_and_progression_decide_what_a_character_may_do() {
    let save = new_character("Ab_c", 6, true, true, true).unwrap();
    let status = inspect(&save).unwrap().status;
    assert!(status.hardcore() && status.expansion() && status.ladder() && !status.dead());

    for (expansion, progression, difficulty) in [
        (false, 3, Difficulty::Normal),
        (false, 4, Difficulty::Nightmare),
        (false, 8, Difficulty::Hell),
        (true, 4, Difficulty::Normal),
        (true, 5, Difficulty::Nightmare),
        (true, 9, Difficulty::Nightmare),
        (true, 10, Difficulty::Hell),
    ] {
        let mut save = new_character("Hero", 0, false, expansion, false).unwrap();
        save[0x25] = progression;
        reseal(&mut save);
        let status = inspect(&save).unwrap().status;
        assert_eq!(status.progression(), progression);
        assert_eq!(status.highest_difficulty(), difficulty, "{progression}");
    }
}

#[test]
fn damaged_and_hostile_saves_are_refused() {
    let good = bytes(NEW_BARBARIAN);
    assert_eq!(inspect(&good[..334]), Err(SaveError::TooShort(334)));
    assert_eq!(inspect(&[]), Err(SaveError::TooShort(0)));
    assert_eq!(
        inspect(&vec![0; MAX_SAVE_LEN + 1]),
        Err(SaveError::TooLong(MAX_SAVE_LEN + 1))
    );

    let refused = |at: usize, value: u8, expected: SaveError| {
        let mut save = good.clone();
        save[at] = value;
        reseal(&mut save);
        assert_eq!(inspect(&save), Err(expected), "offset {at:#x}");
    };
    refused(0x00, 0, SaveError::BadMagic);
    refused(0x04, 0x47, SaveError::UnsupportedVersion(0x47));
    refused(
        0x08,
        0x50,
        SaveError::SizeMismatch {
            declared: 0x150,
            actual: 335,
        },
    );
    refused(0x14, b' ', SaveError::BadName);
    refused(0x28, 7, SaveError::BadClass(7));
    refused(0x2B, 0, SaveError::BadLevel(0));
    refused(0x2B, 100, SaveError::BadLevel(100));

    let mut unterminated = good.clone();
    unterminated[0x14..0x24].fill(b'a');
    reseal(&mut unterminated);
    assert_eq!(inspect(&unterminated), Err(SaveError::BadName));

    let mut flipped = good;
    flipped[0x100] ^= 1;
    assert_eq!(inspect(&flipped), Err(SaveError::BadChecksum));
}

#[test]
fn names_and_classes_follow_the_clients_rules() {
    for name in ["ab", "Abcdefghijklmno", "a-b", "Big_Barb"] {
        assert_eq!(validate_name(name), Ok(()), "{name}");
    }
    for (name, error) in [
        ("a", NameError::Length),
        ("Abcdefghijklmnop", NameError::Length),
        ("ab1", NameError::Characters),
        ("a b", NameError::Characters),
        ("a-b_c", NameError::Characters),
        ("aé", NameError::Characters),
        ("-ab", NameError::SeparatorAtEnd),
        ("ab_", NameError::SeparatorAtEnd),
    ] {
        assert_eq!(validate_name(name), Err(error), "{name}");
    }
    assert_eq!(
        new_character("Hero", 7, false, true, false),
        Err(NewCharacterError::Class(7))
    );
    assert_eq!(
        new_character("Hero", 5, false, false, false),
        Err(NewCharacterError::ExpansionClass(5))
    );
}

#[test]
fn a_converted_classic_save_differs_only_in_the_expansion_bit() {
    let classic = new_character("Testbarb", BARBARIAN, false, false, false).unwrap();
    let converted = to_expansion(&classic).unwrap();
    let mut expected = new_character("Testbarb", BARBARIAN, false, true, false).unwrap();
    expected[TIME_STAMPS].copy_from_slice(&classic[TIME_STAMPS]);
    reseal(&mut expected);
    assert_eq!(converted, expected);
    assert!(inspect(&converted).unwrap().status.expansion());
}

/// A new save with the sections a played one has up to its stats, which hold `stats` as (id,
/// value, width).
fn with_stats(stats: &[(u32, u32, u32)]) -> Vec<u8> {
    let mut save = new_character("Hero", 0, false, true, true).unwrap();
    for (magic, length) in [(&b"Woo!"[..], 298), (b"WS", 80), (&[0x01, 0x77], 52)] {
        let end = save.len() + length;
        save.extend_from_slice(magic);
        save.resize(end, 0);
    }
    save.extend_from_slice(b"gf");
    let mut bits = Vec::new();
    let end = (0x1FF, 0, 0);
    for &(id, value, width) in stats.iter().chain([&end]) {
        bits.extend((0..9).map(|bit| (id >> bit) & 1));
        bits.extend((0..width).map(|bit| (value >> bit) & 1));
    }
    for byte in bits.chunks(8) {
        save.push(
            byte.iter()
                .rev()
                .fold(0, |byte, &bit| byte << 1 | bit as u8),
        );
    }
    save
}

#[test]
fn the_experience_is_read_from_the_stats() {
    // Strength and level before it, gold after it, as a played save orders them.
    let save = with_stats(&[
        (0, 30, 10),
        (12, 99, 7),
        (13, 3_520_485_254, 32),
        (14, 5, 25),
    ]);
    assert_eq!(experience(&save), Ok(3_520_485_254));
    assert_eq!(experience(&with_stats(&[(0, 30, 10)])), Ok(0));
    assert_eq!(
        experience(&new_character("Hero", 0, false, true, true).unwrap()),
        Ok(0)
    );
    // The real client's saves, before and after a game in which it killed a few monsters.
    assert_eq!(experience(&bytes(NEW_BARBARIAN)), Ok(0));
    assert_eq!(experience(&bytes(PLAYED_BARBARIAN)), Ok(36));
}

#[test]
fn hostile_stats_are_refused() {
    let save = with_stats(&[(13, 1000, 32)]);
    let stats = 765;
    assert_eq!(&save[stats..stats + 2], b"gf");
    // Anywhere from the first section to the middle of the value.
    for length in HEADER_LEN + 1..stats + 7 {
        assert_eq!(
            experience(&save[..length]),
            Err(StatsError::Truncated),
            "{length}"
        );
    }
    let mut moved = save.clone();
    moved[HEADER_LEN] = b'w';
    assert_eq!(experience(&moved), Err(StatsError::Section));
    assert_eq!(
        experience(&with_stats(&[(200, 1, 8)])),
        Err(StatsError::UnknownStat(200))
    );
    assert_eq!(experience(&[0; HEADER_LEN - 1]), Err(StatsError::Truncated));
}

/// A ladder Expansion sorceress of the owner, played through Hell.
const LADDER_SORCERESS: &str = include_str!("vectors/ladder-sorceress.hex");
const SORCERESS: u8 = 1;
const EXPERIENCE: u32 = 1_361_512_946;
const STATUS_AT: usize = 0x24;

#[test]
fn reads_a_character_played_through_hell() {
    let save = bytes(LADDER_SORCERESS);
    let header = inspect(&save).unwrap();
    assert_eq!(
        (
            header.name.as_str(),
            header.class,
            header.level,
            header.size
        ),
        ("BudSorcColdMB", SORCERESS, 88, 2208)
    );
    assert_eq!(header.status.progression(), 15);
    assert_eq!(header.status.highest_difficulty(), Difficulty::Hell);
    assert_eq!(experience(&save), Ok(EXPERIENCE));
    assert_eq!(
        header.status.modes(),
        ModeCombination {
            edition: Edition::Expansion,
            progression: Progression::Ladder,
            character_mode: CharacterMode::Softcore,
        }
    );
}

#[test]
fn the_modes_follow_the_status_bits() {
    let mut save = bytes(LADDER_SORCERESS);
    for (status, expected) in [
        (
            0x00,
            (
                Edition::Classic,
                Progression::NonLadder,
                CharacterMode::Softcore,
            ),
        ),
        (
            0x04,
            (
                Edition::Classic,
                Progression::NonLadder,
                CharacterMode::Hardcore,
            ),
        ),
        (
            0x20,
            (
                Edition::Expansion,
                Progression::NonLadder,
                CharacterMode::Softcore,
            ),
        ),
        (
            0x64,
            (
                Edition::Expansion,
                Progression::Ladder,
                CharacterMode::Hardcore,
            ),
        ),
    ] {
        save[STATUS_AT] = status;
        reseal(&mut save);
        let modes = inspect(&save).unwrap().status.modes();
        assert_eq!(
            (modes.edition, modes.progression, modes.character_mode),
            expected,
            "{status:#x}"
        );
    }
}

#[test]
fn a_wrong_checksum_or_version_or_cut_is_refused() {
    let good = bytes(LADDER_SORCERESS);
    let mut damaged = good.clone();
    damaged[0x300] ^= 1;
    assert_eq!(inspect(&damaged), Err(SaveError::BadChecksum));
    let mut older = good.clone();
    older[0x04] = 0x5F;
    reseal(&mut older);
    assert_eq!(inspect(&older), Err(SaveError::UnsupportedVersion(0x5F)));
    assert_eq!(
        inspect(&good[..good.len() - 1]),
        Err(SaveError::SizeMismatch {
            declared: 2208,
            actual: 2207
        })
    );
    assert_eq!(inspect(&good[..100]), Err(SaveError::TooShort(100)));
}

#[test]
fn a_classic_character_cannot_have_an_expansion_class() {
    let mut save = bytes(LADDER_SORCERESS);
    save[STATUS_AT] = 0x40;
    save[0x28] = 5;
    reseal(&mut save);
    assert_eq!(inspect(&save), Err(SaveError::BadClass(5)));
    save[STATUS_AT] = 0x60;
    reseal(&mut save);
    assert!(inspect(&save).is_ok());
}
