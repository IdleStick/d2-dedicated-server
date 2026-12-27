//! The lobby: channels and who moderates them, talk, emotes, whispers and the commands about
//! other players.

use std::collections::HashMap;

use realm_bnet::bncs::{ChatEvent, ChatEventId, PRODUCT_D2XP, ServerMessage};
use realm_bnet::statstring;
use realm_domain::AccountId;
use realm_internal_api::{ApiError, Refusal, SetPlayers};

use crate::characters::portrait;
use crate::registry::{Registry, Session, SessionId, State};

const DEFAULT_CHANNEL: &str = "Diablo II";
const DEFAULT_EXPANSION_CHANNEL: &str = "Lord of Destruction";
/// What `/whois` calls the programs, as Battle.net does.
const CLASSIC_PRODUCT: &str = "Diablo II";
const EXPANSION_PRODUCT: &str = "Diablo II Lord of Destruction";
/// The client draws the channel it first joined by itself, so the defaults are not listed again.
pub(crate) const PUBLIC_CHANNELS: [&str; 2] = ["Trade", "Hardcore"];
/// The client's channel name buffer.
const MAX_CHANNEL_NAME: usize = 31;
/// Keeps the burst of one join well inside a connection's queue.
const MAX_CHANNEL_USERS: usize = 40;
const MAX_CHAT_TEXT: usize = 255;
/// `SID_JOINCHANNEL` flag of the join the client makes by itself on entering the lobby.
const FIRST_JOIN: u32 = 0x1;
const PUBLIC_CHANNEL_FLAG: u32 = 0x1;
const UNKNOWN_COMMAND: &str = "That is not a valid command.";
/// Where the kicked and the banned go: nobody there sees or hears anybody.
const VOID_CHANNEL: &str = "The Void";
/// `SID_CHATEVENT` user flags. The client draws an operator's badge instead of the character, and
/// an aura and the button that lifts it around a squelched user.
const OPERATOR_FLAG: u32 = 0x02;
const SQUELCHED_FLAG: u32 = 0x20;
/// Realm policy: the lists live in memory and names for them come from the network.
const MAX_IGNORED: usize = 50;
const MAX_BANS: usize = 50;
/// Keeps each line of `/who` within what the client prints.
const NAMES_PER_LINE: usize = 2;
const HELP: [&str; 6] = [
    "/w <name> <message>, /me <action>, /join <channel>",
    "/who <channel>, /whois <name>, /whoami",
    "/ignore <name>, /unignore <name>",
    "Operators: /kick <name> [reason], /ban <name> [reason]",
    "Operators: /unban <name>, /designate <name>, /resign",
    "In a game, if the realm allows it: /players <1-8>",
];
const NOT_LOGGED_ON: &str = "That user is not logged on.";
const NOT_OPERATOR: &str = "You are not a channel operator.";
const NOT_IN_CHANNEL: &str = "That user is not in this channel.";

/// Accounts somebody put on a list, each with its name, by which it can be taken off again.
pub(crate) type Listed = HashMap<AccountId, String>;

/// What a channel remembers for as long as somebody is in it.
#[derive(Default)]
pub(crate) struct Channel {
    /// Whoever opened a private channel, or whom that one handed it to.
    operator: Option<SessionId>,
    designated: Option<SessionId>,
    banned: Listed,
}

/// The game a session went to from the lobby.
pub(crate) struct InGame {
    name: String,
    /// Without a password, so that others may be told its name.
    open: bool,
}

fn event(event: ChatEventId, flags: u32, username: &str, text: &[u8]) -> ServerMessage {
    ServerMessage::ChatEvent(ChatEvent {
        event,
        flags,
        ping: 0,
        ip: 0,
        account_number: 0,
        registration_authority: 0,
        username: username.to_owned(),
        text: text.to_vec(),
    })
}

/// The wire bytes of a decoded string, which holds one byte per `char`.
fn bytes(text: &str) -> Vec<u8> {
    text.chars().filter_map(|c| u8::try_from(c).ok()).collect()
}

fn printable(text: &str) -> bool {
    !text.chars().any(|c| c.is_ascii_control())
}

fn key(channel: &str) -> String {
    channel.to_ascii_lowercase()
}

/// A channel that no player owns.
fn is_public(channel: &str) -> bool {
    [DEFAULT_CHANNEL, DEFAULT_EXPANSION_CHANNEL, VOID_CHANNEL]
        .iter()
        .chain(&PUBLIC_CHANNELS)
        .any(|public| public.eq_ignore_ascii_case(channel))
}

fn character_part(session: &Session) -> &str {
    session.chat_name.split('*').next().unwrap_or_default()
}

/// The entry of `list` that `name` means, by account, or else by whoever `found` under it.
fn listed(list: &Listed, name: &str, found: Option<AccountId>) -> Option<AccountId> {
    let account = name.rsplit('*').next().unwrap_or_default();
    list.iter()
        .find_map(|(&id, listed)| listed.eq_ignore_ascii_case(account).then_some(id))
        .or_else(|| found.filter(|id| list.contains_key(id)))
}

/// The name and what follows it, such as a reason.
fn name_and_rest(text: &str) -> (&str, &str) {
    let text = text.trim();
    let (name, rest) = text.split_once(' ').unwrap_or((text, ""));
    (name, rest.trim())
}

impl State {
    /// The members of a channel, by name without regard to case. The Void has none to show.
    fn members(&self, channel: &str) -> impl Iterator<Item = SessionId> {
        let void = channel.eq_ignore_ascii_case(VOID_CHANNEL);
        self.sessions.iter().filter_map(move |(&id, session)| {
            let own = session.channel.as_deref()?;
            (!void && own.eq_ignore_ascii_case(channel)).then_some(id)
        })
    }

    fn ignores(&self, who: SessionId, whom: SessionId) -> bool {
        matches!(
            (self.sessions.get(&who), self.sessions.get(&whom)),
            (Some(who), Some(whom)) if who.ignored.contains_key(&whom.account)
        )
    }

    fn is_operator(&self, id: SessionId) -> bool {
        self.sessions.get(&id).is_some_and(|session| {
            session.realm_moderator
                || session.channel.as_deref().is_some_and(|channel| {
                    let channel = self.channels.get(&key(channel));
                    channel.is_some_and(|channel| channel.operator == Some(id))
                })
        })
    }

    /// Shows `viewer` something of `subject`, with the flags it has for this viewer. Without a
    /// text of its own the event describes the subject.
    fn show(&self, viewer: SessionId, kind: ChatEventId, subject: SessionId, text: Option<&[u8]>) {
        let Some(session) = self.sessions.get(&subject) else {
            return;
        };
        let mut flags = 0;
        if self.is_operator(subject) {
            flags |= OPERATOR_FLAG;
        }
        if self.ignores(viewer, subject) {
            flags |= SQUELCHED_FLAG;
        }
        let text = text.unwrap_or(&session.statstring);
        self.tell(viewer, &event(kind, flags, &session.chat_name, text));
    }

    /// Tells a channel that a member's flags changed.
    fn refresh(&self, subject: SessionId) {
        let Some(channel) = self
            .sessions
            .get(&subject)
            .and_then(|s| s.channel.as_deref())
        else {
            return;
        };
        for member in self.members(channel) {
            self.show(member, ChatEventId::UserFlags, subject, None);
        }
    }

    fn tell(&self, to: SessionId, message: &ServerMessage) {
        if let Some(session) = self.sessions.get(&to) {
            session.outbox.bncs(message);
        }
    }

    /// A line of the realm itself. Names in it are one byte per `char`.
    fn info(&self, to: SessionId, kind: ChatEventId, text: &str) {
        self.tell(to, &event(kind, 0, "", &bytes(text)));
    }

    pub(crate) fn leave_channel(&mut self, id: SessionId) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        let Some(channel) = session.channel.take() else {
            return;
        };
        let leave = event(ChatEventId::Leave, 0, &session.chat_name, b"");
        for member in self.members(&channel) {
            self.tell(member, &leave);
        }
        // The last one out closes the channel, and with it its bans.
        if self.members(&channel).next().is_none() {
            self.channels.remove(&key(&channel));
        } else if let Some(state) = self.channels.get_mut(&key(&channel))
            && state.operator == Some(id)
        {
            self.hand_over(&channel);
        }
    }

    /// Takes the operator's place from whoever has it and gives it to the designated one, if
    /// that one is there, else to nobody.
    fn hand_over(&mut self, channel: &str) {
        let designated = self
            .channels
            .get_mut(&key(channel))
            .and_then(|state| state.designated.take());
        let next = designated.filter(|&next| self.members(channel).any(|member| member == next));
        if let Some(state) = self.channels.get_mut(&key(channel)) {
            state.operator = next;
        }
        if let Some(next) = next {
            self.refresh(next);
            let text = "You are now the channel operator.";
            self.info(next, ChatEventId::Info, text);
        }
    }

    fn join_channel(&mut self, id: SessionId, wanted: &str) {
        if wanted.is_empty() || wanted.chars().count() > MAX_CHANNEL_NAME || !printable(wanted) {
            return self.info(id, ChatEventId::Error, "That is not a valid channel name.");
        }
        // The spelling of whoever is there already, else the one asked for.
        let channel = self
            .members(wanted)
            .find_map(|member| self.sessions.get(&member)?.channel.clone())
            .unwrap_or_else(|| wanted.to_owned());
        let Some(session) = self.sessions.get(&id) else {
            return;
        };
        let banned = !session.realm_moderator
            && self
                .channels
                .get(&key(&channel))
                .is_some_and(|state| state.banned.contains_key(&session.account));
        if banned {
            let nowhere = session.channel.is_none();
            self.info(id, ChatEventId::Error, "You are banned from that channel.");
            // A client that just entered the lobby must be somewhere.
            if nowhere {
                self.join_channel(id, VOID_CHANNEL);
            }
            return;
        }
        let already = self.members(&channel).any(|member| member == id);
        if !already && self.members(&channel).count() >= MAX_CHANNEL_USERS {
            return self.info(id, ChatEventId::ChannelFull, &channel);
        }
        self.leave_channel(id);
        let opened = !is_public(&channel) && self.members(&channel).next().is_none();
        let state = self.channels.entry(key(&channel)).or_default();
        if opened {
            state.operator = Some(id);
        }
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        session.channel = Some(channel.clone());
        session.game = None;
        self.tell(
            id,
            &event(
                ChatEventId::Channel,
                PUBLIC_CHANNEL_FLAG,
                "",
                &bytes(&channel),
            ),
        );
        // Itself among them: the client counts and names itself from this list.
        for member in self.members(&channel) {
            self.show(id, ChatEventId::ShowUser, member, None);
            if member != id {
                self.show(member, ChatEventId::Join, id, None);
            }
        }
    }

    /// The session a player names: `*account`, or a character, an account or both.
    fn find_user(&self, name: &str) -> Option<SessionId> {
        let find = |matches: &dyn Fn(&Session) -> bool| {
            self.sessions
                .iter()
                .find_map(|(&id, session)| matches(session).then_some(id))
        };
        if let Some(account) = name.strip_prefix('*') {
            return find(&|s| s.account_name.eq_ignore_ascii_case(account));
        }
        // A character first, as the client writes an account with a star.
        find(&|s| character_part(s).eq_ignore_ascii_case(name))
            .or_else(|| find(&|s| s.account_name.eq_ignore_ascii_case(name)))
            .or_else(|| find(&|s| s.chat_name.eq_ignore_ascii_case(name)))
    }

    fn whisper(&self, from: SessionId, rest: &str) {
        let Some((name, text)) = rest.split_once(' ') else {
            return self.info(from, ChatEventId::Error, "Use /w <name> <message>.");
        };
        let found = self.find_user(name);
        let (Some(sender), Some((to, target))) = (
            self.sessions.get(&from),
            found.and_then(|to| Some((to, self.sessions.get(&to)?))),
        ) else {
            return self.info(from, ChatEventId::Error, NOT_LOGGED_ON);
        };
        let text = bytes(text);
        // Whoever is ignored sees the whisper go out as any other.
        if !target.ignored.contains_key(&sender.account) {
            self.show(to, ChatEventId::Whisper, from, Some(&text));
        }
        self.show(from, ChatEventId::WhisperSent, to, Some(&text));
    }

    /// Sends talk or an emote to the sender's channel. Talk is not echoed: the client shows its
    /// own.
    fn say(&self, from: SessionId, kind: ChatEventId, text: &str) {
        let Some(sender) = self.sessions.get(&from) else {
            return;
        };
        let Some(channel) = sender.channel.as_deref() else {
            return;
        };
        if channel.eq_ignore_ascii_case(VOID_CHANNEL) {
            let nobody = "Nobody hears you in this channel.";
            return self.info(from, ChatEventId::Error, nobody);
        }
        let text = bytes(text);
        for member in self.members(channel) {
            if (member != from || kind == ChatEventId::Emote) && !self.ignores(member, from) {
                self.show(member, kind, from, Some(&text));
            }
        }
    }

    fn who(&self, to: SessionId, wanted: &str) {
        let wanted = wanted.trim();
        if wanted.is_empty() {
            return self.info(to, ChatEventId::Error, "Use /who <channel>.");
        }
        let members: Vec<&Session> = self
            .members(wanted)
            .filter_map(|member| self.sessions.get(&member))
            .collect();
        let Some(channel) = members.first().and_then(|s| s.channel.as_deref()) else {
            return self.info(to, ChatEventId::Error, "That channel does not exist.");
        };
        self.info(
            to,
            ChatEventId::Info,
            &format!("Users in channel {channel}:"),
        );
        let mut names: Vec<&str> = members.iter().map(|s| s.chat_name.as_str()).collect();
        names.sort_unstable_by_key(|name| name.to_ascii_lowercase());
        for line in names.chunks(NAMES_PER_LINE) {
            self.info(to, ChatEventId::Info, &line.join(", "));
        }
    }

    /// Says where a player is, in Battle.net's words: `Hero (*account) is using ...`. The name of
    /// a game with a password is not told.
    fn whois(&self, to: SessionId, subject: SessionId) {
        let Some(session) = self.sessions.get(&subject) else {
            return self.info(to, ChatEventId::Error, NOT_LOGGED_ON);
        };
        let start = if to == subject {
            format!("You are {}, using", session.chat_name)
        } else if let Some((hero, account)) = session.chat_name.split_once('*') {
            format!("{hero} (*{account}) is using")
        } else {
            format!("{} is using", session.chat_name)
        };
        let product = if session.product == PRODUCT_D2XP {
            EXPANSION_PRODUCT
        } else {
            CLASSIC_PRODUCT
        };
        let place = match (&session.game, &session.channel) {
            (Some(game), _) if game.open => format!(" in the game {}", game.name),
            (Some(_), _) => " in a private game".to_owned(),
            (None, Some(channel)) => format!(" in the channel {channel}"),
            (None, None) => String::new(),
        };
        let text = format!("{start} {product}{place}.");
        self.info(to, ChatEventId::Info, &text);
    }

    fn ignore(&mut self, from: SessionId, name: &str) {
        let name = name.trim();
        let Some(target) = self.find_user(name) else {
            return self.info(from, ChatEventId::Error, NOT_LOGGED_ON);
        };
        if target == from {
            return self.info(from, ChatEventId::Error, "You cannot ignore yourself.");
        }
        let Some(target_session) = self.sessions.get(&target) else {
            return;
        };
        let (account, account_name) = (target_session.account, target_session.account_name.clone());
        let Some(session) = self.sessions.get_mut(&from) else {
            return;
        };
        if session.ignored.len() >= MAX_IGNORED && !session.ignored.contains_key(&account) {
            return self.info(from, ChatEventId::Error, "Your ignore list is full.");
        }
        session.ignored.insert(account, account_name.clone());
        self.info(
            from,
            ChatEventId::Info,
            &format!("{account_name} is now ignored."),
        );
        self.show_flags_to(from, target);
    }

    fn unignore(&mut self, from: SessionId, name: &str) {
        let name = name.trim();
        let found = self
            .find_user(name)
            .and_then(|target| Some(self.sessions.get(&target)?.account));
        let Some(session) = self.sessions.get_mut(&from) else {
            return;
        };
        let entry = listed(&session.ignored, name, found);
        let Some((account, account_name)) = entry.and_then(|id| session.ignored.remove_entry(&id))
        else {
            return self.info(from, ChatEventId::Error, "You are not ignoring that user.");
        };
        self.info(
            from,
            ChatEventId::Info,
            &format!("{account_name} is no longer ignored."),
        );
        let target = self
            .sessions
            .iter()
            .find_map(|(&id, s)| (s.account == account).then_some(id));
        if let Some(target) = target {
            self.show_flags_to(from, target);
        }
    }

    /// Redraws `subject` for one viewer, if both are in one channel.
    fn show_flags_to(&self, viewer: SessionId, subject: SessionId) {
        let channel = self
            .sessions
            .get(&viewer)
            .and_then(|s| s.channel.as_deref());
        if channel.is_some_and(|channel| self.members(channel).any(|member| member == subject)) {
            self.show(viewer, ChatEventId::UserFlags, subject, None);
        }
    }

    /// The channel a session may moderate now.
    fn moderated(&self, id: SessionId) -> Option<String> {
        let channel = self.sessions.get(&id)?.channel.clone()?;
        let void = channel.eq_ignore_ascii_case(VOID_CHANNEL);
        (!void && self.is_operator(id)).then_some(channel)
    }

    /// Whether `by` may put `target` out of a channel; says why not.
    fn may_remove(&self, by: SessionId, target: SessionId) -> bool {
        let (Some(own), Some(other)) = (self.sessions.get(&by), self.sessions.get(&target)) else {
            return false;
        };
        let refusal = if by == target {
            "You cannot do that to yourself."
        } else if other.realm_moderator && !own.realm_moderator {
            "You cannot kick or ban a realm moderator."
        } else {
            return true;
        };
        self.info(by, ChatEventId::Error, refusal);
        false
    }

    /// Announces that `target` was put out, and sends it to The Void if it is in `channel`.
    fn put_out(
        &mut self,
        by: SessionId,
        target: SessionId,
        channel: &str,
        done: &str,
        reason: &str,
    ) {
        let (Some(by), Some(out)) = (self.sessions.get(&by), self.sessions.get(&target)) else {
            return;
        };
        let reason = if reason.is_empty() {
            String::new()
        } else {
            format!(" ({reason})")
        };
        let news = format!(
            "{} was {done} from the channel by {}.{reason}",
            out.chat_name, by.chat_name
        );
        let to_target = format!("{} {done} you from the channel.{reason}", by.chat_name);
        let mut present = false;
        for member in self.members(channel) {
            if member == target {
                present = true;
            } else {
                self.info(member, ChatEventId::Info, &news);
            }
        }
        if present {
            self.info(target, ChatEventId::Info, &to_target);
            self.join_channel(target, VOID_CHANNEL);
        }
    }

    fn kick(&mut self, from: SessionId, rest: &str) {
        let (name, reason) = name_and_rest(rest);
        let Some(channel) = self.moderated(from) else {
            return self.info(from, ChatEventId::Error, NOT_OPERATOR);
        };
        let found = self.find_user(name);
        let Some(target) =
            found.filter(|&target| self.members(&channel).any(|member| member == target))
        else {
            return self.info(from, ChatEventId::Error, NOT_IN_CHANNEL);
        };
        if self.may_remove(from, target) {
            self.put_out(from, target, &channel, "kicked", reason);
        }
    }

    fn ban(&mut self, from: SessionId, rest: &str) {
        let (name, reason) = name_and_rest(rest);
        let Some(channel) = self.moderated(from) else {
            return self.info(from, ChatEventId::Error, NOT_OPERATOR);
        };
        let Some(target) = self.find_user(name) else {
            return self.info(from, ChatEventId::Error, NOT_LOGGED_ON);
        };
        if !self.may_remove(from, target) {
            return;
        }
        let Some(session) = self.sessions.get(&target) else {
            return;
        };
        let (account, account_name) = (session.account, session.account_name.clone());
        let Some(state) = self.channels.get_mut(&key(&channel)) else {
            return;
        };
        if state.banned.len() >= MAX_BANS && !state.banned.contains_key(&account) {
            let full = "The ban list of this channel is full.";
            return self.info(from, ChatEventId::Error, full);
        }
        state.banned.insert(account, account_name);
        self.put_out(from, target, &channel, "banned", reason);
    }

    fn unban(&mut self, from: SessionId, name: &str) {
        let name = name.trim();
        let Some(channel) = self.moderated(from) else {
            return self.info(from, ChatEventId::Error, NOT_OPERATOR);
        };
        let found = self
            .find_user(name)
            .and_then(|target| Some(self.sessions.get(&target)?.account));
        let removed = self.channels.get_mut(&key(&channel)).and_then(|state| {
            let id = listed(&state.banned, name, found)?;
            state.banned.remove(&id)
        });
        let Some(account_name) = removed else {
            return self.info(from, ChatEventId::Error, "That user is not banned.");
        };
        let news = format!("{account_name} was unbanned.");
        for member in self.members(&channel) {
            self.info(member, ChatEventId::Info, &news);
        }
    }

    fn designate(&mut self, from: SessionId, name: &str) {
        let Some(channel) = self.moderated(from) else {
            return self.info(from, ChatEventId::Error, NOT_OPERATOR);
        };
        if is_public(&channel) {
            let text = "A public channel has no operator to follow.";
            return self.info(from, ChatEventId::Error, text);
        }
        let found = self.find_user(name.trim());
        let Some(target) =
            found.filter(|&target| self.members(&channel).any(|member| member == target))
        else {
            return self.info(from, ChatEventId::Error, NOT_IN_CHANNEL);
        };
        let Some(state) = self.channels.get_mut(&key(&channel)) else {
            return;
        };
        if state.operator == Some(target) {
            let text = "That user is the channel operator already.";
            return self.info(from, ChatEventId::Error, text);
        }
        state.designated = Some(target);
        if let Some(session) = self.sessions.get(&target) {
            let text = format!("{} will be the next channel operator.", session.chat_name);
            self.info(from, ChatEventId::Info, &text);
        }
    }

    fn resign(&mut self, from: SessionId) {
        let channel = self.sessions.get(&from).and_then(|s| s.channel.clone());
        let held = channel.filter(|channel| {
            let state = self.channels.get(&key(channel));
            state.is_some_and(|state| state.operator == Some(from))
        });
        let Some(channel) = held else {
            let text = "You are not the channel operator.";
            return self.info(from, ChatEventId::Error, text);
        };
        self.hand_over(&channel);
        self.refresh(from);
        let text = "You are no longer the channel operator.";
        self.info(from, ChatEventId::Info, text);
    }
}

impl Registry {
    /// Enters the lobby as the selected character, outside any channel.
    pub(crate) fn enter_chat(&self, id: SessionId, realm: &str) {
        let mut state = self.lock();
        state.leave_channel(id);
        let Some(session) = state.sessions.get_mut(&id) else {
            return;
        };
        session.in_lobby = true;
        session.game = None;
        session.chat_name.clone_from(&session.account_name);
        session.statstring = session.product.to_le_bytes().to_vec();
        if let Some(selected) = &session.selected {
            let name = &selected.character.name;
            session.chat_name = format!("{name}*{}", session.account_name);
            let portrait = portrait(selected);
            match statstring::chat(session.product, Some((realm, name, &portrait))) {
                Ok(statstring) => session.statstring = statstring,
                Err(error) => tracing::warn!(%error, "cannot describe a character to chat"),
            }
        }
        session.outbox.bncs(&ServerMessage::EnterChat {
            unique_name: session.chat_name.clone(),
            statstring: session.statstring.clone(),
            account: session.account_name.clone(),
        });
    }

    pub(crate) fn join(&self, id: SessionId, flags: u32, channel: &str) {
        let mut state = self.lock();
        let default = state.sessions.get(&id).map(|session| {
            if session.product == PRODUCT_D2XP {
                DEFAULT_EXPANSION_CHANNEL
            } else {
                DEFAULT_CHANNEL
            }
        });
        let arriving = state.sessions.get(&id).is_some_and(|s| s.channel.is_none());
        match default {
            Some(default) if flags & FIRST_JOIN != 0 => state.join_channel(id, default),
            _ => state.join_channel(id, channel),
        }
        if arriving && let Some(line) = state.countdown.current(tokio::time::Instant::now()) {
            state.info(id, ChatEventId::Info, &line);
        }
    }

    /// Leaves the lobby, for a game or for the list of characters.
    pub(crate) fn leave(&self, id: SessionId) {
        let mut state = self.lock();
        state.leave_channel(id);
        if let Some(session) = state.sessions.get_mut(&id) {
            session.in_lobby = false;
        }
    }

    /// Notes the game a session was let into; `open` means it has no password.
    pub(crate) fn joined_game(&self, id: SessionId, name: String, open: bool) {
        if let Some(session) = self.lock().sessions.get_mut(&id) {
            session.game = printable(&name).then_some(InGame { name, open });
        }
    }

    /// Takes over which accounts moderate every channel.
    pub(crate) fn set_realm_moderators(&self, moderators: &[AccountId]) {
        let mut state = self.lock();
        let mut changed = Vec::new();
        for (&id, session) in &mut state.sessions {
            let moderator = moderators.contains(&session.account);
            if std::mem::replace(&mut session.realm_moderator, moderator) != moderator {
                changed.push(id);
            }
        }
        for id in changed {
            state.refresh(id);
        }
    }

    /// A line of the realm itself to everyone who is in the lobby.
    pub(crate) fn announce(&self, line: &str) {
        let state = self.lock();
        for (&id, session) in &state.sessions {
            if session.in_lobby {
                state.info(id, ChatEventId::Info, line);
            }
        }
    }

    /// Tells a session that what it sends too fast is dropped.
    pub(crate) fn flooding(&self, id: SessionId) {
        let text = "You are sending messages too quickly. Some were not sent.";
        self.lock().info(id, ChatEventId::Error, text);
    }

    /// One line the player typed. Returns what only control can answer: the caller asks it and
    /// hands the outcome to [`Self::players_answered`].
    pub(crate) fn command(&self, id: SessionId, text: &str) -> Option<SetPlayers> {
        if text.is_empty() || text.chars().count() > MAX_CHAT_TEXT || !printable(text) {
            return None;
        }
        let mut state = self.lock();
        let Some(command) = text.strip_prefix('/') else {
            state.say(id, ChatEventId::Talk, text);
            return None;
        };
        let (word, rest) = command.split_once(' ').unwrap_or((command, ""));
        match word.to_ascii_lowercase().as_str() {
            "w" | "whisper" | "m" | "msg" => state.whisper(id, rest),
            "me" | "emote" => state.say(id, ChatEventId::Emote, rest),
            "join" | "j" | "channel" => state.join_channel(id, rest.trim()),
            "who" => state.who(id, rest),
            "whois" | "where" | "whereis" => match state.find_user(rest.trim()) {
                Some(subject) => state.whois(id, subject),
                None => state.info(id, ChatEventId::Error, NOT_LOGGED_ON),
            },
            "whoami" => state.whois(id, id),
            // The client hides what it ignores by itself; its lobby buttons send these.
            "ignore" | "squelch" => state.ignore(id, rest),
            "unignore" | "unsquelch" => state.unignore(id, rest),
            "kick" => state.kick(id, rest),
            "ban" => state.ban(id, rest),
            "unban" => state.unban(id, rest),
            "designate" => state.designate(id, rest),
            "resign" => state.resign(id),
            "help" | "?" => {
                for line in HELP {
                    state.info(id, ChatEventId::Info, line);
                }
            }
            "players" => {
                if let Some(selected) = state.sessions.get(&id).and_then(|s| s.selected.as_ref()) {
                    return Some(SetPlayers {
                        character_id: selected.character.id,
                        players: rest.trim().parse().ok(),
                    });
                }
                state.info(id, ChatEventId::Error, UNKNOWN_COMMAND);
            }
            _ => state.info(id, ChatEventId::Error, UNKNOWN_COMMAND),
        }
        None
    }

    /// Success needs no word here: the game tells everybody in it.
    pub(crate) fn players_answered(&self, id: SessionId, outcome: Result<(), ApiError>) {
        let text = match outcome {
            Ok(()) => return,
            Err(ApiError::Refused(Refusal::PlayersCommandOff)) => UNKNOWN_COMMAND,
            Err(ApiError::Refused(Refusal::InvalidPlayers)) => "Use /players <1-8>.",
            // The second: the game closed a moment ago.
            Err(ApiError::Refused(Refusal::NotInGame | Refusal::UnknownGame)) => {
                "You are not in a game."
            }
            Err(error) => {
                tracing::warn!(error = %realm_service::with_causes(&error), "cannot set /players");
                "The number of players could not be set."
            }
        };
        self.lock().info(id, ChatEventId::Error, text);
    }
}
