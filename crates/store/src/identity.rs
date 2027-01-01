//! Who is acting: the operating system user and the program the action came through. Every
//! audit row records both, next to whatever name the caller typed.

use std::sync::OnceLock;

use rusqlite::{Connection, params};

/// The program an action came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Ui,
    Cli,
    Mcp,
    /// A connection opened for the AI, whichever program holds it.
    Ai,
}

impl Channel {
    fn code(self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Cli => "cli",
            Self::Mcp => "mcp",
            Self::Ai => "ai",
        }
    }
}

static CHANNEL: OnceLock<Channel> = OnceLock::new();

/// Called once by each program when it starts. Without it rows carry no channel.
pub fn set_channel(channel: Channel) {
    // The channel of a process never changes, so a second call has nothing to do.
    let _ = CHANNEL.set(channel);
}

#[derive(Debug)]
pub(crate) struct Actor {
    os_user: Option<String>,
    channel: Option<Channel>,
}

impl Actor {
    /// The operating system user, through the program's own channel.
    pub(crate) fn current() -> Self {
        Self::through(CHANNEL.get().copied())
    }

    pub(crate) fn through(channel: Option<Channel>) -> Self {
        Self {
            os_user: std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .ok()
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty()),
            channel,
        }
    }

    pub(crate) fn name(&self) -> &str {
        self.os_user.as_deref().unwrap_or("לא ידוע")
    }

    /// Keeps the identity with the connection, where every audit insert reads it from.
    pub(crate) fn attach(&self, conn: &Connection) -> rusqlite::Result<()> {
        conn.execute_batch("CREATE TEMP TABLE acting (os_user TEXT, channel TEXT)")?;
        conn.execute(
            "INSERT INTO temp.acting VALUES (?1, ?2)",
            params![self.os_user, self.channel.map(Channel::code)],
        )?;
        Ok(())
    }
}
