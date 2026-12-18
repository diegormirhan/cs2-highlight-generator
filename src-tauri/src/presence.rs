//! What Steam shows my friends while CS2 is open ("In Lobby - Premier"), read from the public card of the account:
//! CS2 itself reports neither the lobby nor whether a competitive match is Premier (live.rs).
//! It needs a profile whose game details are public; without one, the status goes on with what CS2 reports.
use crate::{steam, tools};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Default)]
pub struct Card(Arc<Mutex<(bool, String)>>); // wanted, text

impl Card {
    /// `on`: CS2 is open and the status is wanted. Returns the last text.
    pub fn text(&self, on: bool) -> String {
        let mut me = self.0.lock().unwrap();
        me.0 = on;
        if !on {
            me.1.clear();
        }
        me.1.clone()
    }

    /// Asks Steam every 15 s, only while it is wanted.
    pub fn follow(&self) {
        let me = self.0.clone();
        std::thread::spawn(move || loop {
            let on = me.lock().unwrap().0;
            if on {
                if let Some(text) = ask() {
                    let mut me = me.lock().unwrap();
                    if me.0 {
                        me.1 = text;
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(if on { 15 } else { 2 }));
        });
    }
}

/// None: no answer, so what was known stays.
fn ask() -> Option<String> {
    let account = Some(steam::my_account()).filter(|a| *a > 0)?;
    let out = tools::curl(&["--max-time", "10", &format!("https://steamcommunity.com/miniprofile/{account}/json?l=english")]).ok()?;
    Some(read(&serde_json::from_slice(&out).ok()?))
}

fn read(card: &Value) -> String {
    let game = &card["in_game"];
    if game["name"] == "Counter-Strike 2" { game["rich_presence"].as_str().unwrap_or_default().trim().into() } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_only_the_card_of_cs2() {
        assert_eq!(read(&json!({ "in_game": { "name": "Counter-Strike 2", "rich_presence": "In Lobby - Premier" } })), "In Lobby - Premier");
        assert_eq!(read(&json!({ "in_game": { "name": "Hades", "rich_presence": "Tartarus" } })) + &read(&json!({ "persona_name": "x" })), "");
    }
}
