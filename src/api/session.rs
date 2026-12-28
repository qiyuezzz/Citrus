//! 管理扫码、OAuth 和会话恢复，共用账号资料校验及系统凭据库读写逻辑。

use super::{Api, Error, Result};
use qqmusic_api::auth::{
    DesktopQrPoll, OAuthExchange, create_desktop_qr, exchange_oauth_code, poll_desktop_qr,
};
use qqmusic_api::models::login::{QR, QRCodeLoginEvents, QRLoginType};
use qqmusic_api::{CancellationToken, Credential, ErrorCategory, OAuthLoginProvider, QmError};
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
        let mut cred = load_saved_credential().await?;
        let mut needs_save = normalize_credential(&mut cred, None, 0);
        let mut needs_refresh = is_credential_expired(&cred, now_secs());
        if !needs_refresh {
            let status = self.client.login.check_expired(Some(&cred)).await;
            if check_expired_indicates_expired(&status) {
                needs_refresh = true;
            }
        }
        if needs_refresh {
            let previous = cred;
            cred = self
                .client
                .login
                .refresh_credential(Some(&previous))
                .await
                .ok()?;
            normalize_credential(&mut cred, Some(&previous), 0);
            let status = self.client.login.check_expired(Some(&cred)).await;
            if check_expired_indicates_expired(&status) {
                return None;
            }
            needs_save = true;
        }
        let prev_euin = cred.encrypt_uin.clone();
        let profile = self
            .client
            .user
            .get_current_profile(&cred, CancellationToken::new())
            .await;
        let account = account_from_profile(&mut cred, profile).ok()?;
        needs_save |= cred.encrypt_uin != prev_euin;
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
        self.finalize_credential(oauth_session.credential, 2).await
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
                    let (cred, profile) = self.finalize_credential(session.credential, 2).await?;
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
                let (cred, profile) = self.finalize_credential(cred, 1).await?;
                Ok(QrPoll::Done(Box::new(cred), profile))
            }
        }
    }

    async fn finalize_credential(
        &self,
        mut credential: Credential,
        fallback_login_type: i64,
    ) -> Result<(Credential, AccountProfile)> {
        normalize_credential(&mut credential, None, fallback_login_type);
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

fn infer_login_type(musickey: &str) -> i64 {
    if musickey.starts_with("W_X_") {
        1
    } else if musickey.starts_with("Q_H_L_") {
        2
    } else {
        0
    }
}

fn normalize_timestamp_secs(ts: i64) -> i64 {
    if ts >= 1_000_000_000_000 {
        ts / 1000
    } else {
        ts
    }
}

fn is_credential_expired(cred: &Credential, now_secs: i64) -> bool {
    if cred.musickey_create_time > 0 && cred.key_expires_in > 0 {
        let created_secs = normalize_timestamp_secs(cred.musickey_create_time);
        if now_secs >= created_secs.saturating_add(cred.key_expires_in) {
            return true;
        }
    }
    cred.expired_at > 0 && now_secs >= normalize_timestamp_secs(cred.expired_at)
}

fn check_expired_indicates_expired(result: &qqmusic_api::Result<bool>) -> bool {
    matches!(
        result,
        Ok(true)
            | Err(QmError::CredentialExpired(_)
                | QmError::CredentialInvalid(_)
                | QmError::Http { status: 401, .. })
    )
}

fn normalize_credential(
    cred: &mut Credential,
    previous: Option<&Credential>,
    fallback_login_type: i64,
) -> bool {
    let mut changed = false;
    if cred.musicid <= 0
        && let Ok(id) = cred.str_musicid.trim().parse::<i64>()
        && id > 0
    {
        cred.musicid = id;
        changed = true;
    }
    if cred.login_type <= 0 {
        let inferred = infer_login_type(&cred.musickey);
        let resolved = if inferred > 0 {
            inferred
        } else if let Some(prev) = previous.filter(|p| p.login_type > 0) {
            prev.login_type
        } else {
            fallback_login_type
        };
        if resolved > 0 {
            cred.login_type = resolved;
            changed = true;
        }
    }
    if cred.encrypt_uin.trim().is_empty()
        && let Some(prev) = previous
        && prev.musicid == cred.musicid
        && !prev.encrypt_uin.trim().is_empty()
    {
        cred.encrypt_uin = prev.encrypt_uin.clone();
        changed = true;
    }
    if cred.expired_at <= 0 && cred.musickey_create_time > 0 && cred.key_expires_in > 0 {
        let created_secs = normalize_timestamp_secs(cred.musickey_create_time);
        cred.expired_at = created_secs.saturating_add(cred.key_expires_in);
        changed = true;
    }
    changed
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn now_secs() -> i64 {
    i64::try_from(now_ms() / 1000).unwrap_or(i64::MAX)
}

#[test]
fn credential_expiry_handles_expired_at_and_millisecond_timestamps() {
    let by_expired_at = Credential {
        expired_at: 1_700_000_000,
        ..Default::default()
    };
    assert!(!is_credential_expired(&by_expired_at, 1_699_999_999));
    assert!(is_credential_expired(&by_expired_at, 1_700_000_000));

    let ms_created = Credential {
        musickey_create_time: 1_700_000_000_000,
        key_expires_in: 3600,
        ..Default::default()
    };
    assert!(!is_credential_expired(&ms_created, 1_700_003_599));
    assert!(is_credential_expired(&ms_created, 1_700_003_600));

    assert!(!is_credential_expired(
        &Credential::default(),
        1_700_000_000
    ));
}

#[test]
fn normalize_credential_recovers_login_type_encrypt_uin_and_expiry() {
    let previous = Credential {
        musicid: 12345,
        login_type: 2,
        encrypt_uin: "enc123".into(),
        ..Default::default()
    };
    let mut refreshed = Credential {
        str_musicid: "12345".into(),
        musickey: "Q_H_L_token".into(),
        musickey_create_time: 1_700_000_000_000,
        key_expires_in: 7200,
        ..Default::default()
    };
    assert!(normalize_credential(&mut refreshed, Some(&previous), 0));
    assert_eq!(refreshed.musicid, 12345);
    assert_eq!(refreshed.login_type, 2);
    assert_eq!(refreshed.encrypt_uin, "enc123");
    assert_eq!(refreshed.expired_at, 1_700_007_200);
    assert!(!normalize_credential(&mut refreshed, Some(&previous), 0));

    let mut wx = Credential {
        musicid: 99,
        musickey: "W_X_token".into(),
        ..Default::default()
    };
    assert!(normalize_credential(&mut wx, None, 0));
    assert_eq!(wx.login_type, 1);

    let mut fallback = Credential {
        musicid: 88,
        musickey: "opaque".into(),
        ..Default::default()
    };
    assert!(normalize_credential(&mut fallback, None, 1));
    assert_eq!(fallback.login_type, 1);
}

#[test]
fn check_expired_only_treats_explicit_auth_failures_as_expired() {
    assert!(check_expired_indicates_expired(&Ok(true)));
    assert!(!check_expired_indicates_expired(&Ok(false)));
    assert!(check_expired_indicates_expired(&Err(
        QmError::CredentialExpired("expired".into())
    )));
    assert!(check_expired_indicates_expired(&Err(QmError::Http {
        status: 401,
        body: String::new(),
    })));
    assert!(!check_expired_indicates_expired(&Err(QmError::Login {
        message: "rate limited".into(),
        code: 2001,
    })));
    assert!(!check_expired_indicates_expired(&Err(QmError::Network(
        qqmusic_api::NetworkError {
            kind: qqmusic_api::NetworkErrorKind::Timeout,
            message: "timeout".into(),
        },
    ))));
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
