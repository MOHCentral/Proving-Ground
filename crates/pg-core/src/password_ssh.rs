// SPDX-License-Identifier: GPL-3.0-only

//! Direct SSH password login. Credentials never enter the saved profile or the remote command.

use std::{path::PathBuf, sync::Arc, time::Duration};

use russh::{
    ChannelMsg, MethodKind, client,
    keys::{HashAlg, PublicKeyOrCertificate, known_hosts},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use zeroize::Zeroizing;

use crate::{PgError, PgResult, config::config_dir, remote::RemoteServer};

struct Remembered {
    destination: String,
    port: u16,
    password: Zeroizing<String>,
}

/// Only the last authenticated account is kept, for the lifetime of the app.
#[derive(Clone, Default)]
pub struct PasswordCache(Arc<std::sync::Mutex<Option<Remembered>>>);

impl PasswordCache {
    fn remember(&self, destination: String, port: u16, password: Zeroizing<String>) {
        if let Ok(mut entry) = self.0.lock() {
            *entry = Some(Remembered {
                destination,
                port,
                password,
            });
        }
    }

    fn matches(entry: &Remembered, destination: &str, port: Option<u16>) -> bool {
        entry.destination == destination && entry.port == port.unwrap_or(22)
    }

    #[must_use]
    pub fn contains(&self, destination: &str, port: Option<u16>) -> bool {
        self.0.lock().is_ok_and(|entry| {
            entry
                .as_ref()
                .is_some_and(|e| Self::matches(e, destination, port))
        })
    }

    #[must_use]
    pub fn get(&self, destination: &str, port: Option<u16>) -> Option<String> {
        self.0
            .lock()
            .ok()?
            .as_ref()
            .filter(|e| Self::matches(e, destination, port))
            .map(|e| e.password.to_string())
    }

    pub fn forget(&self) {
        if let Ok(mut entry) = self.0.lock() {
            *entry = None;
        }
    }
}

/// Deliberately neither serializable nor printable.
pub struct PasswordLogin {
    pub password: String,
    pub cache: PasswordCache,
    pub confirm: Box<dyn FnOnce(String) -> bool + Send>,
}

struct VerifyHost {
    host: String,
    port: u16,
    pins: PathBuf,
    confirm: Option<Box<dyn FnOnce(String) -> bool + Send>>,
}

impl From<russh::Error> for PgError {
    fn from(error: russh::Error) -> Self {
        Self::Launch(format!("SSH connection failed ({error})."))
    }
}

impl client::Handler for VerifyHost {
    type Error = PgError;

    async fn check_server_key(&mut self, presented: &PublicKeyOrCertificate) -> PgResult<bool> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = presented else {
            return Err(PgError::Launch(
                "Use OpenSSH key mode for SSH host certificates.".into(),
            ));
        };
        let host = &self.host;
        let port = self.port;
        let pins = &self.pins;
        let changed = || {
            PgError::Launch(format!(
                "SSH host key changed for {host}:{port}. Stop and contact the administrator."
            ))
        };
        let saved = known_hosts::known_host_keys_path(host, port, pins)
            .map_err(|_| PgError::Launch("Cannot read saved SSH host keys.".into()))?;
        if saved.iter().any(|(_, k)| k.key_data() != key.key_data()) {
            return Err(changed());
        }
        let trusted = known_hosts::check_known_hosts(host, port, key).map_err(|e| match e {
            russh::keys::Error::KeyChanged { .. } => changed(),
            _ => PgError::Launch("Cannot verify the OpenSSH known_hosts file.".into()),
        })?;
        if !saved.is_empty() {
            return Ok(true);
        }
        if !trusted {
            let prompt = format!(
                "Verify {host}:{port} with the server administrator.\n\n{} fingerprint\n{}\n\nOnly trust this server if the fingerprint matches. Proving Ground will remember this host key.",
                key.algorithm(),
                key.fingerprint(HashAlg::Sha256)
            );
            let Some(confirm) = self.confirm.take() else {
                return Ok(false);
            };
            if !tokio::task::spawn_blocking(move || confirm(prompt))
                .await
                .unwrap_or(false)
            {
                return Err(PgError::Launch(
                    "SSH host verification cancelled. No password was sent.".into(),
                ));
            }
        }
        known_hosts::learn_known_hosts_path(host, port, key, pins)
            .map_err(|_| PgError::Launch("Cannot save the verified SSH host key.".into()))?;
        Ok(true)
    }
}

pub(crate) async fn serve(
    remote: RemoteServer,
    login: PasswordLogin,
    mut console: DuplexStream,
    errors: &mut DuplexStream,
) -> PgResult<()> {
    let (user, host) = remote
        .settings
        .destination
        .split_once('@')
        .ok_or_else(|| PgError::Config("Enter the SSH username and host.".into()))?;
    let host = host.to_ascii_lowercase();
    let port = remote.settings.ssh_port.unwrap_or(22);
    let verifier = VerifyHost {
        host: host.clone(),
        port,
        pins: config_dir()?.join("ssh_known_hosts"),
        confirm: Some(login.confirm),
    };
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(15));
    let socket = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::net::TcpStream::connect((host.as_str(), port)),
    )
    .await
    .map_err(|_| PgError::Launch("SSH connection timed out. Check the host and port.".into()))??;
    let mut session = tokio::time::timeout(
        Duration::from_secs(120),
        client::connect_stream(Arc::new(config), socket, verifier),
    )
    .await
    .map_err(|_| PgError::Launch("SSH host verification timed out.".into()))??;
    let password = Zeroizing::new(login.password.clone());
    let auth = tokio::time::timeout(
        Duration::from_secs(30),
        session.authenticate_password(user, login.password),
    )
    .await
    .map_err(|_| PgError::Launch("SSH login timed out.".into()))??;
    if let client::AuthResult::Failure {
        remaining_methods,
        partial_success,
    } = auth
    {
        if login
            .cache
            .contains(&remote.settings.destination, Some(port))
        {
            login.cache.forget();
        }
        let reason = if partial_success {
            "This account requires additional authentication. Use OpenSSH key mode."
        } else if !remaining_methods.contains(&MethodKind::Password) {
            "This server does not offer SSH password login for this account. Use OpenSSH key mode."
        } else {
            "SSH login failed. Check the username and password."
        };
        return Err(PgError::Launch(reason.into()));
    }

    login
        .cache
        .remember(remote.settings.destination.clone(), port, password);
    let mut channel = session.channel_open_session().await?;
    channel.exec(true, RemoteServer::helper_command()).await?;
    let mut input = [0; 4096];
    let mut open = true;
    loop {
        tokio::select! {
            result = console.read(&mut input), if open => {
                let n = result?;
                if n == 0 {
                    open = false;
                    channel.eof().await?;
                } else {
                    channel.data(&input[..n]).await?;
                }
            }
            msg = channel.wait() => match msg {
                Some(ChannelMsg::Data { data }) => console.write_all(&data).await?,
                Some(ChannelMsg::ExtendedData { data, .. }) => errors.write_all(&data).await?,
                Some(ChannelMsg::Failure) => return Err(PgError::Launch("SSH server refused to run the Linux helper.".into())),
                Some(ChannelMsg::Close) | None => break,
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::client::Handler;
    use russh::keys::ssh_key::{
        PublicKey,
        public::{Ed25519PublicKey, KeyData},
    };

    #[test]
    fn passwords_are_scoped_and_can_be_forgotten() {
        let cache = PasswordCache::default();
        cache.remember(
            "tester@ubuntu".into(),
            22,
            Zeroizing::new(" test only ".into()),
        );
        assert_eq!(
            cache.clone().get("tester@ubuntu", None).as_deref(),
            Some(" test only ")
        );
        assert!(!cache.contains("Tester@ubuntu", None));
        assert!(!cache.contains("tester@other", None));
        assert!(!cache.contains("tester@ubuntu", Some(2222)));
        assert!(!PasswordCache::default().contains("tester@ubuntu", None));
        cache.forget();
        assert!(!cache.contains("tester@ubuntu", Some(22)));
    }

    fn test_key(byte: u8) -> PublicKeyOrCertificate {
        PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([byte; 32])), "").into()
    }

    #[tokio::test]
    async fn remembers_confirmed_keys_and_refuses_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut verifier = VerifyHost {
            host: "test.example.invalid".into(),
            port: 2222,
            pins: dir.path().join("hosts"),
            confirm: Some(Box::new(|_| false)),
        };
        let key = test_key(1);
        let error = verifier.check_server_key(&key).await.unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert!(!verifier.pins.exists());
        verifier.confirm = Some(Box::new(|message| {
            message.contains("test.example.invalid:2222") && message.contains("SHA256:")
        }));
        assert!(verifier.check_server_key(&key).await.unwrap());
        assert!(verifier.pins.exists());
        assert!(verifier.check_server_key(&key).await.unwrap());
        verifier.confirm = Some(Box::new(|_| true));
        let error = verifier.check_server_key(&test_key(2)).await.unwrap_err();
        assert!(error.to_string().contains("host key changed"));
        assert!(verifier.confirm.is_some());
    }
}
