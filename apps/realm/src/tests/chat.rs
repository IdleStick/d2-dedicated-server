//! Who may do what in a channel, and whom an ignore silences.

use std::time::Duration;

use realm_bnet::bncs::{ChatEvent, ChatEventId, ClientMessage, LogonResult, ServerMessage};
use realm_persistence::AccountRepository;
use realm_scripted_client::Client;

use super::client::Harness;
use super::store::MemoryStore;
use crate::limits::Limits;

const OPERATOR: u32 = 0x02;
const SQUELCHED: u32 = 0x20;

/// The harness with room for a whole conversation.
async fn harness(store: &MemoryStore) -> Harness {
    let limits = Limits {
        chat_burst: 200,
        ..Limits::default()
    };
    Harness::start(store.clone(), limits).await
}

struct Player(Client);

impl Player {
    /// Logs in, enters the lobby and reads up to the own name in the default channel.
    async fn enter(harness: &Harness, account: &str) -> Self {
        let mut client = Client::connect(harness.address).await.unwrap();
        client.create_account(account, "pw").await.unwrap();
        assert_eq!(client.log_on(account, "pw").await.unwrap(), LogonResult::Ok);
        let mut player = Self(client);
        let enter = ClientMessage::EnterChat {
            username: String::new(),
            statstring: Vec::new(),
        };
        player.0.send(enter).await.unwrap();
        let join = ClientMessage::JoinChannel {
            flags: 5,
            channel: "Diablo II".to_owned(),
        };
        player.0.send(join).await.unwrap();
        player.until(ChatEventId::ShowUser, account).await;
        player
    }

    async fn say(&mut self, text: &str) {
        let text = text.to_owned();
        let command = ClientMessage::ChatCommand { text };
        self.0.send(command).await.unwrap();
    }

    async fn event(&mut self) -> ChatEvent {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(10), self.0.receive());
            if let ServerMessage::ChatEvent(event) = message.await.unwrap().unwrap() {
                return event;
            }
        }
    }

    /// Skips to the next event of this kind about this user.
    async fn until(&mut self, kind: ChatEventId, username: &str) -> ChatEvent {
        loop {
            let event = self.event().await;
            if event.event == kind && event.username == username {
                return event;
            }
        }
    }

    /// Skips to the next line the realm itself says.
    async fn told(&mut self) -> String {
        loop {
            let event = self.event().await;
            if matches!(event.event, ChatEventId::Info | ChatEventId::Error) {
                return String::from_utf8(event.text).unwrap();
            }
        }
    }

    async fn answer(&mut self, command: &str) -> String {
        self.say(command).await;
        self.told().await
    }

    /// Joins and reads up to the own name in the list; returns its flags.
    async fn join(&mut self, channel: &str, own: &str) -> u32 {
        self.say(&format!("/join {channel}")).await;
        self.until(ChatEventId::Channel, "").await;
        self.until(ChatEventId::ShowUser, own).await.flags
    }
}

#[tokio::test]
async fn the_operator_of_a_private_channel_and_who_follows() {
    let harness = harness(&MemoryStore::default()).await;
    let mut ann = Player::enter(&harness, "Ann").await;
    let mut bob = Player::enter(&harness, "Bob").await;
    let mut cal = Player::enter(&harness, "Cal").await;
    assert_eq!(ann.join("den", "Ann").await, OPERATOR);
    assert_eq!(bob.join("Den", "Bob").await, 0);
    cal.join("den", "Cal").await;

    for command in ["/kick Ann", "/ban Ann", "/designate Cal", "/unban Cal"] {
        assert_eq!(bob.answer(command).await, "You are not a channel operator.");
    }
    assert_eq!(
        bob.answer("/resign").await,
        "You are not the channel operator."
    );

    assert_eq!(
        ann.answer("/designate Bob").await,
        "Bob will be the next channel operator."
    );
    assert_eq!(
        ann.answer("/ban Cal being rude").await,
        "Cal was banned from the channel by Ann. (being rude)"
    );
    assert_eq!(
        cal.told().await,
        "Ann banned you from the channel. (being rude)"
    );
    assert_eq!(cal.until(ChatEventId::Channel, "").await.text, b"The Void");
    assert_eq!(
        cal.answer("/join den").await,
        "You are banned from that channel."
    );

    assert_eq!(
        ann.answer("/resign").await,
        "You are no longer the channel operator."
    );
    let flags = bob.until(ChatEventId::UserFlags, "Bob").await.flags;
    assert_eq!(flags, OPERATOR);
    assert_eq!(bob.until(ChatEventId::UserFlags, "Ann").await.flags, 0);
    // The ban outlives the operator who made it.
    assert_eq!(
        cal.answer("/join den").await,
        "You are banned from that channel."
    );
    bob.say("/unban *Cal").await;
    assert_eq!(bob.told().await, "Cal was unbanned.");
    assert_eq!(cal.join("den", "Cal").await, 0);

    assert_eq!(ann.told().await, "Cal was unbanned.");

    // Without a designated one nobody follows.
    bob.say("/join elsewhere").await;
    bob.until(ChatEventId::Channel, "").await;
    assert_eq!(
        ann.answer("/kick Cal").await,
        "You are not a channel operator."
    );
    harness.stop().await;
}

#[tokio::test]
async fn a_realm_moderator_moderates_everywhere_and_stays() {
    let store = MemoryStore::default();
    store.make_chat_moderator("Mod");
    let harness = harness(&store).await;
    let mut ann = Player::enter(&harness, "Ann").await;
    let mut moderator = Player::enter(&harness, "Mod").await;
    ann.join("den", "Ann").await;
    assert_eq!(moderator.join("den", "Mod").await, OPERATOR);

    for command in ["/kick Mod", "/ban *Mod"] {
        assert_eq!(
            ann.answer(command).await,
            "You cannot kick or ban a realm moderator."
        );
    }
    moderator.say("/kick Ann").await;
    assert_eq!(ann.told().await, "Mod kicked you from the channel.");

    // A public channel has no operator, but this account moderates it too.
    let mut bob = Player::enter(&harness, "Bob").await;
    assert_eq!(bob.join("Trade", "Bob").await, 0);
    moderator.join("Trade", "Mod").await;
    moderator.say("/ban Bob").await;
    assert_eq!(bob.told().await, "Mod banned you from the channel.");
    harness.stop().await;
}

#[tokio::test]
async fn a_tick_reaches_somebody_online() {
    let store = MemoryStore::default();
    let harness = harness(&store).await;
    let mut ann = Player::enter(&harness, "Ann").await;
    let id = store.find_account("ann").await.unwrap().unwrap().id;
    *harness.control.moderators.lock().unwrap() = Some(vec![id]);
    let shown = ann.until(ChatEventId::UserFlags, "Ann").await;
    assert_eq!(shown.flags, OPERATOR);
    *harness.control.moderators.lock().unwrap() = Some(Vec::new());
    assert_eq!(ann.until(ChatEventId::UserFlags, "Ann").await.flags, 0);
    harness.stop().await;
}

#[tokio::test]
async fn an_ignored_account_is_not_heard_wherever_it_goes() {
    let harness = harness(&MemoryStore::default()).await;
    let mut dan = Player::enter(&harness, "Dan").await;
    let mut eve = Player::enter(&harness, "Eve").await;
    // What the client's squelch button sends.
    dan.say("/squelch *Eve").await;
    assert_eq!(dan.told().await, "Eve is now ignored.");
    let shown = dan.until(ChatEventId::UserFlags, "Eve").await;
    assert_eq!(shown.flags, SQUELCHED);

    dan.join("den", "Dan").await;
    assert_eq!(eve.join("den", "Eve").await, 0);
    for text in ["hello", "/me waves", "/w Dan psst"] {
        eve.say(text).await;
    }
    // Eve sees the whisper go out; by then the realm has handled all three.
    eve.until(ChatEventId::WhisperSent, "Dan").await;
    dan.say("/whoami").await;
    dan.until(ChatEventId::Join, "Eve").await;
    let next = dan.event().await;
    assert_eq!(next.event, ChatEventId::Info, "{next:?}");

    dan.say("/unsquelch *Eve").await;
    assert_eq!(dan.told().await, "Eve is no longer ignored.");
    eve.say("again").await;
    assert_eq!(dan.until(ChatEventId::Talk, "Eve").await.text, b"again");
    harness.stop().await;
}

#[tokio::test]
async fn who_and_whois_say_where_people_are() {
    let harness = harness(&MemoryStore::default()).await;
    let mut ann = Player::enter(&harness, "Ann").await;
    let mut bob = Player::enter(&harness, "Bob").await;
    ann.join("Den", "Ann").await;
    assert_eq!(bob.answer("/who den").await, "Users in channel Den:");
    assert_eq!(bob.told().await, "Ann");
    assert_eq!(
        bob.answer("/whereis ann").await,
        "Ann is using Diablo II Lord of Destruction in the channel Den."
    );
    assert_eq!(
        bob.answer("/who nowhere").await,
        "That channel does not exist."
    );
    assert_eq!(
        bob.answer("/whois nobody").await,
        "That user is not logged on."
    );
    harness.stop().await;
}
