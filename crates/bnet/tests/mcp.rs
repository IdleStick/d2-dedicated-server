use realm_bnet::Secret;
use realm_bnet::bncs::PRODUCT_D2XP;
use realm_bnet::frame::{self, FrameError};
use realm_bnet::mcp::{
    CharList, CharacterEntry, ClientMessage, GameInfo, GamePlayer, JoinGameResult, LadderRow,
    ServerMessage, ladder_table,
};
use realm_bnet::statstring::{self, Character, FLAG_EXPANSION, FLAG_LADDER};

fn character() -> Character {
    Character {
        realm_character_count: 1,
        class: 1,
        level: 90,
        flags: FLAG_EXPANSION | FLAG_LADDER | (15 << statstring::PROGRESSION_SHIFT),
        appearance: [0xff; 11],
        colors: [0xff; 11],
        guild_tag: Vec::new(),
    }
}

#[test]
fn statstring_fields_sit_where_the_client_reads_them() {
    let blob = statstring::character(&character()).unwrap();
    assert_eq!(blob.len(), 33);
    assert_eq!(blob[..2], [0x81, 0x80]);
    assert_eq!(blob[13], 2);
    assert_eq!(blob[25], 90);
    // 0x0f60 in 7 bit halves.
    assert_eq!(blob[26..28], [0xe0, 0x9e]);
    assert_eq!(blob[30..], [1, 0xff, 0xff]);

    let chat = statstring::chat(PRODUCT_D2XP, Some(("Sanctuary", "Sorc", &character()))).unwrap();
    assert!(chat.starts_with(b"PX2DSanctuary,Sorc,"));
    assert!(chat.ends_with(&blob));

    let mut zero = character();
    zero.appearance[0] = 0;
    assert!(statstring::character(&zero).is_err());
}

#[test]
fn join_bytes() {
    let request = ClientMessage::JoinGame {
        request_id: 2,
        name: "g".into(),
        password: String::new(),
    };
    assert_eq!(request.encode().unwrap(), [8, 0, 0x04, 2, 0, b'g', 0, 0]);

    let reply = ServerMessage::JoinGame {
        request_id: 2,
        token: Secret(0x1234),
        address: [127, 0, 0, 1],
        game_hash: Secret(0x0506_0708),
        result: JoinGameResult::Ok,
    };
    let bytes = reply.encode().unwrap();
    assert_eq!(
        bytes,
        [
            21, 0, 0x04, 2, 0, 0x34, 0x12, 0, 0, 127, 0, 0, 1, 8, 7, 6, 5, 0, 0, 0, 0
        ]
    );
    assert_eq!(ServerMessage::decode(0x04, &bytes[3..]).unwrap(), reply);
}

#[test]
fn character_list_round_trips() {
    let reply = ServerMessage::CharList2 {
        list: CharList {
            max_allowed: 8,
            total: 1,
        },
        characters: vec![(
            0x7fff_ffff,
            CharacterEntry {
                name: "Sorc".into(),
                statstring: statstring::character(&character()).unwrap(),
            },
        )],
    };
    let bytes = reply.encode().unwrap();
    // `ParseRealmCharList` starts the entries at offset 9 of id + body.
    assert_eq!(bytes[2..11], [0x19, 8, 0, 1, 0, 0, 0, 1, 0]);
    assert_eq!(ServerMessage::decode(0x19, &bytes[3..]).unwrap(), reply);
}

#[test]
fn game_info_keeps_names_after_the_fixed_arrays() {
    let reply = ServerMessage::GameInfo(GameInfo {
        request_id: 1,
        status: 4,
        uptime_seconds: 60,
        level: 1,
        level_difference: 0xff,
        max_players: 8,
        description: "d".into(),
        players: vec![GamePlayer {
            class: 4,
            level: 2,
            name: "Barb".into(),
        }],
    });
    let bytes = reply.encode().unwrap();
    // Offset 0x2f of id + body in `ReceiveGameInfo`.
    assert_eq!(&bytes[2 + 0x2f..], b"d\0Barb\0");
    assert_eq!(ServerMessage::decode(0x06, &bytes[3..]).unwrap(), reply);
}

#[test]
fn frames_are_limited() {
    assert_eq!(frame::mcp(&[2, 0, 1]), Err(FrameError::BadLength(2)));
    assert_eq!(frame::mcp(&[1, 4, 1]), Err(FrameError::TooLarge(1025)));
    assert_eq!(frame::mcp(&[4, 0, 1]), Ok(None));
    let oversized = ServerMessage::Motd {
        unknown: 0,
        text: "m".repeat(frame::MCP_MAX_FRAME),
    };
    assert!(oversized.encode().is_err());
}

/// What `ReceiveLadderData` demands of a reply, and where `HandleChatListClick` reads a row.
#[test]
fn a_ladder_reply_passes_the_clients_checks() {
    let row = LadderRow {
        name: "Fifteenlettersx",
        class: 6,
        level: 99,
        experience: 3_520_485_254,
        title_progression: 15,
        hardcore: true,
        expansion: true,
        died: true,
    };
    let plain = LadderRow {
        name: "Ab",
        class: 0,
        level: 1,
        experience: 0,
        title_progression: 0,
        hardcore: false,
        expansion: true,
        died: false,
    };
    let data = ladder_table(48, &[row, plain]);
    let message = ServerMessage::Ladder {
        filter: 0x13,
        total: data.len() as u16,
        offset: 0,
        data,
    };
    let frame = message.encode().unwrap();
    // Past the frame length: id, filter, total, chunk length, chunk offset.
    let packet = &frame[2..];
    assert_eq!(packet[..2], [0x11, 0x13]);
    let half = |at: usize| usize::from(u16::from_le_bytes([packet[at], packet[at + 1]]));
    let (total, length, offset) = (half(2), half(4), half(6));
    assert!(total >= 12 && offset + length == total && packet.len() == 8 + length);

    let data = &packet[8..];
    let word = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    let (first, count, text) = (word(0), word(4) as usize, word(8) as usize);
    assert!(first <= 2000 && count <= 256 && text <= 16);
    assert_eq!((text + 12) * count, total - 12);
    assert_eq!((first, count), (48, 2));

    let entry = &data[12..12 + 12 + text];
    assert_eq!(entry[..8], 3_520_485_254_u64.to_le_bytes());
    let status = word(20);
    assert_eq!(status & 0xf, 6);
    assert_eq!(status & 0x70, 0x70);
    assert_eq!(status >> 8 & 0x1f, 15);
    assert_eq!(status >> 16 & 0xff, 99);
    assert_eq!(&entry[12..], b"Fifteenlettersx\0");

    let second = &data[12 + 28..];
    assert_eq!(
        u32::from_le_bytes(second[8..12].try_into().unwrap()),
        0x0001_0040
    );
    assert_eq!(&second[12..15], b"Ab\0");
}
