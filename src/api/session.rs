//! 管理扫码、OAuth 和会话恢复，共用账号资料校验及系统凭据库读写逻辑。

use super::{Api, Error, Result};
use qqmusic_api::auth::{
    DesktopQrPoll, OAuthExchange, create_desktop_qr, exchange_oauth_code, poll_desktop_qr,
};
use qqmusic_api::models::login::{QR, QRCodeLoginEvents, QRLoginType};
use qqmusic_api::{CancellationToken, Credential, ErrorCategory, OAuthLoginProvider};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

const SERVICE: &str = crate::APP_ID;
const ACCOUNT: &str = "qqmusic-session";
const SECRET_LABEL: &str = "Citrus QQ Music Session";

fn secret_attributes() -> [(&'static str, &'static str); 2] {
    [("service", SERVICE), ("account", ACCOUNT)]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum QrChannel {
    Qq,
    Wechat,
}

pub enum QrPoll {
    Waiting,
    Scanned,
    Expired,
    Refused,
    Done(Box<Credential>, AccountProfile),
}

#[derive(Clone)]
pub struct AccountProfile {
    pub nickname: String,
    pub avatar_url: Option<String>,
}

#[derive(Default)]
pub(super) struct CredentialWrites {
    revision: AtomicU64,
    lock: tokio::sync::Mutex<()>,
}

impl CredentialWrites {
    // 在调用线程分配序号，避免运行时调度颠倒登录与退出的顺序。
    fn schedule<F>(
        self: &Arc<Self>,
        write: F,
    ) -> impl Future<Output = std::result::Result<(), String>> + use<F>
    where
        F: Future<Output = std::result::Result<(), String>>,
    {
        let state = self.clone();
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        async move {
            let _guard = state.lock.lock().await;
            if state.revision.load(Ordering::SeqCst) != revision {
                return Err("登录状态已变更".into());
            }
            write.await
        }
    }
}

impl Api {
    pub async fn restore_session(&self) -> Option<(Credential, AccountProfile, bool)> {
        let cred = load_saved_credential().await?;
        let was_refreshed = cred.is_expired();
        let mut cred = if was_refreshed {
            match self.client.login.refresh_credential(Some(&cred)).await {
                Ok(new_cred) => new_cred,
                Err(_) => return None,
            }
        } else {
            cred
        };
        let prev_euin = cred.encrypt_uin.clone();
        let profile = self
            .client
            .user
            .get_current_profile(&cred, CancellationToken::new())
            .await;
        let account = account_from_profile(&mut cred, profile).ok()?;
        let needs_save = was_refreshed || cred.encrypt_uin != prev_euin;
        Some((cred, account, needs_save))
    }

    pub async fn exchange_oauth_code(&self, code: &str) -> Result<(Credential, AccountProfile)> {
        let oauth_session = exchange_oauth_code(
            &self.client,
            OAuthExchange {
                provider: OAuthLoginProvider::Qq,
                code,
                gtk: None,
                cookie_header: "",
                now_ms: now_ms(),
            },
            CancellationToken::new(),
        )
        .await
        .map_err(|error| Error::login("QQ 官方授权码交换", error))?;
        self.finalize_credential(oauth_session.credential).await
    }

    pub async fn create_qr(&self, channel: QrChannel) -> Result<QR> {
        match channel {
            QrChannel::Qq => {
                let challenge = create_desktop_qr(&self.client, now_ms(), CancellationToken::new())
                    .await
                    .map_err(|error| Error::login("获取 QQ 二维码", error))?;
                Ok(QR {
                    data: challenge.image,
                    mimetype: challenge.mime_type,
                    identifier: challenge.qrsig,
                    qr_type: QRLoginType::Qq,
                })
            }
            QrChannel::Wechat => self
                .client
                .login
                .get_qrcode(QRLoginType::Wx)
                .await
                .map_err(|error| Error::login("获取微信二维码", error)),
        }
    }

    pub async fn poll_qr(&self, qr: &QR) -> Result<QrPoll> {
        if matches!(qr.qr_type, QRLoginType::Qq) {
            let result = poll_desktop_qr(
                &self.client,
                &qr.identifier,
                now_ms(),
                CancellationToken::new(),
            )
            .await
            .map_err(|error| Error::login("QQ 扫码授权", error))?;
            return match result {
                DesktopQrPoll::WaitingForScan => Ok(QrPoll::Waiting),
                DesktopQrPoll::WaitingForConfirmation => Ok(QrPoll::Scanned),
                DesktopQrPoll::Expired => Ok(QrPoll::Expired),
                DesktopQrPoll::Rejected => Ok(QrPoll::Refused),
                DesktopQrPoll::Confirmed(session) => {
                    let (cred, profile) = self.finalize_credential(session.credential).await?;
                    Ok(QrPoll::Done(Box::new(cred), profile))
                }
            };
        }
        let result = self
            .client
            .login
            .check_qrcode(qr)
            .await
            .map_err(|error| Error::login("微信扫码授权", error))?;
        match result.event {
            QRCodeLoginEvents::Scan => Ok(QrPoll::Waiting),
            QRCodeLoginEvents::Conf => Ok(QrPoll::Scanned),
            QRCodeLoginEvents::Timeout => Ok(QrPoll::Expired),
            QRCodeLoginEvents::Refuse => Ok(QrPoll::Refused),
            QRCodeLoginEvents::Done => {
                let cred = result
                    .credential
                    .ok_or_else(|| Error::new("QQ 音乐未返回有效登录凭据"))?;
                let (cred, profile) = self.finalize_credential(cred).await?;
                Ok(QrPoll::Done(Box::new(cred), profile))
            }
        }
    }

    async fn finalize_credential(
        &self,
        mut credential: Credential,
    ) -> Result<(Credential, AccountProfile)> {
        let profile = self
            .client
            .user
            .get_current_profile(&credential, CancellationToken::new())
            .await;
        let account = account_from_profile(&mut credential, profile)?;
        Ok((credential, account))
    }

    pub fn persist_credential(
        &self,
        credential: Credential,
    ) -> impl Future<Output = std::result::Result<(), String>> + use<> {
        self.credential_writes
            .schedule(save_credential(Some(credential)))
    }

    pub fn logout(&self) -> impl Future<Output = std::result::Result<(), String>> + use<> {
        self.liked_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.playlist_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.credential_writes.schedule(save_credential(None))
    }
}

fn account_from_profile(
    credential: &mut Credential,
    profile: qqmusic_api::Result<qqmusic_api::models::user::CurrentUserProfile>,
) -> Result<AccountProfile> {
    if credential.musicid <= 0 || credential.musickey.trim().is_empty() {
        return Err(Error::new("QQ 音乐授权未返回有效凭据，请重试"));
    }
    match profile {
        Ok(profile) => {
            if let Some(euin) = profile.encrypted_uin {
                credential.encrypt_uin = euin;
            }
            Ok(AccountProfile {
                nickname: profile.nickname,
                avatar_url: profile.avatar_url,
            })
        }
        Err(error) if error.category() == ErrorCategory::Auth => {
            Err(Error::login("验证音乐账号", error))
        }
        Err(_) => Ok(AccountProfile {
            nickname: "QQ 音乐用户".into(),
            avatar_url: None,
        }),
    }
}

// 使用 oo7 读写系统凭据库（在 Flatpak 下自动通过 Secret Portal，在原生桌面走 Secret Service）。
async fn load_saved_credential() -> Option<Credential> {
    let keyring = oo7::Keyring::new().await.ok()?;
    let items = keyring.search_items(&secret_attributes()).await.ok()?;
    for item in items {
        let Ok(secret) = item.secret().await else {
            continue;
        };
        if let Ok(cred) = serde_json::from_slice::<Credential>(secret.as_bytes()) {
            return Some(cred);
        }
    }
    None
}

async fn save_credential(credential: Option<Credential>) -> std::result::Result<(), String> {
    let keyring = oo7::Keyring::new()
        .await
        .map_err(|_| "无法访问系统凭据库".to_owned())?;
    let attrs = secret_attributes();
    if let Some(credential) = credential {
        let secret =
            serde_json::to_vec(&credential).map_err(|_| "无法序列化登录凭据".to_owned())?;
        keyring
            .create_item(SECRET_LABEL, &attrs, secret, true)
            .await
            .map_err(|_| "无法保存登录凭据到系统凭据库".to_owned())?;
    } else {
        keyring
            .delete(&attrs)
            .await
            .map_err(|_| "无法从系统凭据库移除登录凭据".to_owned())?;
    }
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[test]
fn credential_writes_skip_stale_tasks_and_serialize_in_flight_changes() {
    let state = Arc::new(CredentialWrites::default());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let stale = state.schedule(async { panic!("stale login wrote credentials") });
            let value = std::cell::Cell::new(0);
            let login = state.schedule(async {
                tokio::task::yield_now().await;
                value.set(1);
                Ok(())
            });
            let logout = async {
                state
                    .schedule(async {
                        assert_eq!(value.get(), 1);
                        value.set(2);
                        Ok(())
                    })
                    .await
            };
            let (a, b) = tokio::join!(biased; login,logout);
            a.unwrap();
            b.unwrap();
            assert!(stale.await.is_err());
            assert_eq!(value.get(), 2);
        });
}
