use realm_bnet::Secret;
use realm_bnet::bncs::{
    AuthCheckResult, CdKey, ClientMessage, PLATFORM_IX86, PRODUCT_D2XP, RealmLogon, RealmTicket,
    ServerMessage,
};
use realm_bnet::frame::{self, FrameError};

fn client(bytes: &[u8]) -> ClientMessage {
    let Ok(Some(frame)) = frame::bncs(bytes) else {
        panic!("not one whole frame");
    };
    assert_eq!(frame.consumed, bytes.len());
    match ClientMessage::decode(frame.id, frame.body) {
        Ok(message) => message,
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn logon_bytes() {
    let mut bytes = vec![0xff, 0x3a, 36, 0, 1, 0, 0, 0, 2, 0, 0, 0];
    bytes.extend_from_slice(&[0xab; 20]);
    bytes.extend_from_slice(b"Bob\0");
    let expected = ClientMessage::LogonResponse2 {
        client_token: 1,
        server_token: 2,
        proof: Secret([0xab; 20]),
        username: "Bob".into(),
    };
    assert_eq!(client(&bytes), expected);
    assert_eq!(expected.encode().unwrap(), bytes);
}

/// The fixed part of `SID_C2S_AuthInfo` and the country name, as `SendAuthInfo` sends them.
#[test]
fn auth_info_bytes() {
    let mut bytes = vec![0xff, 0x50, 0, 0];
    bytes.extend_from_slice(&[0; 4]); // protocol id
    bytes.extend_from_slice(b"68XIPX2D\x0e\0\0\0UNE\0"); // platform, product, version, language
    bytes.extend_from_slice(&[192, 168, 0, 2, 0xe0, 1, 0, 0]); // address, time zone
    bytes.extend_from_slice(&[9, 4, 0, 0, 9, 4, 0, 0]); // locale, language id
    bytes.extend_from_slice(b"USA\0United States\0");
    bytes[2] = u8::try_from(bytes.len()).unwrap();
    let ClientMessage::AuthInfo(info) = client(&bytes) else {
        panic!("not auth info");
    };
    assert_eq!(info.platform, PLATFORM_IX86);
    assert_eq!(info.product, PRODUCT_D2XP);
    assert_eq!(info.version_byte, 0x0e);
    assert_eq!(info.country_name, "United States");
    assert_eq!(ClientMessage::AuthInfo(info).encode().unwrap(), bytes);
}

#[test]
fn auth_check_reads_none_one_or_two_keys_and_no_more() {
    let body = |count: u32| {
        let mut body = Vec::new();
        for word in [7u32, 0, 0x0102_0304, count, 0] {
            body.extend_from_slice(&word.to_le_bytes());
        }
        for index in 0..count {
            for word in [16, 6 + index, 1000 + index, 0] {
                body.extend_from_slice(&word.to_le_bytes());
            }
            body.extend_from_slice(&[0x5a; 20]);
        }
        body.extend_from_slice(b"info\0owner\0");
        body
    };
    for count in 0..=2 {
        let message = ClientMessage::decode(0x51, &body(count)).unwrap();
        let keys = (0..count)
            .map(|index| CdKey {
                length: 16,
                product: 6 + index,
                public: 1000 + index,
            })
            .collect();
        let expected = ClientMessage::AuthCheck {
            client_token: 7,
            exe_version: 0,
            exe_hash: 0x0102_0304,
            keys,
            spawn: 0,
            exe_info: "info".into(),
        };
        assert_eq!(message, expected);
        assert!(!format!("{message:?}").contains("1000"));
    }
    assert!(ClientMessage::decode(0x51, &body(2)[..60]).is_err());
    assert!(ClientMessage::decode(0x51, &body(3)).is_err());
}

#[test]
fn server_bytes() {
    assert_eq!(
        ServerMessage::AuthCheck {
            result: AuthCheckResult::WrongVersion,
            info: String::new()
        }
        .encode()
        .unwrap(),
        [0xff, 0x51, 9, 0, 1, 1, 0, 0, 0]
    );
    let logon = ServerMessage::RealmLogon(RealmLogon::Ok(Box::new(RealmTicket {
        cookie: Secret(1),
        status: 0,
        chunk1: Secret([2, 3]),
        address: [10, 0, 0, 1],
        port: 6112,
        chunk2: Secret([4; 12]),
        unique_name: "Bob".into(),
    })));
    let bytes = logon.encode().unwrap();
    // The client reads the address at body offset 16 and converts the port at 20 from network
    // order, and needs at least 0x48 bytes to call the logon a success.
    assert_eq!(bytes[20..28], [10, 0, 0, 1, 0x17, 0xe0, 0, 0]);
    assert_eq!(bytes.len(), 4 + 0x48 + 4);
    assert_eq!(ServerMessage::decode(0x3e, &bytes[4..]).unwrap(), logon);
    assert!(!format!("{logon:?}").contains("cookie: 1"));
}

#[test]
fn unknown_ids_are_not_errors() {
    assert_eq!(
        client(&[0xff, 0x77, 5, 0, 1]),
        ClientMessage::Unknown { id: 0x77 }
    );
}

#[test]
fn frames_need_more_or_are_refused() {
    let ping = ClientMessage::Ping(5).encode().unwrap();
    for end in 0..ping.len() {
        assert_eq!(frame::bncs(&ping[..end]).unwrap(), None);
    }
    assert_eq!(frame::bncs(&[0x00]), Err(FrameError::BadMarker));
    assert_eq!(frame::bncs(&[0xff, 0, 3, 0]), Err(FrameError::BadLength(3)));
    assert_eq!(
        frame::bncs(&[0xff, 0, 0xff, 0xff]),
        Err(FrameError::TooLarge(0xffff))
    );
    let long = ClientMessage::ChatCommand {
        text: "a".repeat(frame::BNCS_MAX_FRAME),
    };
    assert!(long.encode().is_err());
}
