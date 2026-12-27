use realm_bnet::bnftp::{ReplyHeader, Request, VERSION_1};
use realm_bnet::d2gs::{Greeting, JOIN_LEN, JOIN_PRODUCT_EXPANSION, Join};
use realm_bnet::frame::Selector;
use realm_bnet::{bncs, frame, mcp};

#[test]
fn bnftp_headers() {
    let request = Request {
        version: VERSION_1,
        platform: bncs::PLATFORM_IX86,
        product: bncs::PRODUCT_D2DV,
        banner_id: 0,
        banner_extension: 0,
        start_position: 0,
        file_time: 0,
        file_name: "a".into(),
    };
    let bytes = request.encode().unwrap();
    assert_eq!(bytes[..12], *b"\x22\0\0\x0168XIVD2D");
    for end in 0..bytes.len() {
        assert_eq!(Request::decode(&bytes[..end]).unwrap(), None);
    }
    assert_eq!(
        Request::decode(&bytes).unwrap(),
        Some((request, bytes.len()))
    );
    assert!(Request::decode(&[0xff, 0xff]).is_err());

    let header = ReplyHeader {
        file_size: 3,
        banner_id: 0,
        banner_extension: 0,
        file_time: 1,
        file_name: "a".into(),
    };
    let bytes = header.encode().unwrap();
    assert_eq!(bytes[..8], [26, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(
        ReplyHeader::decode(&bytes).unwrap(),
        Some((header, bytes.len()))
    );
    assert!(ReplyHeader::decode(&[0, 1, 0, 0]).is_err());
}

#[test]
fn join_rewrite_touches_only_the_route_and_the_garbage_after_the_name() {
    let mut packet = [0u8; JOIN_LEN];
    packet[0] = 0x68;
    packet[5] = 0x34;
    packet[6] = 0x12;
    packet[12..16].copy_from_slice(&JOIN_PRODUCT_EXPANSION.to_le_bytes());
    packet[21..].copy_from_slice(b"Sorc\0garbage\x99\x01\x02\x03");
    let mut join = Join::decode(&packet).unwrap();
    assert_eq!(join.name(), "Sorc");
    assert_eq!(join.game_token(), 0x1234);
    join.set_game_token(7);
    join.set_game_hash(9);
    packet[1] = 9;
    packet[5] = 7;
    packet[6] = 0;
    packet[25..].fill(0);
    assert_eq!(join.as_bytes(), &packet);
    assert!(Join::decode(&packet[..36]).is_err());
    assert_eq!(Greeting::decode([0xaf, 1]), Ok(Greeting::Compressed));
    assert_eq!(Selector::try_from(2), Ok(Selector::FileTransfer));
    assert!(Selector::try_from(3).is_err());
}

/// Hostile bytes must end in a value or a typed error, never a panic.
#[test]
fn decoders_accept_arbitrary_bytes() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()[0]
    };
    for round in 0..200_000 {
        let length = round % 140;
        // Mostly zeroes on odd rounds, so strings terminate and counts stay small enough to
        // reach the later fields.
        let bytes: Vec<u8> = (0..length)
            .map(|_| {
                let byte = next();
                if round % 2 == 1 && byte < 0xc0 {
                    byte % 3
                } else {
                    byte
                }
            })
            .collect();
        let id = next();
        let _ = bncs::ClientMessage::decode(id, &bytes);
        let _ = bncs::ServerMessage::decode(id, &bytes);
        let _ = mcp::ClientMessage::decode(id % 0x20, &bytes);
        let _ = mcp::ServerMessage::decode(id % 0x20, &bytes);
        let _ = frame::bncs(&bytes);
        let _ = frame::mcp(&bytes);
        let _ = Request::decode(&bytes);
        let _ = ReplyHeader::decode(&bytes);
        let _ = Join::decode(&bytes);
    }
}
