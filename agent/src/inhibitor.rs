use anyhow::{Context, Result};

pub struct IdleInhibitor {
    _fd: zbus::OwnedFd,
}

impl IdleInhibitor {
    pub async fn acquire() -> Result<Self> {
        let connection = zbus::Connection::system()
            .await
            .context("connect to system bus")?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &("idle", "Pipit", "Remote desktop session is active", "block"),
            )
            .await
            .context("login1 Inhibit")?;
        let fd: zbus::OwnedFd = reply.body().deserialize().context("parse inhibitor fd")?;
        Ok(Self { _fd: fd })
    }
}
