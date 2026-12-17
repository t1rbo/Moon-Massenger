// SPDX-License-Identifier: MPL-2.0
use std::{error::Error, fmt};

pub mod mobile;
#[cfg(feature = "online")]
pub mod online;
#[cfg(feature = "nearby")]
pub mod nearby;
#[cfg(feature = "nearby")]
pub mod attachments;
#[cfg(feature = "nearby")]
pub mod sms;

pub const MAX_MESSAGE_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Participant {
    First,
    Second,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    pub sender: Participant,
    pub body: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    Empty,
    TooLong,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Сообщение пустое"),
            Self::TooLong => write!(f, "Лимит сообщения — {MAX_MESSAGE_BYTES} байт UTF-8"),
        }
    }
}

impl Error for SendError {}

/// A local, in-memory conversation between two participants.
#[derive(Default)]
pub struct Conversation {
    messages: Vec<Message>,
}

impl Conversation {
    pub fn send(&mut self, sender: Participant, body: &str) -> Result<(), SendError> {
        if body.trim().is_empty() {
            return Err(SendError::Empty);
        }
        if body.len() > MAX_MESSAGE_BYTES {
            return Err(SendError::TooLong);
        }

        self.messages.push(Message {
            sender,
            body: body.to_owned(),
        });
        Ok(())
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_messages_in_send_order() {
        let mut chat = Conversation::default();
        chat.send(Participant::First, "Привет!").unwrap();
        chat.send(Participant::Second, "🌙").unwrap();

        assert_eq!(
            chat.messages(),
            &[
                Message {
                    sender: Participant::First,
                    body: "Привет!".to_owned(),
                },
                Message {
                    sender: Participant::Second,
                    body: "🌙".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn enforces_utf8_limit_without_recording_invalid_messages() {
        let mut chat = Conversation::default();
        let max_size = "🌙".repeat(MAX_MESSAGE_BYTES / 4);
        chat.send(Participant::First, &max_size).unwrap();
        assert_eq!(
            chat.send(Participant::Second, &(max_size + "a")),
            Err(SendError::TooLong)
        );
        assert_eq!(chat.send(Participant::Second, "  "), Err(SendError::Empty));
        assert_eq!(chat.messages().len(), 1);
    }
}
