//! BNCS, the chat server protocol, as the 1.14d client speaks it from connect to lobby and chat.
//! Layouts follow the client's `Bnclient` senders (`BnSend.cpp`, `net_sid.cpp`) and handlers.

use crate::auth::Hash;
use crate::frame::{BNCS_HEADER, BNCS_MAX_FRAME};
use crate::wire::{Reader, Writer, codes, latin1};
use crate::{DecodeError, EncodeError, Secret};

/// Four character codes read as little-endian words.
pub const PLATFORM_IX86: u32 = u32::from_be_bytes(*b"IX86");
pub const PRODUCT_D2DV: u32 = u32::from_be_bytes(*b"D2DV");
pub const PRODUCT_D2XP: u32 = u32::from_be_bytes(*b"D2XP");
/// Version byte of the 1.14d client.
pub const VERSION_BYTE_114D: u32 = 0x0e;

/// Account and key counts above these are not anything the client asks for.
const MAX_ACCOUNTS: u32 = 4;
const MAX_KEYS: u32 = 32;
/// The client reads the news count as a signed byte and halts on a negative one.
const MAX_NEWS: usize = 127;
/// A classic client sends one key block, an expansion client two.
const MAX_CD_KEYS: u32 = 2;
/// What follows the length, product and public value in a key block: an unused word and the hash.
const CD_KEY_PROOF: usize = 24;

mod id {
    pub(super) const NULL: u8 = 0x00;
    pub(super) const STOP_ADV: u8 = 0x02;
    pub(super) const GET_ADV_LIST: u8 = 0x09;
    pub(super) const ENTER_CHAT: u8 = 0x0a;
    pub(super) const GET_CHANNEL_LIST: u8 = 0x0b;
    pub(super) const JOIN_CHANNEL: u8 = 0x0c;
    pub(super) const CHAT_COMMAND: u8 = 0x0e;
    pub(super) const CHAT_EVENT: u8 = 0x0f;
    pub(super) const LEAVE_CHAT: u8 = 0x10;
    pub(super) const LOCALE_INFO: u8 = 0x12;
    pub(super) const CHECK_AD: u8 = 0x15;
    pub(super) const CLICK_AD: u8 = 0x16;
    pub(super) const START_ADV: u8 = 0x1c;
    pub(super) const LEAVE_GAME: u8 = 0x1f;
    pub(super) const DISPLAY_AD: u8 = 0x21;
    pub(super) const NOTIFY_JOIN: u8 = 0x22;
    pub(super) const PING: u8 = 0x25;
    pub(super) const READ_USER_DATA: u8 = 0x26;
    pub(super) const WRITE_USER_DATA: u8 = 0x27;
    pub(super) const CHANGE_PASSWORD: u8 = 0x31;
    pub(super) const GET_FILE_TIME: u8 = 0x33;
    pub(super) const LOGON_RESPONSE_2: u8 = 0x3a;
    pub(super) const CREATE_ACCOUNT_2: u8 = 0x3d;
    pub(super) const LOGON_REALM_EX: u8 = 0x3e;
    pub(super) const QUERY_REALMS_2: u8 = 0x40;
    pub(super) const QUERY_AD_URL: u8 = 0x41;
    pub(super) const NEWS: u8 = 0x46;
    pub(super) const EXTRA_WORK: u8 = 0x4b;
    pub(super) const REQUIRED_WORK: u8 = 0x4c;
    pub(super) const AUTH_INFO: u8 = 0x50;
    pub(super) const AUTH_CHECK: u8 = 0x51;
    pub(super) const SET_EMAIL: u8 = 0x59;
    pub(super) const RESET_PASSWORD: u8 = 0x5a;
    pub(super) const CHANGE_EMAIL: u8 = 0x5b;
    pub(super) const REPORT_CRASH: u8 = 0x5d;
}

codes!(LogonResult {
    Ok = 0,
    NoSuchAccount = 1,
    WrongPassword = 2,
    Closed = 3,
    /// Closed, and the client shows the reason string that follows.
    ClosedWithReason = 6,
});
codes!(
    /// One client dialog per code (`Launcher.cpp`).
    CreateAccountResult {
        Ok = 0,
        NameTooShort = 1,
        InvalidCharacters = 2,
        BannedWord = 3,
        AlreadyExists = 4,
        StillBeingCreated = 5,
        TooFewAlphanumeric = 6,
        AdjacentPunctuation = 7,
        TooMuchPunctuation = 8,
    }
);
codes!(
    /// Unlike the logon, 0 is the failure here (`IncomingChangePassword`).
    ChangePasswordResult {
        Failed = 0,
        Changed = 1,
    }
);
codes!(
    /// The 0x010 bit of a key failure names the expansion key.
    AuthCheckResult {
        Passed = 0x000,
        UpgradeRequired = 0x100,
        WrongVersion = 0x101,
        DowngradeRequired = 0x102,
        InvalidKey = 0x200,
        KeyInUse = 0x201,
        KeyDisabled = 0x202,
        WrongProduct = 0x203,
        InvalidExpansionKey = 0x210,
        ExpansionKeyInUse = 0x211,
        ExpansionKeyDisabled = 0x212,
        WrongExpansionProduct = 0x213,
    }
);
codes!(ChatEventId {
    ShowUser = 0x01,
    Join = 0x02,
    Leave = 0x03,
    Whisper = 0x04,
    Talk = 0x05,
    Broadcast = 0x06,
    Channel = 0x07,
    UserFlags = 0x09,
    WhisperSent = 0x0a,
    ChannelFull = 0x0d,
    ChannelDoesNotExist = 0x0e,
    ChannelRestricted = 0x0f,
    Info = 0x12,
    Error = 0x13,
    Emote = 0x17,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthInfo {
    pub platform: u32,
    pub product: u32,
    pub version_byte: u32,
    pub language: u32,
    pub local_ip: [u8; 4],
    /// Minutes, UTC minus local.
    pub time_zone_bias: u32,
    pub locale_id: u32,
    pub language_id: u32,
    pub country_code: u32,
    pub country_name: String,
}

/// What one CD key block says about its key. The hash after it is skipped on decode: only
/// Blizzard can check it. The public value identifies the key, so `Debug` shows nothing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CdKey {
    /// Characters of the key: 16 or 26.
    pub length: u32,
    pub product: u32,
    pub public: u32,
}

impl std::fmt::Debug for CdKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CdKey(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMessage {
    Null,
    StopAdv,
    GetAdvList {
        conditions: [u32; 3],
        max_games: u32,
        name: String,
        password: String,
        statstring: String,
    },
    EnterChat {
        /// The character name on a realm, else empty or the account.
        username: String,
        statstring: Vec<u8>,
    },
    GetChannelList {
        product: u32,
    },
    JoinChannel {
        /// 1: first join, 2: forced, 4: expansion.
        flags: u32,
        channel: String,
    },
    ChatCommand {
        /// UTF-8 bytes, one per `char`.
        text: String,
    },
    LeaveChat,
    LocaleInfo,
    CheckAd {
        platform: u32,
        product: u32,
        last_ad: u32,
        timestamp: u32,
    },
    ClickAd {
        ad: u32,
        kind: u32,
    },
    /// The client reporting the game it created or joined.
    StartAdv {
        state: u32,
        elapsed: u32,
        game_type: u32,
        provider_version: u32,
        ladder_type: u32,
        name: String,
        password: String,
        statstring: String,
    },
    LeaveGame,
    DisplayAd {
        platform: u32,
        product: u32,
        ad: u32,
        file_name: String,
        url: String,
    },
    NotifyJoin {
        product: u32,
        version_byte: u32,
        name: String,
        password: String,
    },
    Ping(u32),
    ReadUserData {
        request_id: u32,
        accounts: Vec<String>,
        keys: Vec<String>,
    },
    /// `values` holds one value per account and key, account first.
    WriteUserData {
        accounts: Vec<String>,
        keys: Vec<String>,
        values: Vec<String>,
    },
    ChangePassword {
        client_token: u32,
        server_token: u32,
        old_proof: Hash,
        new_hash: Hash,
        username: String,
    },
    GetFileTime {
        request_id: u32,
        unknown: u32,
        file_name: String,
    },
    LogonResponse2 {
        client_token: u32,
        server_token: u32,
        proof: Hash,
        username: String,
    },
    CreateAccount2 {
        password_hash: Hash,
        username: String,
    },
    /// The proof is of [`crate::auth::REALM_PASSWORD`].
    LogonRealmEx {
        client_token: u32,
        proof: Hash,
        realm: String,
    },
    QueryRealms2,
    QueryAdUrl {
        ad: u32,
    },
    News {
        /// Newest entry the client has cached.
        since: u32,
    },
    ExtraWork,
    AuthInfo(AuthInfo),
    /// The key owner name is skipped on decode, and so is each key's hash; encoding writes them
    /// empty and as zeroes.
    AuthCheck {
        client_token: u32,
        exe_version: u32,
        exe_hash: u32,
        keys: Vec<CdKey>,
        spawn: u32,
        exe_info: String,
    },
    SetEmail {
        email: String,
    },
    ResetPassword {
        account: String,
        email: String,
    },
    ChangeEmail {
        account: String,
        old_email: String,
        new_email: String,
    },
    ReportCrash,
    Unknown {
        id: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Realm {
    /// The client skips this word.
    pub unknown: u32,
    pub name: String,
    pub description: String,
}

/// Where to reach the realm, and the ticket to present there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealmTicket {
    pub cookie: Secret<u32>,
    pub status: u32,
    pub chunk1: Secret<[u32; 2]>,
    /// Address octets in network order.
    pub address: [u8; 4],
    pub port: u16,
    pub chunk2: Secret<[u32; 12]>,
    pub unique_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealmLogon {
    Ok(Box<RealmTicket>),
    /// The client treats any 8 byte reply as a refusal.
    Failed {
        cookie: u32,
        status: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEvent {
    pub event: ChatEventId,
    pub flags: u32,
    pub ping: u32,
    pub ip: u32,
    pub account_number: u32,
    pub registration_authority: u32,
    pub username: String,
    /// Text, or the statstring for user events.
    pub text: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsEntry {
    /// 0 marks the message of the day.
    pub timestamp: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerMessage {
    Null,
    /// An empty game list; realm games are listed over MCP.
    AdvList {
        status: u32,
    },
    EnterChat {
        unique_name: String,
        statstring: Vec<u8>,
        account: String,
    },
    ChannelList(Vec<String>),
    ChatEvent(ChatEvent),
    Ad {
        id: u32,
        extension: u32,
        file_time: u64,
        file_name: String,
        url: String,
    },
    /// 0 is success.
    StartAdv {
        status: u32,
    },
    Ping(u32),
    UserData {
        request_id: u32,
        accounts: u32,
        keys: u32,
        values: Vec<String>,
    },
    ChangePassword(ChangePasswordResult),
    FileTime {
        request_id: u32,
        unknown: u32,
        file_time: u64,
        file_name: String,
    },
    Logon {
        result: LogonResult,
        reason: Option<String>,
    },
    CreateAccount(CreateAccountResult),
    RealmLogon(RealmLogon),
    Realms(Vec<Realm>),
    AdUrl {
        ad: u32,
        url: String,
    },
    News {
        last_logon: u32,
        oldest: u32,
        newest: u32,
        entries: Vec<NewsEntry>,
    },
    /// A file the client must download before it can continue.
    RequiredWork {
        file_name: String,
    },
    AuthInfo {
        /// 0 selects the password scheme this crate implements.
        logon_type: u32,
        server_token: u32,
        udp_value: u32,
        file_time: u64,
        archive_name: String,
        challenge: String,
    },
    AuthCheck {
        result: AuthCheckResult,
        info: String,
    },
    /// Asks the client to offer registering an email address.
    SetEmail,
    Unknown {
        id: u8,
    },
}

impl ClientMessage {
    pub fn decode(id: u8, body: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(body);
        Ok(match id {
            id::NULL => Self::Null,
            id::STOP_ADV => Self::StopAdv,
            id::GET_ADV_LIST => Self::GetAdvList {
                conditions: r.words()?,
                max_games: r.u32()?,
                name: r.text()?,
                password: r.text()?,
                statstring: r.text()?,
            },
            id::ENTER_CHAT => Self::EnterChat {
                username: r.text()?,
                statstring: r.bytes_z()?,
            },
            id::GET_CHANNEL_LIST => Self::GetChannelList { product: r.u32()? },
            id::JOIN_CHANNEL => Self::JoinChannel {
                flags: r.u32()?,
                channel: r.text()?,
            },
            id::CHAT_COMMAND => {
                // Whether the client's length counts the NUL is not certain, so both are read.
                let text = r.rest();
                let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                Self::ChatCommand {
                    text: latin1(&text[..end]),
                }
            }
            id::LEAVE_CHAT => Self::LeaveChat,
            id::LOCALE_INFO => Self::LocaleInfo,
            id::CHECK_AD => Self::CheckAd {
                platform: r.u32()?,
                product: r.u32()?,
                last_ad: r.u32()?,
                timestamp: r.u32()?,
            },
            id::CLICK_AD => Self::ClickAd {
                ad: r.u32()?,
                kind: r.u32()?,
            },
            id::START_ADV => Self::StartAdv {
                state: r.u32()?,
                elapsed: r.u32()?,
                game_type: r.u32()?,
                provider_version: r.u32()?,
                ladder_type: r.u32()?,
                name: r.text()?,
                password: r.text()?,
                statstring: r.text()?,
            },
            id::LEAVE_GAME => Self::LeaveGame,
            id::DISPLAY_AD => Self::DisplayAd {
                platform: r.u32()?,
                product: r.u32()?,
                ad: r.u32()?,
                file_name: r.text()?,
                url: r.text()?,
            },
            id::NOTIFY_JOIN => Self::NotifyJoin {
                product: r.u32()?,
                version_byte: r.u32()?,
                name: r.text()?,
                password: r.text()?,
            },
            id::PING => Self::Ping(r.u32()?),
            id::READ_USER_DATA => {
                let (accounts, keys) = decode_counts(&mut r)?;
                Self::ReadUserData {
                    request_id: r.u32()?,
                    accounts: r.texts(accounts)?,
                    keys: r.texts(keys)?,
                }
            }
            id::WRITE_USER_DATA => {
                let (accounts, keys) = decode_counts(&mut r)?;
                Self::WriteUserData {
                    accounts: r.texts(accounts)?,
                    keys: r.texts(keys)?,
                    values: r.texts(accounts * keys)?,
                }
            }
            id::CHANGE_PASSWORD => Self::ChangePassword {
                client_token: r.u32()?,
                server_token: r.u32()?,
                old_proof: Secret(r.array()?),
                new_hash: Secret(r.array()?),
                username: r.text()?,
            },
            id::GET_FILE_TIME => Self::GetFileTime {
                request_id: r.u32()?,
                unknown: r.u32()?,
                file_name: r.text()?,
            },
            id::LOGON_RESPONSE_2 => Self::LogonResponse2 {
                client_token: r.u32()?,
                server_token: r.u32()?,
                proof: Secret(r.array()?),
                username: r.text()?,
            },
            id::CREATE_ACCOUNT_2 => Self::CreateAccount2 {
                password_hash: Secret(r.array()?),
                username: r.text()?,
            },
            id::LOGON_REALM_EX => Self::LogonRealmEx {
                client_token: r.u32()?,
                proof: Secret(r.array()?),
                realm: r.text()?,
            },
            id::QUERY_REALMS_2 => Self::QueryRealms2,
            id::QUERY_AD_URL => Self::QueryAdUrl { ad: r.u32()? },
            id::NEWS => Self::News { since: r.u32()? },
            id::EXTRA_WORK => Self::ExtraWork,
            id::AUTH_INFO => {
                if r.u32()? != 0 {
                    return Err(DecodeError::Invalid("protocol id"));
                }
                Self::AuthInfo(AuthInfo {
                    platform: r.u32()?,
                    product: r.u32()?,
                    version_byte: r.u32()?,
                    language: r.u32()?,
                    local_ip: r.array()?,
                    time_zone_bias: r.u32()?,
                    locale_id: r.u32()?,
                    language_id: r.u32()?,
                    country_code: r.u32()?,
                    country_name: r.text()?,
                })
            }
            id::AUTH_CHECK => decode_auth_check(&mut r)?,
            id::SET_EMAIL => Self::SetEmail { email: r.text()? },
            id::RESET_PASSWORD => Self::ResetPassword {
                account: r.text()?,
                email: r.text()?,
            },
            id::CHANGE_EMAIL => Self::ChangeEmail {
                account: r.text()?,
                old_email: r.text()?,
                new_email: r.text()?,
            },
            id::REPORT_CRASH => Self::ReportCrash,
            id => Self::Unknown { id },
        })
    }

    pub fn id(&self) -> u8 {
        match self {
            Self::Null => id::NULL,
            Self::StopAdv => id::STOP_ADV,
            Self::GetAdvList { .. } => id::GET_ADV_LIST,
            Self::EnterChat { .. } => id::ENTER_CHAT,
            Self::GetChannelList { .. } => id::GET_CHANNEL_LIST,
            Self::JoinChannel { .. } => id::JOIN_CHANNEL,
            Self::ChatCommand { .. } => id::CHAT_COMMAND,
            Self::LeaveChat => id::LEAVE_CHAT,
            Self::LocaleInfo => id::LOCALE_INFO,
            Self::CheckAd { .. } => id::CHECK_AD,
            Self::ClickAd { .. } => id::CLICK_AD,
            Self::StartAdv { .. } => id::START_ADV,
            Self::LeaveGame => id::LEAVE_GAME,
            Self::DisplayAd { .. } => id::DISPLAY_AD,
            Self::NotifyJoin { .. } => id::NOTIFY_JOIN,
            Self::Ping(_) => id::PING,
            Self::ReadUserData { .. } => id::READ_USER_DATA,
            Self::WriteUserData { .. } => id::WRITE_USER_DATA,
            Self::ChangePassword { .. } => id::CHANGE_PASSWORD,
            Self::GetFileTime { .. } => id::GET_FILE_TIME,
            Self::LogonResponse2 { .. } => id::LOGON_RESPONSE_2,
            Self::CreateAccount2 { .. } => id::CREATE_ACCOUNT_2,
            Self::LogonRealmEx { .. } => id::LOGON_REALM_EX,
            Self::QueryRealms2 => id::QUERY_REALMS_2,
            Self::QueryAdUrl { .. } => id::QUERY_AD_URL,
            Self::News { .. } => id::NEWS,
            Self::ExtraWork => id::EXTRA_WORK,
            Self::AuthInfo(_) => id::AUTH_INFO,
            Self::AuthCheck { .. } => id::AUTH_CHECK,
            Self::SetEmail { .. } => id::SET_EMAIL,
            Self::ResetPassword { .. } => id::RESET_PASSWORD,
            Self::ChangeEmail { .. } => id::CHANGE_EMAIL,
            Self::ReportCrash => id::REPORT_CRASH,
            Self::Unknown { id } => *id,
        }
    }

    /// The whole frame.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::with_header(&[0; BNCS_HEADER]);
        match self {
            Self::GetAdvList {
                conditions,
                max_games,
                name,
                password,
                statstring,
            } => {
                w.words(conditions);
                w.u32(*max_games);
                w.text(name);
                w.text(password);
                w.text(statstring);
            }
            Self::EnterChat {
                username,
                statstring,
            } => {
                w.text(username);
                w.bytes_z(statstring);
            }
            Self::GetChannelList { product } => w.u32(*product),
            Self::JoinChannel { flags, channel } => {
                w.u32(*flags);
                w.text(channel);
            }
            Self::ChatCommand { text } => w.text(text),
            Self::CheckAd {
                platform,
                product,
                last_ad,
                timestamp,
            } => w.words(&[*platform, *product, *last_ad, *timestamp]),
            Self::ClickAd { ad, kind } => w.words(&[*ad, *kind]),
            Self::StartAdv {
                state,
                elapsed,
                game_type,
                provider_version,
                ladder_type,
                name,
                password,
                statstring,
            } => {
                w.words(&[
                    *state,
                    *elapsed,
                    *game_type,
                    *provider_version,
                    *ladder_type,
                ]);
                w.text(name);
                w.text(password);
                w.text(statstring);
            }
            Self::DisplayAd {
                platform,
                product,
                ad,
                file_name,
                url,
            } => {
                w.words(&[*platform, *product, *ad]);
                w.text(file_name);
                w.text(url);
            }
            Self::NotifyJoin {
                product,
                version_byte,
                name,
                password,
            } => {
                w.words(&[*product, *version_byte]);
                w.text(name);
                w.text(password);
            }
            Self::Ping(value) => w.u32(*value),
            Self::ReadUserData {
                request_id,
                accounts,
                keys,
            } => {
                encode_counts(&mut w, accounts.len(), keys.len());
                w.u32(*request_id);
                w.texts(accounts);
                w.texts(keys);
            }
            Self::WriteUserData {
                accounts,
                keys,
                values,
            } => {
                encode_counts(&mut w, accounts.len(), keys.len());
                if values.len() != accounts.len() * keys.len() {
                    w.fail(EncodeError::Invalid("value count"));
                }
                w.texts(accounts);
                w.texts(keys);
                w.texts(values);
            }
            Self::ChangePassword {
                client_token,
                server_token,
                old_proof,
                new_hash,
                username,
            } => {
                w.words(&[*client_token, *server_token]);
                w.raw(&old_proof.0);
                w.raw(&new_hash.0);
                w.text(username);
            }
            Self::GetFileTime {
                request_id,
                unknown,
                file_name,
            } => {
                w.words(&[*request_id, *unknown]);
                w.text(file_name);
            }
            Self::LogonResponse2 {
                client_token,
                server_token,
                proof,
                username,
            } => {
                w.words(&[*client_token, *server_token]);
                w.raw(&proof.0);
                w.text(username);
            }
            Self::CreateAccount2 {
                password_hash,
                username,
            } => {
                w.raw(&password_hash.0);
                w.text(username);
            }
            Self::LogonRealmEx {
                client_token,
                proof,
                realm,
            } => {
                w.u32(*client_token);
                w.raw(&proof.0);
                w.text(realm);
            }
            Self::QueryAdUrl { ad } => w.u32(*ad),
            Self::News { since } => w.u32(*since),
            Self::AuthInfo(info) => {
                w.words(&[
                    0,
                    info.platform,
                    info.product,
                    info.version_byte,
                    info.language,
                ]);
                w.raw(&info.local_ip);
                w.words(&[
                    info.time_zone_bias,
                    info.locale_id,
                    info.language_id,
                    info.country_code,
                ]);
                w.text(&info.country_name);
            }
            Self::AuthCheck {
                client_token,
                exe_version,
                exe_hash,
                keys,
                spawn,
                exe_info,
            } => {
                let count = w.count(keys.len());
                w.words(&[*client_token, *exe_version, *exe_hash, count, *spawn]);
                if count > MAX_CD_KEYS {
                    w.fail(EncodeError::Invalid("key count"));
                }
                for key in keys {
                    w.words(&[key.length, key.product, key.public]);
                    w.raw(&[0; CD_KEY_PROOF]);
                }
                w.text(exe_info);
                w.text("");
            }
            Self::SetEmail { email } => w.text(email),
            Self::ResetPassword { account, email } => {
                w.text(account);
                w.text(email);
            }
            Self::ChangeEmail {
                account,
                old_email,
                new_email,
            } => {
                w.text(account);
                w.text(old_email);
                w.text(new_email);
            }
            Self::Null
            | Self::StopAdv
            | Self::LeaveChat
            | Self::LocaleInfo
            | Self::LeaveGame
            | Self::QueryRealms2
            | Self::ExtraWork
            | Self::ReportCrash
            | Self::Unknown { .. } => {}
        }
        seal(w, self.id())
    }
}

impl ServerMessage {
    pub fn decode(id: u8, body: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(body);
        Ok(match id {
            id::NULL => Self::Null,
            id::GET_ADV_LIST => {
                if r.u32()? != 0 {
                    return Err(DecodeError::Invalid("game count"));
                }
                Self::AdvList { status: r.u32()? }
            }
            id::ENTER_CHAT => Self::EnterChat {
                unique_name: r.text()?,
                statstring: r.bytes_z()?,
                account: r.text()?,
            },
            id::GET_CHANNEL_LIST => {
                let mut channels = Vec::new();
                loop {
                    let channel = r.text()?;
                    if channel.is_empty() {
                        break Self::ChannelList(channels);
                    }
                    channels.push(channel);
                }
            }
            id::CHAT_EVENT => Self::ChatEvent(ChatEvent {
                event: r.u32()?.into(),
                flags: r.u32()?,
                ping: r.u32()?,
                ip: r.u32()?,
                account_number: r.u32()?,
                registration_authority: r.u32()?,
                username: r.text()?,
                text: r.bytes_z()?,
            }),
            id::CHECK_AD => Self::Ad {
                id: r.u32()?,
                extension: r.u32()?,
                file_time: r.u64()?,
                file_name: r.text()?,
                url: r.text()?,
            },
            id::START_ADV => Self::StartAdv { status: r.u32()? },
            id::PING => Self::Ping(r.u32()?),
            id::READ_USER_DATA => {
                let (accounts, keys) = (r.u32()?, r.u32()?);
                let total = check_counts(accounts, keys)?;
                Self::UserData {
                    accounts,
                    keys,
                    request_id: r.u32()?,
                    values: r.texts(total.0 * total.1)?,
                }
            }
            id::CHANGE_PASSWORD => Self::ChangePassword(r.u32()?.into()),
            id::GET_FILE_TIME => Self::FileTime {
                request_id: r.u32()?,
                unknown: r.u32()?,
                file_time: r.u64()?,
                file_name: r.text()?,
            },
            id::LOGON_RESPONSE_2 => Self::Logon {
                result: r.u32()?.into(),
                reason: if r.is_empty() { None } else { Some(r.text()?) },
            },
            id::CREATE_ACCOUNT_2 => Self::CreateAccount(r.u32()?.into()),
            id::LOGON_REALM_EX => Self::RealmLogon(decode_realm_logon(&mut r)?),
            id::QUERY_REALMS_2 => {
                r.u32()?;
                let count = r.u32()?;
                let mut realms = Vec::new();
                // Each pass consumes bytes or fails, so the count needs no separate bound.
                for _ in 0..count {
                    realms.push(Realm {
                        unknown: r.u32()?,
                        name: r.text()?,
                        description: r.text()?,
                    });
                }
                Self::Realms(realms)
            }
            id::QUERY_AD_URL => Self::AdUrl {
                ad: r.u32()?,
                url: r.text()?,
            },
            id::NEWS => {
                let count = r.u8()?;
                let (last_logon, oldest, newest) = (r.u32()?, r.u32()?, r.u32()?);
                let entries = (0..count)
                    .map(|_| {
                        Ok(NewsEntry {
                            timestamp: r.u32()?,
                            message: r.text()?,
                        })
                    })
                    .collect::<Result<_, DecodeError>>()?;
                Self::News {
                    last_logon,
                    oldest,
                    newest,
                    entries,
                }
            }
            id::REQUIRED_WORK => Self::RequiredWork {
                file_name: r.text()?,
            },
            id::AUTH_INFO => Self::AuthInfo {
                logon_type: r.u32()?,
                server_token: r.u32()?,
                udp_value: r.u32()?,
                file_time: r.u64()?,
                archive_name: r.text()?,
                challenge: r.text()?,
            },
            id::AUTH_CHECK => Self::AuthCheck {
                result: r.u32()?.into(),
                info: r.text()?,
            },
            id::SET_EMAIL => Self::SetEmail,
            id => Self::Unknown { id },
        })
    }

    pub fn id(&self) -> u8 {
        match self {
            Self::Null => id::NULL,
            Self::AdvList { .. } => id::GET_ADV_LIST,
            Self::EnterChat { .. } => id::ENTER_CHAT,
            Self::ChannelList(_) => id::GET_CHANNEL_LIST,
            Self::ChatEvent(_) => id::CHAT_EVENT,
            Self::Ad { .. } => id::CHECK_AD,
            Self::StartAdv { .. } => id::START_ADV,
            Self::Ping(_) => id::PING,
            Self::UserData { .. } => id::READ_USER_DATA,
            Self::ChangePassword(_) => id::CHANGE_PASSWORD,
            Self::FileTime { .. } => id::GET_FILE_TIME,
            Self::Logon { .. } => id::LOGON_RESPONSE_2,
            Self::CreateAccount(_) => id::CREATE_ACCOUNT_2,
            Self::RealmLogon(_) => id::LOGON_REALM_EX,
            Self::Realms(_) => id::QUERY_REALMS_2,
            Self::AdUrl { .. } => id::QUERY_AD_URL,
            Self::News { .. } => id::NEWS,
            Self::RequiredWork { .. } => id::REQUIRED_WORK,
            Self::AuthInfo { .. } => id::AUTH_INFO,
            Self::AuthCheck { .. } => id::AUTH_CHECK,
            Self::SetEmail => id::SET_EMAIL,
            Self::Unknown { id } => *id,
        }
    }

    /// The whole frame.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::with_header(&[0; BNCS_HEADER]);
        match self {
            Self::AdvList { status } => w.words(&[0, *status]),
            Self::EnterChat {
                unique_name,
                statstring,
                account,
            } => {
                w.text(unique_name);
                w.bytes_z(statstring);
                w.text(account);
            }
            Self::ChannelList(channels) => {
                if channels.iter().any(String::is_empty) {
                    w.fail(EncodeError::Invalid("channel name"));
                }
                w.texts(channels);
                w.text("");
            }
            Self::ChatEvent(event) => {
                w.words(&[
                    event.event.code(),
                    event.flags,
                    event.ping,
                    event.ip,
                    event.account_number,
                    event.registration_authority,
                ]);
                w.text(&event.username);
                w.bytes_z(&event.text);
            }
            Self::Ad {
                id,
                extension,
                file_time,
                file_name,
                url,
            } => {
                w.words(&[*id, *extension]);
                w.u64(*file_time);
                w.text(file_name);
                w.text(url);
            }
            Self::StartAdv { status } => w.u32(*status),
            Self::Ping(value) => w.u32(*value),
            Self::UserData {
                request_id,
                accounts,
                keys,
                values,
            } => {
                w.words(&[*accounts, *keys, *request_id]);
                match check_counts(*accounts, *keys) {
                    Ok((accounts, keys)) if values.len() == accounts * keys => w.texts(values),
                    _ => w.fail(EncodeError::Invalid("value count")),
                }
            }
            Self::ChangePassword(result) => w.u32(result.code()),
            Self::FileTime {
                request_id,
                unknown,
                file_time,
                file_name,
            } => {
                w.words(&[*request_id, *unknown]);
                w.u64(*file_time);
                w.text(file_name);
            }
            Self::Logon { result, reason } => {
                w.u32(result.code());
                if let Some(reason) = reason {
                    w.text(reason);
                }
            }
            Self::CreateAccount(result) => w.u32(result.code()),
            Self::RealmLogon(logon) => encode_realm_logon(&mut w, logon),
            Self::Realms(realms) => {
                w.u32(0);
                let count = w.count(realms.len());
                w.u32(count);
                for realm in realms {
                    w.u32(realm.unknown);
                    w.text(&realm.name);
                    w.text(&realm.description);
                }
            }
            Self::AdUrl { ad, url } => {
                w.u32(*ad);
                w.text(url);
            }
            Self::News {
                last_logon,
                oldest,
                newest,
                entries,
            } => {
                if entries.len() > MAX_NEWS {
                    w.fail(EncodeError::TooLarge);
                }
                let count = w.count(entries.len());
                w.u8(count);
                w.words(&[*last_logon, *oldest, *newest]);
                for entry in entries {
                    w.u32(entry.timestamp);
                    w.text(&entry.message);
                }
            }
            Self::RequiredWork { file_name } => w.text(file_name),
            Self::AuthInfo {
                logon_type,
                server_token,
                udp_value,
                file_time,
                archive_name,
                challenge,
            } => {
                w.words(&[*logon_type, *server_token, *udp_value]);
                w.u64(*file_time);
                w.text(archive_name);
                w.text(challenge);
            }
            Self::AuthCheck { result, info } => {
                w.u32(result.code());
                w.text(info);
            }
            Self::Null | Self::SetEmail | Self::Unknown { .. } => {}
        }
        seal(w, self.id())
    }
}

fn seal(w: Writer, id: u8) -> Result<Vec<u8>, EncodeError> {
    let mut frame = w.finish(BNCS_MAX_FRAME)?;
    let length = u16::try_from(frame.len()).map_err(|_| EncodeError::TooLarge)?;
    frame[0] = 0xff;
    frame[1] = id;
    frame[2..BNCS_HEADER].copy_from_slice(&length.to_le_bytes());
    Ok(frame)
}

fn check_counts(accounts: u32, keys: u32) -> Result<(usize, usize), DecodeError> {
    if accounts > MAX_ACCOUNTS || keys > MAX_KEYS {
        return Err(DecodeError::Invalid("user data count"));
    }
    let size = |n: u32| usize::try_from(n).map_err(|_| DecodeError::Invalid("user data count"));
    Ok((size(accounts)?, size(keys)?))
}

fn decode_counts(r: &mut Reader<'_>) -> Result<(usize, usize), DecodeError> {
    check_counts(r.u32()?, r.u32()?)
}

fn encode_counts(w: &mut Writer, accounts: usize, keys: usize) {
    let accounts = w.count(accounts);
    let keys = w.count(keys);
    if check_counts(accounts, keys).is_err() {
        w.fail(EncodeError::Invalid("user data count"));
    }
    w.words(&[accounts, keys]);
}

fn decode_auth_check(r: &mut Reader<'_>) -> Result<ClientMessage, DecodeError> {
    let client_token = r.u32()?;
    let exe_version = r.u32()?;
    let exe_hash = r.u32()?;
    let key_count = r.u32()?;
    let spawn = r.u32()?;
    if key_count > MAX_CD_KEYS {
        return Err(DecodeError::Invalid("key count"));
    }
    let mut keys = Vec::new();
    for _ in 0..key_count {
        keys.push(CdKey {
            length: r.u32()?,
            product: r.u32()?,
            public: r.u32()?,
        });
        r.take(CD_KEY_PROOF)?;
    }
    let exe_info = r.text()?;
    r.bytes_z()?;
    Ok(ClientMessage::AuthCheck {
        client_token,
        exe_version,
        exe_hash,
        keys,
        spawn,
        exe_info,
    })
}

fn encode_realm_logon(w: &mut Writer, logon: &RealmLogon) {
    match logon {
        RealmLogon::Failed { cookie, status } => w.words(&[*cookie, *status]),
        RealmLogon::Ok(ticket) => {
            w.words(&[ticket.cookie.0, ticket.status]);
            w.words(&ticket.chunk1.0);
            w.raw(&ticket.address);
            // Network order, then two bytes the client overwrites.
            w.raw(&ticket.port.to_be_bytes());
            w.u16(0);
            w.words(&ticket.chunk2.0);
            w.text(&ticket.unique_name);
        }
    }
}

fn decode_realm_logon(r: &mut Reader<'_>) -> Result<RealmLogon, DecodeError> {
    let cookie = r.u32()?;
    let status = r.u32()?;
    if r.is_empty() {
        return Ok(RealmLogon::Failed { cookie, status });
    }
    let chunk1 = Secret(r.words()?);
    let address = r.array()?;
    let port = u16::from_be_bytes(r.array()?);
    r.u16()?;
    Ok(RealmLogon::Ok(Box::new(RealmTicket {
        cookie: Secret(cookie),
        status,
        chunk1,
        address,
        port,
        chunk2: Secret(r.words()?),
        unique_name: r.text()?,
    })))
}
