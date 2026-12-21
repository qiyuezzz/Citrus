//! 恢复和切换账号，更新用户菜单及头像，并处理当前会话过期。

use super::{Account, Ui};
use crate::api::{AccountProfile, Error};
use gtk::{gdk, glib};
use std::rc::Rc;

impl Ui {
    pub fn credential(&self) -> Option<qqmusic_api::Credential> {
        self.account.borrow().as_ref().map(|a| a.credential.clone())
    }

    /// 标识当前登录会话。即使重新登录同一账号，旧请求也不能更新新头像或触发退出。
    pub fn account_epoch(&self) -> u64 {
        self.account_epoch.get()
    }

    pub fn restore_account(self: &Rc<Self>) {
        let epoch = self.account_epoch.get();
        self.restoring_account.set(true);
        let api = self.api.clone();
        let task = self
            .runtime
            .spawn(async move { api.restore_session().await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let restored = task.await;
            let Some(ui) = weak.upgrade() else { return };
            ui.restoring_account.set(false);
            if let Ok(Some((credential, profile, needs_save))) = restored
                && ui.account_epoch.get() == epoch
                && ui.account.borrow().is_none()
            {
                if needs_save {
                    ui.runtime
                        .spawn(ui.api.persist_credential(credential.clone()));
                }
                ui.finish_login(credential, profile);
                return;
            }
            if ui.location.borrow().0.needs_account() && ui.credential().is_none() {
                ui.reload();
            }
        });
    }

    pub fn finish_login(
        self: &Rc<Self>,
        credential: qqmusic_api::Credential,
        profile: AccountProfile,
    ) {
        let name = if profile.nickname.trim().is_empty() {
            "QQ 音乐账号".into()
        } else {
            profile.nickname
        };
        self.set_account(Some(Account {
            credential,
            name,
            avatar: None,
        }));
        if let Some(url) = profile.avatar_url {
            self.load_account_avatar(url, self.account_epoch.get());
        }
    }

    pub fn complete_login(
        self: &Rc<Self>,
        credential: qqmusic_api::Credential,
        profile: AccountProfile,
    ) {
        self.finish_login(credential.clone(), profile);
        let epoch = self.account_epoch.get();
        let task = self.runtime.spawn(self.api.persist_credential(credential));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            if ui.account_epoch.get() != epoch {
                return;
            }
            if matches!(result, Ok(Ok(()))) {
                ui.report("已登录 QQ 音乐");
            } else {
                ui.report("已登录 QQ 音乐，但未能保存到系统凭据库，下次启动需重新登录");
            }
        });
    }

    pub fn set_account(self: &Rc<Self>, account: Option<Account>) {
        self.player.clear_preload();
        let epoch = self.account_epoch.get() + 1;
        self.account_epoch.set(epoch);
        self.liked.invalidate();
        self.restoring_account.set(false);
        let logged_in = account.is_some();
        self.sidebar_account.apply(account.as_ref());
        self.account.replace(account);
        if logged_in {
            self.restore_matching_queue();
            self.update_liked();
            self.refresh_sidebar_playlists(true);
        } else {
            self.clear_sidebar_playlists();
            if !self.player.track().is_some_and(|t| t.is_local()) {
                self.player.clear();
                self.theme.set_texture(None);
            }
        }
        if !self.location.borrow().0.is_local() {
            self.reload();
        }
    }

    fn load_account_avatar(self: &Rc<Self>, url: String, expected_epoch: u64) {
        let api = self.api.clone();
        let download = self.runtime.spawn(async move { api.artwork(url).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(Some(bytes)) = download.await else {
                return;
            };
            let Some(ui) = weak.upgrade() else { return };
            if ui.account_epoch.get() == expected_epoch
                && let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes))
            {
                if let Some(account) = ui.account.borrow_mut().as_mut() {
                    account.avatar = Some(texture.clone());
                }
                ui.sidebar_account.avatar.set_custom_image(Some(&texture));
            }
        });
    }

    pub fn expire_account(self: &Rc<Self>, error: &Error, expected_epoch: u64) -> bool {
        if error.auth_expired
            && self.credential().is_some()
            && self.account_epoch.get() == expected_epoch
        {
            self.runtime.spawn(self.api.logout());
            self.set_account(None);
            self.report("QQ 音乐登录已过期，请重新登录。");
            return true;
        }
        false
    }
}
