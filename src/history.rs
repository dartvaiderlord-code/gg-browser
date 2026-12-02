use std::collections::VecDeque;

pub const HISTORY_LIMIT: usize = 64;
pub const HOME: &str = "gg:home";

/// Keeps addresses only. Call commit after navigation finishes (including error pages).
pub struct History {
    entries: VecDeque<String>,
    cursor: usize,
}

#[derive(Clone, Copy)]
pub enum Navigation {
    Visit,
    Back,
    Forward,
    Reload,
}

impl Default for History {
    fn default() -> Self {
        Self {
            entries: [HOME.to_owned()].into(),
            cursor: 0,
        }
    }
}

impl History {
    pub fn current(&self) -> &str {
        &self.entries[self.cursor]
    }

    pub fn target(&self, action: Navigation) -> Option<&str> {
        let index = match action {
            Navigation::Back => self.cursor.checked_sub(1)?,
            Navigation::Forward => self.cursor + 1,
            Navigation::Reload => self.cursor,
            Navigation::Visit => return None,
        };
        self.entries.get(index).map(String::as_str)
    }

    pub fn commit(&mut self, action: Navigation, url: String) {
        match action {
            Navigation::Visit => {
                if self.current() == url {
                    return;
                }
                self.entries.truncate(self.cursor + 1);
                if self.entries.len() == HISTORY_LIMIT {
                    self.entries.pop_front();
                }
                self.entries.push_back(url);
                self.cursor = self.entries.len() - 1;
            }
            Navigation::Back | Navigation::Forward | Navigation::Reload => {
                if self.target(action).is_none() {
                    return;
                }
                match action {
                    Navigation::Back => self.cursor -= 1,
                    Navigation::Forward => self.cursor += 1,
                    _ => {}
                }
                self.entries[self.cursor] = url;
            }
        }
    }
}
