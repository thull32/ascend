use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub service: String,
    /// 1 pages someone, 2 is a warning, 3 is for the record.
    pub severity: u8,
    pub text: String,
}

/// Somewhere an alert can go. Other crates implement it for their own channels.
pub trait Channel {
    /// Builds the channel from its configuration line, such as `email ops@example.com 2`.
    fn from_config(line: &str) -> Option<Self>
    where
        Self: Sized;

    fn name(&self) -> String;

    /// Whether this channel wants the alert at all.
    fn accepts(&self, alert: &Alert) -> bool;

    /// Writes the alert the way this channel shows it.
    fn render(&self, alert: &Alert, out: &mut dyn fmt::Write) -> fmt::Result;

    /// The same channel, taking only alerts that page someone.
    fn pages_only(&self) -> Self
    where
        Self: Sized;
}

pub struct Email {
    pub to: String,
    pub max_severity: u8,
}

impl Channel for Email {
    fn from_config(line: &str) -> Option<Self> {
        let mut words = line.split_whitespace();
        if words.next()? != "email" {
            return None;
        }
        let to = words.next()?.to_string();
        let max_severity = words.next().map_or(Some(3), |w| w.parse().ok())?;
        Some(Email { to, max_severity })
    }

    fn name(&self) -> String {
        format!("email:{}", self.to)
    }

    fn accepts(&self, alert: &Alert) -> bool {
        alert.severity <= self.max_severity
    }

    fn render(&self, alert: &Alert, out: &mut dyn fmt::Write) -> fmt::Result {
        write!(
            out,
            "[{}] {}: {}",
            alert.severity, alert.service, alert.text
        )
    }

    fn pages_only(&self) -> Self {
        Email {
            to: self.to.clone(),
            max_severity: 1,
        }
    }
}

pub struct Chat {
    pub room: String,
}

impl Channel for Chat {
    fn from_config(line: &str) -> Option<Self> {
        let room = line.strip_prefix("chat #")?;
        Some(Chat {
            room: room.trim().to_string(),
        })
    }

    fn name(&self) -> String {
        format!("chat:#{}", self.room)
    }

    fn accepts(&self, _alert: &Alert) -> bool {
        true
    }

    fn render(&self, alert: &Alert, out: &mut dyn fmt::Write) -> fmt::Result {
        let icon = if alert.severity == 1 {
            ":rotating_light:"
        } else {
            ":warning:"
        };
        write!(out, "{icon} *{}* {}", alert.service, alert.text)
    }

    fn pages_only(&self) -> Self {
        Chat {
            room: format!("{}-pages", self.room),
        }
    }
}

/// Sends each alert to every channel that accepts it.
#[derive(Default)]
pub struct Router {
    channels: Vec<Box<dyn Channel>>,
}

impl Router {
    pub fn add(&mut self, channel: impl Channel + 'static) {
        self.channels.push(Box::new(channel));
    }

    /// One `(channel name, rendered alert)` pair per channel that accepts it, in the order added.
    pub fn route(&self, alert: &Alert) -> Vec<(String, String)> {
        let mut sent = Vec::new();
        for channel in &self.channels {
            if channel.accepts(alert) {
                let mut text = String::new();
                channel
                    .render(alert, &mut text)
                    .expect("writing to a String should not fail");
                sent.push((channel.name(), text));
            }
        }
        sent
    }
}
