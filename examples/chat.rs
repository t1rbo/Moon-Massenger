// SPDX-License-Identifier: MPL-2.0
use moon::{Conversation, Participant};
use std::io::{self, BufRead};

fn main() -> io::Result<()> {
    let mut chat = Conversation::default();
    println!("Moon · локальный чат");
    println!("Введите «1 текст» или «2 текст». /history — история, /quit — выход.");

    for line in io::stdin().lock().lines() {
        let line = line?;
        match line.as_str() {
            "/quit" => break,
            "/history" => {
                for message in chat.messages() {
                    let sender = match message.sender {
                        Participant::First => 1,
                        Participant::Second => 2,
                    };
                    println!("[{sender}] {}", message.body);
                }
            }
            _ => {
                let (sender, body) = match line.split_once(' ') {
                    Some(("1", body)) => (Participant::First, body),
                    Some(("2", body)) => (Participant::Second, body),
                    _ => {
                        println!("Формат сообщения — «1 текст» или «2 текст».");
                        continue;
                    }
                };
                if let Err(error) = chat.send(sender, body) {
                    println!("{error}");
                }
            }
        }
    }
    Ok(())
}
