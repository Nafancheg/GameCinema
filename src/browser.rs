use super::*;
use bar::*;
use privacy::{Choice, Clear, Policy};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::mpsc};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::Foundation::{HWND as Handle, RECT as Bounds},
    core::{Interface, PCWSTR, PWSTR},
};
type Res<T> = webview2_com::Result<T>;
fn err(s: &str) -> webview2_com::Error {
    webview2_com::Error::CallbackError(s.to_owned())
}
fn site(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https")
        && !host.is_empty()
        && !host.contains('@')
        && !s
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}
fn url(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() || s.contains('\\') || s.chars().any(char::is_control) {
        return None;
    }
    let s = if site(s) {
        s.to_owned()
    } else if s.contains(':') {
        return None;
    } else {
        format!("https://{s}")
    };
    site(&s).then_some(s)
}
fn environment(path: PathBuf) -> Res<ICoreWebView2Environment> {
    let (tx, rx) = mpsc::channel();
    let dir = wide(&path.to_string_lossy());
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            let options: ICoreWebView2EnvironmentOptions =
                CoreWebView2EnvironmentOptions::default().into();
            options
                .cast::<ICoreWebView2EnvironmentOptions5>()?
                .SetEnableTrackingPrevention(true)?;
            Ok(CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(dir.as_ptr()),
                &options,
                &handler,
            )?)
        }),
        Box::new(move |status, env| {
            status?;
            let _ = tx.send(env);
            Ok(())
        }),
    )?;
    rx.recv()
        .ok()
        .flatten()
        .ok_or_else(|| err("WebView2 environment"))
}

fn player_script(p: Policy) -> String {
    let level = if p.attenuate {
        format!("{}/100", p.ad_percent)
    } else {
        "null".to_owned()
    };
    format!("{}({level})", include_str!("player.js").trim_end())
}
fn rutube_page(url: &str) -> bool {
    url.starts_with("https://rutube.ru/") || url.starts_with("https://www.rutube.ru/")
}
const START_PROMOS: &str = include_str!("rutube.js");
const STOP_PROMOS: &str = "window[Symbol.for('GameCinema.rutubePromos')]?.()";

mod tabs;
use tabs::{Slot, TabState};

struct Tab {
    controller: ICoreWebView2Controller,
    web: ICoreWebView2,
    local_page: Rc<RefCell<String>>,
    state: Rc<TabState>,
}
impl Drop for Tab {
    fn drop(&mut self) {
        unsafe {
            let _ = self.controller.Close();
        }
    }
}
impl Tab {
    fn profile(&self) -> Res<ICoreWebView2Profile> {
        unsafe { Ok(self.web.cast::<ICoreWebView2_13>()?.Profile()?) }
    }
    fn protect(&self, p: Policy) -> Res<()> {
        unsafe {
            let profile = self.profile()?;
            let mut private = windows::core::BOOL::default();
            profile.IsInPrivateModeEnabled(&mut private)?;
            if private.as_bool() != p.private {
                return Err(err("WebView2 не подтвердил режим профиля."));
            }
            let credentials = profile.cast::<ICoreWebView2Profile6>()?;
            credentials.SetIsPasswordAutosaveEnabled(false)?;
            credentials.SetIsGeneralAutofillEnabled(false)?;
            let mut autosave = windows::core::BOOL::default();
            let mut autofill = windows::core::BOOL::default();
            credentials.IsPasswordAutosaveEnabled(&mut autosave)?;
            credentials.IsGeneralAutofillEnabled(&mut autofill)?;
            if autosave.as_bool() || autofill.as_bool() {
                return Err(err(
                    "WebView2 не подтвердил отключение сохранения паролей и автозаполнения.",
                ));
            }
            profile
                .cast::<ICoreWebView2Profile3>()?
                .SetPreferredTrackingPreventionLevel(if p.strict {
                    COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
                } else {
                    COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED
                })?;
            Ok(())
        }
    }
    fn clear(&self, which: Clear) -> Res<()> {
        let profile = self.profile()?.cast::<ICoreWebView2Profile2>()?;
        let kinds = match which {
            Clear::History => {
                COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY
                    | COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY
                    | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE
            }
            Clear::Sites => COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE,
            Clear::Profile => COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_PROFILE,
            Clear::Books => return Err(err("Закладки хранятся отдельно.")),
        };
        ClearBrowsingDataCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe { Ok(profile.ClearBrowsingData(kinds, &handler)?) }),
            Box::new(|status| {
                status?;
                Ok(())
            }),
        )
    }
    fn new(
        env: &ICoreWebView2Environment,
        h: HWND,
        pop: Rc<RefCell<Vec<String>>>,
        policy: Rc<Cell<Policy>>,
    ) -> Res<Self> {
        let (tx, rx) = mpsc::channel();
        let env = env.clone();
        let private = policy.get().private;
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                if private {
                    let modern = env.cast::<ICoreWebView2Environment10>()?;
                    let options = modern.CreateCoreWebView2ControllerOptions()?;
                    options.SetProfileName(PCWSTR(w!("GameCinemaPrivate")))?;
                    options.SetIsInPrivateModeEnabled(true)?;
                    return Ok(modern.CreateCoreWebView2ControllerWithOptions(
                        Handle(h),
                        &options,
                        &handler,
                    )?);
                }
                Ok(env.CreateCoreWebView2Controller(Handle(h), &handler)?)
            }),
            Box::new(move |status, c| {
                status?;
                let _ = tx.send(c);
                Ok(())
            }),
        )?;
        let controller = rx
            .recv()
            .ok()
            .flatten()
            .ok_or_else(|| err("WebView2 controller"))?;
        unsafe {
            let web = controller.CoreWebView2()?;
            controller.SetIsVisible(false)?;
            let tab = Self {
                controller,
                web: web.clone(),
                local_page: Rc::default(),
                state: Rc::default(),
            };
            tab.protect(policy.get())?;
            let s = web.Settings()?;
            s.SetAreHostObjectsAllowed(false)?;
            s.SetIsWebMessageEnabled(false)?;
            s.SetAreDevToolsEnabled(false)?;
            let credentials = s.cast::<ICoreWebView2Settings4>()?;
            credentials.SetIsPasswordAutosaveEnabled(false)?;
            credentials.SetIsGeneralAutofillEnabled(false)?;
            s.cast::<ICoreWebView2Settings8>()?
                .SetIsReputationCheckingRequired(true)?;
            let promos = policy.clone();
            let mut token = 0;
            let permissions = policy.clone();
            web.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                            .SetSavesInProfile(false)?;
                        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                        a.PermissionKind(&mut kind)?;
                        if permissions.get().deny && kind != COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY {
                            a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if let Ok(w) = web.cast::<ICoreWebView2_27>() {
                let capture = policy.clone();
                w.add_ScreenCaptureStarting(
                    &ScreenCaptureStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(a) = args
                            && capture.get().deny
                        {
                            a.SetCancel(true)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            web.cast::<ICoreWebView2_14>()?
                .add_ServerCertificateErrorDetected(
                    &ServerCertificateErrorDetectedEventHandler::create(Box::new(|_, args| {
                        if let Some(a) = args {
                            a.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            web.cast::<ICoreWebView2_18>()?
                .add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                        if let Some(a) = args {
                            a.SetCancel(true)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            let local_page = tab.local_page.clone();
            let state = tab.state.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut p = PWSTR::null();
                        a.Uri(&mut p)?;
                        let uri = CoTaskMemPWSTR::from(p).to_string();
                        state.idle.set(None);
                        if !site(&uri) && uri != "about:blank" && uri != *local_page.borrow() {
                            a.SetCancel(true)?;
                            send(h, UPDATE, 0);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?;
                        let mut initiated = windows::core::BOOL::default();
                        a.IsUserInitiated(&mut initiated)?;
                        if initiated.as_bool() && !policy.get().no_popups {
                            let mut p = PWSTR::null();
                            a.Uri(&mut p)?;
                            let uri = CoTaskMemPWSTR::from(p).to_string();
                            if site(&uri) {
                                pop.borrow_mut().push(uri);
                                send(h, POPUP, 0);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            {
                let w = web.cast::<ICoreWebView2_4>()?;
                w.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(|_, args| {
                        if let Some(a) = args {
                            a.SetCancel(true)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            let state = tab.state.clone();
            web.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |_, _| {
                    state.idle.set(None);
                    send(h, UPDATE, 0);
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |_, _| {
                    send(h, UPDATE, 0);
                    Ok(())
                })),
                &mut token,
            )?;
            // Stop projecting a replaced document before it can paint a whole
            // new page. Completion can also arrive late for the original page.
            web.add_ContentLoading(
                &ContentLoadingEventHandler::create(Box::new(move |sender, _| {
                    if let Some(v) = sender {
                        send(h, NAVIGATED, v.as_raw() as isize);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let state = tab.state.clone();
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    send(h, UPDATE, 0);
                    // Rebuild the original start -> site history so Back still works.
                    if let Some(page) = state.restore.take()
                        && let (Some(view), Some(args)) = (sender.as_ref(), args)
                    {
                        let mut ok = windows::core::BOOL::default();
                        args.IsSuccess(&mut ok)?;
                        let mut url = PWSTR::null();
                        view.Source(&mut url)?;
                        let uri = CoTaskMemPWSTR::from(url).to_string();
                        if ok.as_bool() && uri == "about:blank" {
                            view.Navigate(PCWSTR(wide(page.url).as_ptr()))?;
                            return Ok(());
                        }
                    }
                    if promos.get().close_promos
                        && let Some(view) = sender.as_ref()
                    {
                        let mut url = PWSTR::null();
                        view.Source(&mut url)?;
                        if rutube_page(&CoTaskMemPWSTR::from(url).to_string()) {
                            view.ExecuteScript(PCWSTR(wide(START_PROMOS).as_ptr()), None)?;
                        }
                    }
                    // A late navigation may wake a hidden WebView on its own.
                    if state.background.get()
                        && let Some(view) = sender
                    {
                        Tab::suspend(&view);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            Ok(tab)
        }
    }
    fn get(&self, title: bool) -> String {
        let mut p = PWSTR::null();
        unsafe {
            let _ = if title {
                self.web.DocumentTitle(&mut p)
            } else {
                self.web.Source(&mut p)
            };
        }
        CoTaskMemPWSTR::from(p).to_string()
    }
    // NavigateToString reports a data: URI during NavigationStarting. Only
    // accept the exact HTML supplied by the app, never an arbitrary data URL.
    fn local(&self, html: &str) -> Res<()> {
        use windows_sys::Win32::Security::Cryptography::{
            CRYPT_STRING_BASE64, CRYPT_STRING_NOCRLF, CryptBinaryToStringA,
        };
        let mut bytes = vec![0u8; html.len().div_ceil(3) * 4 + 1];
        let mut size = bytes.len() as u32;
        unsafe {
            if CryptBinaryToStringA(
                html.as_ptr(),
                html.len() as u32,
                CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
                bytes.as_mut_ptr(),
                &mut size,
            ) == 0
            {
                return Err(err("Не удалось подготовить локальную страницу."));
            }
            *self.local_page.borrow_mut() = format!(
                "data:text/html;charset=utf-8;base64,{}",
                String::from_utf8_lossy(&bytes[..size as usize])
            );
            self.web.NavigateToString(PCWSTR(wide(html).as_ptr()))?;
        }
        Ok(())
    }
    fn navigate(&self, s: &str) -> Res<()> {
        self.state.restore.set(None);
        unsafe {
            if s.is_empty() {
                self.local(include_str!("home.html"))?;
            } else if site(s) {
                self.web.Navigate(PCWSTR(wide(s).as_ptr()))?;
            } else {
                return Err(err(
                    "Открываются только адреса HTTPS без логина и пароля в ссылке.",
                ));
            }
        }
        Ok(())
    }
    fn script(&self, js: &str) -> Res<String> {
        let web = self.web.clone();
        let source = wide(js);
        let (tx, rx) = mpsc::channel();
        ExecuteScriptCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                Ok(web.ExecuteScript(PCWSTR(source.as_ptr()), &handler)?)
            }),
            Box::new(move |status, response| {
                status?;
                let _ = tx.send(response);
                Ok(())
            }),
        )?;
        rx.recv().map_err(|_| err("script"))
    }
    fn bounds(&self, h: HWND, top: i32) -> Res<()> {
        let r = bar::bounds(h);
        unsafe {
            self.controller.SetBounds(Bounds {
                left: 0,
                top,
                right: r.right.max(1),
                bottom: r.bottom.max(top + 1),
            })?;
            self.controller.NotifyParentWindowPositionChanged()?;
        }
        Ok(())
    }
}

pub struct Browser {
    pub hwnd: HWND,
    env: ICoreWebView2Environment,
    tabs: Vec<Slot>,
    index: usize,
    pop: Rc<RefCell<Vec<String>>>,
    folder: PathBuf,
    policy: Rc<Cell<Policy>>,
    books: Vec<String>,
    pub ratio: i32,
    pub hidden: bool,
    pub capturing: bool,
    last_url: String,
}
impl Drop for Browser {
    fn drop(&mut self) {
        self.tabs.clear();
        unsafe {
            DestroyWindow(self.hwnd);
            #[cfg(test)]
            UnregisterClassW(bar::CLASS, GetModuleHandleW(null()));
        }
    }
}

impl Browser {
    pub fn new(folder: PathBuf) -> Res<Self> {
        std::fs::create_dir_all(&folder).map_err(|_| err("папка профиля"))?;
        let policy = Policy::load(&folder).map_err(|_| {
            err("Не удалось прочитать настройки конфиденциальности. Профиль не открыт.")
        })?;
        let books = privacy::load_books(&folder)
            .map_err(|_| err("Windows не удалось открыть или защитить закладки."))?
            .lines()
            .filter(|s| site(s))
            .take(100)
            .map(str::to_owned)
            .collect();
        let env = environment(folder.join("WebView2"))?;
        let hwnd = unsafe { bar::create_browser() };
        if hwnd.is_null() {
            return Err(err("окно браузера"));
        }
        let mut b = Self {
            hwnd,
            env,
            tabs: Vec::new(),
            index: 0,
            pop: Rc::default(),
            folder,
            policy: Rc::new(Cell::new(policy)),
            books,
            ratio: 0,
            hidden: false,
            capturing: false,
            last_url: String::new(),
        };
        b.add("")?;
        Ok(b)
    }
    fn resize(&self) -> Res<()> {
        unsafe {
            if self.ratio == 0 && !self.capturing {
                let tab = self.tab();
                let minimized = IsIconic(self.hwnd) != 0;
                let sleep = minimized && tab.can_sleep_minimized();
                // The user can restore the window during the asynchronous check.
                let show = !minimized || IsIconic(self.hwnd) == 0;
                if show {
                    tab.bounds(self.hwnd, bar::height(self.hwnd))?;
                }
                tab.controller.SetIsVisible(show)?;
                if sleep && !show {
                    Tab::suspend(&tab.web);
                }
            }
        }
        Ok(())
    }
    fn refresh(&mut self) {
        bar::set(
            self.hwnd,
            PRIVACY,
            if self.policy.get().private {
                "Приватно"
            } else {
                "Настройки"
            },
        );
        let s = self.tab().get(false);
        if s != self.last_url {
            bar::set(self.hwnd, ADDRESS, if site(&s) { &s } else { "" });
            self.last_url = s;
        }
        let title = self.tab().get(true);
        bar::set(
            self.hwnd,
            TABS,
            &format!(
                "{} / {}    ▾    {}",
                self.index + 1,
                self.tabs.len(),
                if title.is_empty() {
                    "Новая вкладка"
                } else {
                    &title
                }
            ),
        );
        unsafe {
            let mut yes = windows::core::BOOL::default();
            let w = &self.tab().web;
            let _ = w.CanGoBack(&mut yes);
            EnableWindow(child(self.hwnd, BACK), yes.0);
            let _ = w.CanGoForward(&mut yes);
            EnableWindow(child(self.hwnd, NEXT), yes.0);
            EnableWindow(child(self.hwnd, CLOSE_TAB), (self.tabs.len() > 1).into());
        }
    }
    fn menu(&self, id: usize, items: &[String]) -> usize {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return 0;
            }
            for (i, s) in items.iter().enumerate() {
                let caption = s
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(95)
                    .collect::<String>()
                    .replace('&', "&&");
                AppendMenuW(
                    menu,
                    if id == TABS && self.index == i {
                        MF_CHECKED
                    } else {
                        MF_STRING
                    },
                    i + 1,
                    wide(&caption).as_ptr(),
                );
            }
            let mut r = RECT::default();
            GetWindowRect(child(self.hwnd, id), &mut r);
            let n = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                r.left,
                r.bottom,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            n as usize
        }
    }
    fn bookmarks(&mut self) -> Res<()> {
        let s = self.tab().get(false);
        let existing = self.books.iter().position(|v| *v == s);
        let mut items = self.books.clone();
        items.insert(
            0,
            if existing.is_some() {
                "Удалить из закладок".into()
            } else {
                "Добавить страницу".into()
            },
        );
        match self.menu(BOOKS, &items) {
            0 => (),
            1 => {
                let mut books = self.books.clone();
                if let Some(i) = existing {
                    books.remove(i);
                } else if site(&s) && books.len() < 100 {
                    if self.policy.get().private
                        && !privacy::confirm(
                            self.hwnd,
                            "Закладка с полным адресом сохранится и после закрытия приватного сеанса. Добавить её?",
                        )
                    {
                        return Ok(());
                    }
                    books.push(s);
                } else {
                    return Err(err("Откройте сайт или освободите место в закладках."));
                }
                privacy::save_books(&self.folder, &books)
                    .map_err(|_| err("Windows не удалось защитить закладки."))?;
                self.books = books;
            }
            i => self.tab().navigate(&items[i - 1])?,
        }
        Ok(())
    }
    // Close all old documents before clearing data. Keep a clean controller
    // alive so that a page cannot re-create cookies or retain back history.
    fn reset(&mut self, policy: Rc<Cell<Policy>>) -> Res<()> {
        let fresh = Tab::new(&self.env, self.hwnd, self.pop.clone(), policy.clone())?;
        fresh.navigate("")?;
        self.tabs = vec![Slot::Live(fresh)];
        self.index = 0;
        self.pop.borrow_mut().clear();
        self.policy = policy;
        self.last_url.clear();
        bar::set(self.hwnd, ADDRESS, "");
        self.resize()?;
        self.refresh();
        Ok(())
    }
    fn erase(&mut self, which: Clear) -> Res<()> {
        if which == Clear::Books {
            privacy::save_books(&self.folder, &[])
                .map_err(|_| err("Не удалось удалить закладки."))?;
            self.books.clear();
        } else {
            self.reset(self.policy.clone())?;
            self.tab().clear(which)?;
            self.tab().protect(self.policy.get())?;
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Res<()> {
        let p = self.policy.get();
        if !p.private && p.forget_history {
            let clean = Tab::new(&self.env, self.hwnd, self.pop.clone(), self.policy.clone())?;
            self.tabs.clear();
            clean.clear(Clear::History)?;
        }
        Ok(())
    }
    fn apply_policy(&mut self, new: Policy) -> Res<()> {
        let old = self.policy.get();
        if new == old {
            return Ok(());
        }
        if new.private != old.private {
            if !old.private && new.forget_history {
                self.erase(Clear::History)?;
            }
            self.reset(Rc::new(Cell::new(new)))?;
        } else {
            self.tab().protect(new)?;
            self.policy.set(new);
            if old.close_promos != new.close_promos {
                let js = if new.close_promos {
                    START_PROMOS
                } else {
                    STOP_PROMOS
                };
                for (i, slot) in self.tabs.iter().enumerate() {
                    let Slot::Live(tab) = slot else { continue };
                    if !rutube_page(&tab.get(false)) {
                        continue;
                    }
                    if i != self.index {
                        unsafe {
                            tab.web.cast::<ICoreWebView2_3>()?.Resume()?;
                        }
                    }
                    if tab.script(js).is_err() {
                        // A document that cannot acknowledge revocation must not keep an observer.
                        unsafe {
                            tab.web.Reload()?;
                        }
                    }
                    if i != self.index {
                        Tab::suspend(&tab.web);
                    }
                }
            }
            self.trim_tabs();
            if new.no_popups {
                self.pop.borrow_mut().clear();
            }
        }
        self.refresh();
        new.save(&self.folder).map_err(|_| {
            err("Режим изменён до выхода. Не удалось сохранить настройки на диске.")
        })?;
        Ok(())
    }
    fn preferences(&mut self) -> Res<()> {
        let p = self.policy.get();
        match privacy::dialog(self.hwnd, p).map_err(|_| err("Не удалось открыть настройки."))?
        {
            Choice::Cancel => Ok(()),
            Choice::Apply(next) => {
                if next.private != p.private
                    && !privacy::confirm(
                        self.hwnd,
                        if p.private {
                            "Завершить приватный сеанс и закрыть все вкладки? Входы этого сеанса будут потеряны."
                        } else if next.forget_history {
                            "Закрыть вкладки, очистить историю и кэш обычного профиля и начать приватный сеанс? Файлы cookie обычного профиля сохранятся."
                        } else {
                            "Закрыть все вкладки и открыть приватный сеанс? Входы обычного профиля сохранятся."
                        },
                    )
                {
                    return Ok(());
                }
                self.apply_policy(next)
            }
            Choice::Erase(which) => {
                let warning = match which {
                    Clear::History => {
                        "Закрыть вкладки и очистить историю и кэш? Файлы cookie останутся."
                    }
                    Clear::Sites => {
                        "Закрыть вкладки и удалить файлы cookie и локальные данные сайтов? В аккаунты придётся войти заново."
                    }
                    Clear::Profile => {
                        "Закрыть вкладки и удалить все данные текущего профиля WebView2, включая входы, историю, кэш и разрешения? Закладки останутся."
                    }
                    Clear::Books => "Удалить все закладки GameCinema? Это касается обоих режимов.",
                };
                if privacy::confirm(self.hwnd, warning) {
                    self.erase(which)?;
                    alert(self.hwnd, "Выбранные данные удалены.");
                }
                Ok(())
            }
        }
    }
    pub fn command(&mut self, id: usize, value: isize) -> Res<()> {
        unsafe {
            if id == RESIZE {
                return self.resize();
            }
            if id == TRIM_TABS {
                self.trim_tabs();
                return Ok(());
            }
            if id == UPDATE || id == NAVIGATED {
                self.refresh();
                if self.ratio > 0 && id == NAVIGATED && value == self.tab().web.as_raw() as isize {
                    let _ = self.tab().controller.SetIsVisible(false);
                    send(self.hwnd, LEAVE, 0);
                }
                return Ok(());
            }
            if self.capturing || self.ratio != 0 {
                self.pop.borrow_mut().clear();
                return Ok(());
            }
            match id {
                BACK => self.tab().web.GoBack()?,
                NEXT => self.tab().web.GoForward()?,
                RELOAD => self.tab().web.Reload()?,
                HOME => self.tab().navigate("")?,
                VISIT => {
                    let input = bar::text(child(self.hwnd, ADDRESS));
                    let Some(link) = url(&input) else {
                        bar::set(
                            self.hwnd,
                            ADDRESS,
                            if site(&self.last_url) {
                                &self.last_url
                            } else {
                                ""
                            },
                        );
                        return Err(err(
                            "Введите адрес HTTPS без логина и пароля, например rutube.ru",
                        ));
                    };
                    self.tab().navigate(&link)?;
                    self.tab()
                        .controller
                        .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
                }
                NEW => self.add("")?,
                CLOSE_TAB if self.tabs.len() > 1 => self.close_current()?,
                TABS => {
                    let titles = self.tabs.iter().map(Slot::title).collect::<Vec<_>>();
                    let i = self.menu(TABS, &titles);
                    if i > 0 {
                        self.switch(i - 1)?;
                    }
                }
                BOOKS => self.bookmarks()?,
                PRIVACY => self.preferences()?,
                POPUP => {
                    let next = self.pop.borrow_mut().pop();
                    if let Some(s) = next {
                        self.add(&s)?
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }
    pub fn open(&self) {
        unsafe {
            ShowWindow(
                self.hwnd,
                if IsIconic(self.hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(self.hwnd);
        }
    }
    pub fn capture(&mut self) -> Res<()> {
        self.tab().pause();
        self.tab().sleep()?;
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.capturing = true;
        Ok(())
    }
    pub fn enter(&mut self, overlay: HWND) -> Res<()> {
        let result = self.tab().script(&player_script(self.policy.get()))?;
        let ratio = result.parse::<i32>().unwrap_or_default();
        if !(10..=20000).contains(&ratio) {
            return Err(err(
                "Запустите видео на странице и повторите. Для встроенных фреймов доступен «Захват окна».",
            ));
        }
        unsafe {
            if let Err(e) = self.tab().controller.SetParentWindow(Handle(overlay)) {
                let _ = self.tab().script(RESTORE);
                return Err(e.into());
            }
            self.ratio = ratio;
            self.hidden = false;
            ShowWindow(self.hwnd, SW_HIDE);
        }
        Ok(())
    }
    pub fn leave(&mut self) -> Res<()> {
        if self.ratio != 0 {
            unsafe {
                self.tab().controller.SetParentWindow(Handle(self.hwnd))?;
            }
            let _ = self.tab().script(RESTORE);
        }
        self.ratio = 0;
        self.hidden = false;
        self.tab().state.background.set(false);
        self.capturing = false;
        self.resize()?;
        if !cfg!(test) {
            self.open();
        }
        Ok(())
    }
    pub fn draw(&self, h: HWND, prefs: &mut Settings, center: Option<POINT>) -> bool {
        unsafe {
            if self.hidden {
                ShowWindow(h, SW_HIDE);
                // Hiding the overlay stops drawing. Keep the page running for audio.
                return self.tab().controller.SetIsVisible(false).is_ok();
            }
            if overlay::place(
                h,
                self.hwnd,
                prefs,
                layout::rect(0, 0, self.ratio, 1000),
                center,
            )
            .is_none()
            {
                return false;
            }
            ShowWindow(h, SW_SHOWNOACTIVATE);
            self.tab().bounds(h, 0).is_ok() && self.tab().controller.SetIsVisible(true).is_ok()
        }
    }
    pub fn supports_ad_skip(&self) -> bool {
        let url = self.tab().get(false);
        [
            "https://www.youtube.com/",
            "https://youtube.com/",
            "https://m.youtube.com/",
            "https://rutube.ru/",
            "https://www.rutube.ru/",
            "https://vkvideo.ru/",
            "https://www.vkvideo.ru/",
            "https://vk.com/",
            "https://www.vk.com/",
        ]
        .iter()
        .any(|base| url.starts_with(base))
    }
    pub fn auto_skip_enabled(&self) -> bool {
        self.policy.get().auto_skip && self.supports_ad_skip()
    }
    pub fn skip_ad(&self, manual: bool) -> bool {
        if self.ratio == 0 || self.hidden || (!manual && !self.policy.get().auto_skip) {
            return false;
        }
        if !self.supports_ad_skip() && !(cfg!(test) && self.tab().get(false) == "about:blank") {
            return false;
        }
        self.click_skip(manual).unwrap_or(false)
    }
    fn click_skip(&self, manual: bool) -> Res<bool> {
        let tab = self.tab();
        // Check the hit target again in this document. Only the raised player
        // skip control may receive an input pair, never the ad behind it.
        let answer=tab.script(&format!(r#"(() => {{
            const p=window[Symbol.for('GameCinema.player')]?.skipPoint({manual});
            if (!p) return null;
            const [x,y]=p;
            const host=document.elementFromPoint(x,y);
            const root=host?.closest("vk-video-player") && host.shadowRoot;
            const node=root ? root.elementFromPoint(x,y) : host;
            const button=node?.closest('[data-gamecinema-skip]:popover-open');
            if (!button || node.closest('a[href],[disabled],[aria-disabled=true],[inert]')) return null;
            const yt=button.matches('.ytp-skip-ad-button,.ytp-ad-skip-button-modern,.ytp-ad-skip-button') &&
                button.closest('#movie_player.ad-showing,#movie_player.ad-interrupting');
            const ru=button.matches('button[data-testid="advert-skip"][aria-label="Пропустить рекламу"]') &&
                button.closest('[data-testid="advert"]')?.querySelector(
                    ':is(video.raichu-adver-tag,#native-advert_container video)[data-gamecinema-video]:popover-open');
            const label=(button.ariaLabel || button.textContent).trim().replace(/\s+/g,' ');
            const ads='.ads-container,[data-testid="ad-container"]';
            const vk=root && root.querySelector('video[data-gamecinema-video]:popover-open')?.closest(ads) &&
                button.matches('button[data-testid="ad-skip-button"]:enabled,div[data-testid="ad-skip-button"].skippable') &&
                /^(пропустить( рекламу)?|skip( ads?)?)$/i.test(label) &&
                !node.closest('.rb-adman-cta-btn,.rb-adman-cta-block,.disabled');
            if (!yt && !ru && !vk) return null;
            const r=button.getBoundingClientRect();
            if (Math.abs(x-r.left-r.width/2)>1 || Math.abs(y-r.top-r.height/2)>1) return null;
            return [x,y];
        }})()"#))?;
        let Some((x, y)) = answer
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .and_then(|v| v.split_once(','))
        else {
            return Ok(false);
        };
        let (Ok(x), Ok(y)) = (x.parse::<u16>(), y.parse::<u16>()) else {
            return Ok(false);
        };
        // The input is scoped to this WebView. Never move or click the desktop mouse.
        for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
            let web = tab.web.clone();
            let json = wide(&format!(
                r#"{{"type":"{kind}","x":{x},"y":{y},"button":"left","buttons":{buttons},"clickCount":1}}"#
            ));
            CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    Ok(web.CallDevToolsProtocolMethod(
                        PCWSTR(w!("Input.dispatchMouseEvent")),
                        PCWSTR(json.as_ptr()),
                        &handler,
                    )?)
                }),
                Box::new(move |status, _| {
                    status?;
                    Ok(())
                }),
            )?;
        }
        Ok(true)
    }
    pub fn media(&self, id: usize) -> Option<quick::Media> {
        let action = match id {
            PAUSE => "pause",
            REWIND => "back",
            FORWARD => "next",
            MUTE => "mute",
            DOWN => "quieter",
            UP => "louder",
            STATUS => "status",
            CAPTIONS => "captions",
            SKIP_AD => {
                self.skip_ad(true);
                "status"
            }
            _ => return None,
        };
        self.control(action, 0.0)
    }
    pub fn seek(&self, fraction: f64) -> Option<quick::Media> {
        self.control("seek", fraction.clamp(0.0, 1.0))
    }
    fn control(&self, action: &str, fraction: f64) -> Option<quick::Media> {
        let js = format!("window[Symbol.for('GameCinema.player')]?.control('{action}',{fraction})");
        let result = self.tab().script(&js).ok()?;
        let mut fields = result.strip_prefix('[')?.strip_suffix(']')?.split(',');
        let state = fields.next()?.parse::<u16>().ok()?;
        let mut number = || fields.next()?.parse::<f64>().ok().filter(|n| n.is_finite());
        let progress = number();
        let start = number().unwrap_or_default();
        let end = number().unwrap_or_default();
        Some(quick::Media {
            paused: state & 256 != 0,
            muted: state & 512 != 0,
            ad: state & 1024 != 0,
            can_skip: state & 3072 == 3072,
            show_cc: state & 4096 != 0,
            can_caption: state & 8192 != 0,
            captioned: state & 16384 != 0,
            volume: (state as u8).min(100),
            position: progress
                .filter(|v| (0.0..=1.0).contains(v) && end > start && (end - start).is_finite()),
            range: (start, end),
        })
    }
}
const RESTORE: &str = "window[Symbol.for('GameCinema.player')]?.close()";

#[cfg(test)]
mod audit;

#[cfg(test)]
mod tests {
    use super::*;
    fn ads_for_test() -> Policy {
        Policy {
            auto_skip: true,
            attenuate: true,
            close_promos: true,
            ..Policy::default()
        }
    }
    pub(super) fn pump(ms: u64) {
        unsafe {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            let mut m = MSG::default();
            while std::time::Instant::now() < until {
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    #[test]
    #[ignore = "Online smoke test with separate WebView2 test profile"]
    fn rutube_home() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b =
                Browser::new(std::env::current_dir().unwrap().join("target/test-online")).unwrap();
            SetWindowPos(
                b.hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            pump(400);
            let link = b
                .tab()
                .script("document.querySelector('nav a').href")
                .unwrap();
            assert_eq!(link, r#""https://rutube.ru/""#);
            b.tab()
                .script("document.querySelector('nav a').click()")
                .unwrap();
            let mut ready = false;
            for _ in 0..18 {
                pump(550);
                if b.tab()
                    .script("location.hostname==='rutube.ru' && document.links.length>4")
                    .is_ok_and(|s| s == "true")
                {
                    ready = true;
                    break;
                }
            }
            b.refresh();
            println!(
                "site loaded: {ready}, address: {}",
                bar::text(child(b.hwnd, ADDRESS)).starts_with("https://rutube.ru/")
            );
            b.capture().unwrap();
            b.leave().unwrap();
            drop(b);
            CoUninitialize();
            assert!(ready);
        }
    }

    #[test]
    #[ignore = "Online VK Video ad check with separate muted WebView2 profile"]
    fn vk_ads() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b =
                Browser::new(std::env::current_dir().unwrap().join("target/test-vk-ads")).unwrap();
            b.policy.set(ads_for_test());
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(b.hwnd, HWND_BOTTOM, 0, 0, 1100, 700, flags);
            pump(400);
            let url = std::env::var("GAMECINEMA_VK_TEST")
                .unwrap_or_else(|_| "https://vkvideo.ru/video-207666413_456242821".into());
            assert!(url.starts_with("https://vkvideo.ru/"));
            b.tab().navigate(&url).unwrap();
            let w = create(
                VIDEO,
                Some(overlay::proc),
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            let mut quiet_samples = 0;
            let mut clicks = 0;
            let mut resumed = false;
            let mut normal_samples = 0;
            let inspect = r#"(() => {
                const r=[...document.querySelectorAll('vk-video-player, vk-video-player *')]
                    .find(e=>e.shadowRoot?.querySelector('video.player-media'))?.shadowRoot;
                const main=r?.querySelector('video.player-media');
                const ad=r?.querySelector('[data-testid=ad-container] video');
                if(!main) return null;
                if(!window.gcWatched){
                    window.gcWatched=true;
                    window.gcSent=0;
                    r.addEventListener('click',e=>{
                        if(e.isTrusted && e.target.closest('[data-testid=ad-skip-button]')) window.gcSent++;
                    },true);
                }
                if (ad && !ad.paused && ad.videoWidth && !ad.closest('.ads-container.hidden')) {
                    const projected=ad.matches(':popover-open');
                    const quiet=Math.abs(ad.volume-main.volume*.15)<.0001 && (!main.muted || ad.muted);
                    return [true,projected,quiet];
                }
                if(!main.paused && main.videoWidth) return [false,main.matches(':popover-open')];
                return null;
            })()"#;
            for tick in 0..180 {
                pump(450);
                let state = b.tab().script(inspect).unwrap();
                if tick > 55 && b.ratio == 0 {
                    break;
                }
                if state == "null" {
                    continue;
                }
                if b.ratio == 0 {
                    assert!(b.supports_ad_skip());
                    b.enter(w).unwrap();
                    SetWindowPos(w, HWND_BOTTOM, 0, 0, 608, 342, flags);
                    b.tab().bounds(w, 0).unwrap();
                    continue;
                }
                if state.starts_with("[true,") {
                    assert_eq!(state, "[true,true,true]", "VK ad not projected and quiet");
                    quiet_samples += 1;
                    if b.skip_ad(false) {
                        clicks += 1;
                    }
                } else if state == "[false,true]" {
                    pump(180);
                    assert!(b.media(STATUS).is_some_and(|s| !s.ad && !s.can_skip));
                    normal_samples += 1;
                    if quiet_samples > 0 {
                        resumed = true;
                        break;
                    }
                    if normal_samples >= 16 {
                        break;
                    }
                }
            }
            let received = b.tab().script("window.gcSent").unwrap();
            if b.ratio != 0 {
                b.leave().unwrap();
            }
            DestroyWindow(w);
            println!(
                "VK main playback samples: {normal_samples}, quiet ad samples: {quiet_samples}, skip attempts: {clicks}, trusted clicks: {received}"
            );
            assert!(normal_samples > 0 && (quiet_samples == 0 || resumed));
            if clicks > 0 {
                assert_eq!(received, clicks.to_string());
            }
            drop(b);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "Online VK Video check with separate muted WebView2 profile"]
    fn vk_video() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b = Browser::new(
                std::env::current_dir()
                    .unwrap()
                    .join("target/test-vk-video"),
            )
            .unwrap();
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(b.hwnd, HWND_BOTTOM, 0, 0, 1100, 700, flags);
            pump(400);
            let url = std::env::var("GAMECINEMA_VK_TEST")
                .unwrap_or_else(|_| "https://vkvideo.ru/video-220754053_456248470".into());
            assert!(url.starts_with("https://vkvideo.ru/"));
            b.tab().navigate(&url).unwrap();
            let check = |tab: &Tab, expr: &str| {
                let script = format!(
                    r#"(() => {{
                    const root=[...document.querySelectorAll('vk-video-player, vk-video-player *')]
                        .find(e=>e.shadowRoot?.querySelector('video'))?.shadowRoot;
                    const v=root?.querySelector('video');
                    if(!v) return false;
                    {expr}
                }})()"#
                );
                tab.script(&script).is_ok_and(|s| s == "true")
            };
            let ready =
                "return v.videoWidth>0 && !v.paused && v.duration>20 && v.seekable.length>0";
            for _ in 0..50 {
                pump(450);
                if check(b.tab(), ready) {
                    break;
                }
            }
            assert!(check(b.tab(), ready), "VK did not start a seekable video");
            let w = create(
                VIDEO,
                Some(overlay::proc),
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            let fg = GetForegroundWindow();
            b.enter(w).unwrap();
            let clean = r#"const r=v.getBoundingClientRect();
                return v.matches(':popover-open') && r.left===0 && r.top===0 &&
                    r.width===innerWidth && r.height===innerHeight &&
                    [[4,4],[innerWidth-5,4],[4,innerHeight-5],[innerWidth-5,innerHeight-5]]
                    .every(([x,y])=>root.elementFromPoint(x,y)===v) &&
                    !document.querySelector('video[data-gamecinema-video]');"#;
            for (width, height) in [(608, 342), (320, 180), (672, 378)] {
                SetWindowPos(w, HWND_BOTTOM, 0, 0, width, height, flags);
                b.tab().bounds(w, 0).unwrap();
                pump(700);
                assert!(check(b.tab(), clean), "page visible at {width}x{height}");
                println!("VK {width}x{height}: full video");
            }
            let original = b.media(STATUS).unwrap();
            assert!(original.show_cc && original.position.is_some());
            if !original.paused {
                b.media(PAUSE).unwrap();
            }
            pump(250);
            assert!(b.media(STATUS).unwrap().paused);
            b.seek(0.2).unwrap();
            pump(550);
            assert!((b.media(STATUS).unwrap().position.unwrap() - 0.2).abs() < 0.005);
            let muted = b.media(MUTE).unwrap().muted;
            assert_ne!(muted, original.muted);
            assert_eq!(b.media(MUTE).unwrap().muted, original.muted);
            let adjusted = b
                .media(if original.volume > 10 { DOWN } else { UP })
                .unwrap();
            assert_ne!(adjusted.volume, original.volume);
            if original.can_caption {
                if original.captioned {
                    b.media(CAPTIONS).unwrap();
                    pump(350);
                }
                assert!(!b.media(STATUS).unwrap().captioned);
                b.media(CAPTIONS).unwrap();
                pump(400);
                assert!(b.media(STATUS).unwrap().captioned);
                assert!(check(
                    b.tab(),
                    "v.currentTime=Math.min(325,v.duration/2);return true;"
                ));
                b.media(PAUSE).unwrap();
                let mut visible = false;
                for _ in 0..40 {
                    pump(250);
                    visible = check(
                        b.tab(),
                        r#"const cc=document.querySelector('[data-gamecinema-cc]:popover-open');
                        const text=[...root.querySelectorAll('.caption-line')].map(e=>e.textContent.trim()).filter(Boolean).join("\n");
                        return !!text && text===cc?.textContent && cc.clientHeight>0;"#,
                    );
                    if visible {
                        break;
                    }
                }
                println!("VK captions matched site: {visible}");
                assert!(visible);
                if !original.captioned {
                    b.media(CAPTIONS).unwrap();
                    pump(300);
                }
            } else {
                b.media(PAUSE).unwrap();
            }
            let path = b.tab().script("location.pathname").unwrap();
            let auto = check(
                b.tab(),
                r#"return root.querySelector('[data-testid=autoplay-next-toggle]')?.ariaChecked==='true'"#,
            );
            if auto {
                assert!(check(b.tab(), "v.currentTime=v.duration-3;return true;"));
                for _ in 0..55 {
                    pump(450);
                    if b.tab().script("location.pathname").unwrap() != path && check(b.tab(), ready)
                    {
                        break;
                    }
                }
                assert_ne!(b.tab().script("location.pathname").unwrap(), path);
                assert!(check(b.tab(), ready) && check(b.tab(), clean));
                println!("VK autoplay remained in overlay");
            }
            println!("focus unchanged: {}", fg == GetForegroundWindow());
            b.leave().unwrap();
            pump(400);
            assert!(check(
                b.tab(),
                "return !v.hasAttribute('popover') && !v.hasAttribute('data-gamecinema-video')"
            ));
            b.add("").unwrap();
            pump(400);
            b.switch(0).unwrap();
            assert!(check(b.tab(), "return v.paused"));
            DestroyWindow(w);
            drop(b);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "Online RUTUBE playlist check with separate muted WebView2 profile"]
    fn rutube_playlist() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b = Browser::new(
                std::env::current_dir()
                    .unwrap()
                    .join("target/test-rutube-playlist-b"),
            )
            .unwrap();
            b.policy.set(ads_for_test());
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(b.hwnd, HWND_BOTTOM, 0, 0, 1100, 700, flags);
            pump(400);
            let url = std::env::var("GAMECINEMA_RUTUBE_PLAYLIST").unwrap_or_else(|_| {
                "https://rutube.ru/video/5c536c0ba40de31a8b634192ebf6a84b/?pl_id=898635".into()
            });
            assert!(url.starts_with("https://rutube.ru/"));
            b.tab().navigate(&url).unwrap();
            let fixture = r#"(() => {
                const root=document.createElement('div');
                root.id='gc-fixtures';
                window.gcClicks=[];
                for (const title of ['Камбэк года','Подтвердите возраст','Войти','Оплата подписки','Форма']) {
                    const card=document.createElement('section');
                    card.setAttribute('role','dialog');
                    card.style.cssText='position:fixed;inset:0 auto auto 0;width:360px;background:white';
                    card.innerHTML='<button aria-label="Закрыть" style="position:absolute;top:8px;right:8px;width:32px;height:32px">×</button>'+
                        '<picture style="display:block;width:100%;height:180px;background:#222"></picture>'+
                        '<h2>'+title+'</h2><p>Описание фильма</p><button style="width:92%;height:36px">Смотреть</button>';
                    if(title==='Форма')card.append(document.createElement('input'));
                    card.firstChild.onclick=()=>{window.gcClicks.push(title);card.remove()};
                    card.querySelector('button:last-of-type').onclick=()=>window.gcClicks.push('wrong');
                    root.append(card);
                }
                document.body.append(root);
            })()"#;
            let w = create(
                VIDEO,
                Some(overlay::proc),
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            let mut first = String::new();
            let mut count = 0;
            for _ in 0..250 {
                pump(450);
                let path=b.tab().script(r#"(() => {
                    const v=document.querySelector('video[data-testid=video]');
                    if (v?.videoWidth && !v.paused && v.currentTime>0.5 && v.duration-v.currentTime>4) return location.pathname;
                })()"#).unwrap();
                if !path.starts_with("\"/video/") || path == first {
                    continue;
                }
                if count == 1 {
                    b.enter(w).unwrap();
                    SetWindowPos(w, HWND_BOTTOM, 0, 0, 608, 342, flags);
                    b.tab().bounds(w, 0).unwrap();
                    pump(450);
                }
                b.tab().script(fixture).unwrap();
                pump(500);
                let clicks = b.tab().script("window.gcClicks").unwrap();
                println!(
                    "RUTUBE episode {}, synthetic dialog clicks: {clicks}",
                    count + 1
                );
                assert_eq!(clicks, r#"["Камбэк года"]"#);
                b.tab()
                    .script("document.getElementById('gc-fixtures').remove()")
                    .unwrap();
                count += 1;
                if count == 2 {
                    break;
                }
                first = path;
                b.tab().script("(()=>{const v=document.querySelector('video[data-testid=video]');v.currentTime=v.duration-3;})()").unwrap();
            }
            if b.ratio != 0 {
                b.leave().unwrap();
            }
            DestroyWindow(w);
            assert_eq!(count, 2, "playlist did not advance");
            drop(b);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "Online RUTUBE ads check with separate muted WebView2 profile"]
    fn rutube_ads() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b = Browser::new(
                std::env::current_dir()
                    .unwrap()
                    .join("target/test-rutube-ads"),
            )
            .unwrap();
            b.policy.set(ads_for_test());
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(b.hwnd, HWND_BOTTOM, 0, 0, 1100, 700, flags);
            pump(400);
            let url = std::env::var("GAMECINEMA_RUTUBE_TEST").unwrap_or_else(|_| {
                "https://rutube.ru/video/5c536c0ba40de31a8b634192ebf6a84b/".into()
            });
            assert!(url.starts_with("https://rutube.ru/"));
            b.tab().navigate(&url).unwrap();
            let w = create(
                VIDEO,
                Some(overlay::proc),
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            let mut quiet_samples = 0;
            let mut sent = false;
            let mut restored = false;
            let mut last = String::new();
            for i in 0..200 {
                pump(400);
                if b.ratio == 0 {
                    let ready=b.tab().script(r#"(() => {
                        const ad=document.querySelector('[data-testid=advert] video.raichu-adver-tag');
                        const main=document.querySelector('video[data-testid=video]');
                        if (!main || !ad?.videoWidth || ad.paused) return false;
                        main.muted=false;
                        main.volume=0.4;
                        window.gcSkip=false;
                        document.addEventListener('click',e=>{
                            if(e.target.closest('button[data-testid=advert-skip]') && e.isTrusted)
                                window.gcSkip=ad.duration-ad.currentTime>1;
                        },true);
                        return true;
                    })()"#).unwrap();
                    if ready != "true" {
                        if i > 40 {
                            break;
                        }
                        continue;
                    }
                    assert!(b.supports_ad_skip());
                    b.enter(w).unwrap();
                    SetWindowPos(w, HWND_BOTTOM, 0, 0, 608, 342, flags);
                    b.tab().bounds(w, 0).unwrap();
                }
                let state = b
                    .tab()
                    .script(
                        r#"(() => {
                    const v=document.querySelector('video[data-gamecinema-video]:popover-open');
                    if (!v) return null;
                    const ad=v.closest('[data-testid=advert]');
                    return [!!ad,v.volume,v.muted,v.paused,Math.round(v.duration),window.gcSkip];
                })()"#,
                    )
                    .unwrap();
                if state != last {
                    println!("{i} {state}");
                    last = state.clone();
                }
                if state.starts_with("[true,") {
                    assert!(
                        state.starts_with("[true,0.06,false,"),
                        "incorrect ad level: {state}"
                    );
                    quiet_samples += 1;
                    if b.skip_ad(false) {
                        sent = true;
                    }
                } else if state.starts_with("[false,0.4,false,false,") {
                    pump(450);
                    restored = b
                        .media(STATUS)
                        .is_some_and(|s| !s.ad && s.volume == 40 && !s.muted);
                    break;
                }
            }
            let early = b.tab().script("window.gcSkip").unwrap() == "true";
            if b.ratio != 0 {
                b.leave().unwrap();
            }
            DestroyWindow(w);
            println!(
                "RUTUBE ad samples: {quiet_samples}, skip sent: {sent}, early click: {early}, main audio restored: {restored}"
            );
            assert!(quiet_samples > 0 && restored && (!sent || early));
            drop(b);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "Online RUTUBE captions check with separate muted WebView2 profile"]
    fn rutube_captions() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b = Browser::new(
                std::env::current_dir()
                    .unwrap()
                    .join("target/test-rutube-cc"),
            )
            .unwrap();
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(b.hwnd, HWND_BOTTOM, 0, 0, 1100, 700, flags);
            pump(400);
            let url = std::env::var("GAMECINEMA_RUTUBE_TEST").unwrap_or_else(|_| {
                "https://rutube.ru/video/5c536c0ba40de31a8b634192ebf6a84b/".into()
            });
            assert!(url.starts_with("https://rutube.ru/"));
            b.tab().navigate(&url).unwrap();
            // Wait through pre-roll. The ad and the main video can be siblings.
            let mut ready = false;
            for _ in 0..200 {
                pump(500);
                if b.tab()
                    .script(
                        r#"(() => {
                    const v=document.querySelector("video");
                    return !!v && !v.paused && v.currentTime>1 && v.textTracks[0]?.cues?.length>8;
                })()"#,
                    )
                    .unwrap()
                    == "true"
                {
                    ready = true;
                    break;
                }
            }
            assert!(ready, "RUTUBE did not start a video with captions");
            let w = create(
                VIDEO,
                Some(overlay::proc),
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            b.enter(w).unwrap();
            SetWindowPos(w, HWND_BOTTOM, 0, 0, 608, 342, flags);
            b.tab().bounds(w, 0).unwrap();
            pump(600);
            // A late pre-roll or a player re-layout can hide CC temporarily.
            for _ in 0..120 {
                if b.media(STATUS).is_some_and(|s| s.can_caption) {
                    break;
                }
                pump(500);
            }
            let original = b.media(STATUS).unwrap();
            assert!(original.show_cc && original.can_caption);
            if !original.captioned {
                b.media(CAPTIONS).unwrap();
                pump(400);
            }
            assert!(b.media(STATUS).unwrap().captioned);
            for (width, height, index) in [(608, 342, 6), (320, 180, 8)] {
                SetWindowPos(w, HWND_BOTTOM, 0, 0, width, height, flags);
                b.tab().bounds(w, 0).unwrap();
                b.tab().script(&format!("(()=>{{const v=document.querySelector('video[data-gamecinema-video]');v.currentTime=v.textTracks[0].cues[{index}].startTime+0.1}})()")).unwrap();
                let mut visible = false;
                for _ in 0..40 {
                    pump(150);
                    if b.tab().script(r#"(() => {
                        const cc=document.querySelector('[data-gamecinema-cc]:popover-open');
                        const text=document.querySelector('[data-testid=playerText]')?.textContent.trim();
                        if (!text || cc?.textContent!==text) return false;
                        const r=cc.getBoundingClientRect();
                        return r.height>0 && r.bottom<=innerHeight && r.left>=0 && r.right<=innerWidth;
                    })()"#).unwrap()=="true" { visible=true; break; }
                }
                println!("RUTUBE {width}x{height}, cue {index} matches the site player: {visible}");
                assert!(visible);
            }
            b.media(CAPTIONS).unwrap();
            pump(400);
            assert!(!b.media(STATUS).unwrap().captioned);
            assert_eq!(
                b.tab()
                    .script("!!document.querySelector('[data-gamecinema-cc]')")
                    .unwrap(),
                "false"
            );
            if original.captioned {
                b.media(CAPTIONS).unwrap();
                pump(350);
            }
            b.leave().unwrap();
            DestroyWindow(w);
            drop(b);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "Online YouTube layout check with separate muted WebView2 profile"]
    fn youtube_layout() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b =
                Browser::new(std::env::current_dir().unwrap().join("target/test-youtube")).unwrap();
            b.policy.set(ads_for_test());
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(b.hwnd, HWND_BOTTOM, 0, 0, 1100, 700, flags);
            pump(400);
            let captions = std::env::var_os("GAMECINEMA_TEST_CC").is_some();
            b.tab()
                .navigate(if captions {
                    "https://www.youtube.com/watch?v=arj7oStGLkU"
                } else {
                    "https://www.youtube.com/watch?v=jNQXAC9IVRw"
                })
                .unwrap();
            let mut consecutive = 0;
            for _ in 0..36 {
                pump(500);
                if b.tab().script("!!document.querySelector('#movie_player video.html5-main-video')?.videoWidth").as_deref().is_ok_and(|s|s=="true"){
                    consecutive+=1;
                    if consecutive==6{break;}
                }else{consecutive=0;}
            }
            assert_eq!(
                consecutive, 6,
                "YouTube did not load a stable playable main video"
            );
            let w = create(
                VIDEO,
                Some(overlay::proc),
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WS_POPUP,
                IDC_ARROW,
            );
            b.enter(w).unwrap();
            for (width, height) in [(608, 342), (320, 180), (672, 378)] {
                SetWindowPos(w, HWND_BOTTOM, 0, 0, width, height, flags);
                b.tab().bounds(w, 0).unwrap();
                pump(900);
                let result=b.tab().script(r#"(() => {
                    const v=document.querySelector('#movie_player video[data-gamecinema-video]');
                    if(!v)return false;
                    const r=v.getBoundingClientRect();
                    return [v.matches(':popover-open'),r.left,r.top,r.width===innerWidth,r.height===innerHeight,
                        document.documentElement.clientWidth===innerWidth,
                        [[4,4],[innerWidth-5,5],[innerWidth/2,innerHeight/2],[6,innerHeight-5],[innerWidth-6,innerHeight-6]].every(([x,y])=>document.elementFromPoint(x,y)===v)];
                })()"#).unwrap();
                println!("YouTube {width}x{height}: {result}");
                assert_eq!(result, "[true,0,0,true,true,true,true]");
            }
            if captions {
                for _ in 0..70 {
                    if b.media(STATUS).is_some_and(|s| !s.ad && s.can_caption) {
                        break;
                    }
                    b.skip_ad(false);
                    pump(500);
                }
                let cc_status = r#"(()=>{
                    const cc=document.querySelector('#movie_player button.ytp-subtitles-button');
                    const layer=document.querySelector('[data-gamecinema-cc]');
                    return [cc?.getAttribute('aria-pressed'),layer?.matches(':popover-open'),
                        layer?.textContent.length,layer?.clientWidth,layer?.clientHeight];
                })()"#;
                let original = b.media(STATUS).unwrap();
                println!("CC before {}", b.tab().script(cc_status).unwrap());
                assert!(original.can_caption);
                if original.captioned {
                    b.media(CAPTIONS).unwrap();
                    pump(500);
                    println!("CC reset {}", b.tab().script(cc_status).unwrap());
                }
                b.media(CAPTIONS).unwrap();
                b.seek(0.25);
                let mut visible = false;
                for _ in 0..22 {
                    pump(500);
                    if b.tab().script("!!document.querySelector('[data-gamecinema-cc]:popover-open')?.clientHeight").unwrap()=="true"{
                        visible=true;break;
                    }
                }
                println!("CC enabled {}", b.tab().script(cc_status).unwrap());
                assert!(visible);
                b.media(CAPTIONS).unwrap();
                pump(450);
                println!("CC disabled {}", b.tab().script(cc_status).unwrap());
                assert!(!b.media(STATUS).unwrap().captioned);
                assert_eq!(
                    b.tab()
                        .script("!!document.querySelector('[data-gamecinema-cc]')")
                        .unwrap(),
                    "false"
                );
                if original.captioned {
                    b.media(CAPTIONS).unwrap();
                }
            }
            b.leave().unwrap();
            pump(250);
            assert_eq!(b.tab().script("!document.querySelector('[data-gamecinema-video]') && !!document.querySelector('#movie_player video')").unwrap(),"true");
            drop(b);
            DestroyWindow(w);
            CoUninitialize();
        }
    }

    #[test]
    #[ignore = "Live YouTube ad test, separate muted profile and real overlay"]
    fn youtube_ads() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b = Browser::new(
                std::env::current_dir()
                    .unwrap()
                    .join("target/test-youtube-ad-level"),
            )
            .unwrap();
            b.policy.set(ads_for_test());
            b.tab()
                .web
                .cast::<ICoreWebView2_8>()
                .unwrap()
                .SetIsMuted(true)
                .unwrap();
            SetWindowPos(
                b.hwnd,
                HWND_BOTTOM,
                0,
                0,
                1100,
                700,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            pump(400);
            let url = std::env::var("GAMECINEMA_YT_TEST")
                .unwrap_or_else(|_| "https://www.youtube.com/watch?v=arj7oStGLkU".into());
            assert!(url.starts_with("https://www.youtube.com/watch?v="));
            b.tab().navigate(&url).unwrap();
            let w = create(
                VIDEO,
                Some(overlay::proc),
                overlay::STYLE,
                WS_POPUP,
                IDC_ARROW,
            );
            let mut prefs = Settings {
                origin: Some((28, 112)),
                width: 608,
                alpha: 100,
            };
            let mut previous = String::new();
            let fg = GetForegroundWindow();
            let mut saw_ad = false;
            let mut resumed = false;
            let mut sent_at = None;
            let mut early = false;
            let mut quiet_samples = 0;
            let mut restored = false;
            let mut message = MSG::default();
            for i in 0..160 {
                let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
                while std::time::Instant::now() < until {
                    while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        if message.hwnd == w
                            && message.message == WM_TIMER
                            && message.wParam == AD_TIMER
                        {
                            if b.skip_ad(false) {
                                sent_at = Some(std::time::Instant::now());
                                println!("WebView2 skip at tick {i}");
                            }
                        } else {
                            TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let status=b.tab().script(r#"(() => {
                    const p=document.querySelector('#movie_player');
                    if(!p)return [];
                    const v=p.querySelector("video[data-gamecinema-video]")||p.querySelector("video");
                    const ad=p.matches('.ad-showing,.ad-interrupting');
                    const buttons=[...p.querySelectorAll('button[class*="skip"],[role=button][class*="skip"]')].map(e=>{
                      const r=e.getBoundingClientRect();
                      return [e.className.slice(0,100),e.disabled,!!e.closest('[aria-hidden=true]'),e.checkVisibility({checkOpacity:true,checkVisibilityCSS:true}),getComputedStyle(e).pointerEvents,...[r.x,r.y,r.width,r.height].map(Math.round)];
                    });
                    return [ad,!!v?.videoWidth,!!v?.paused,v?.matches(':popover-open'),document.visibilityState,buttons,window.gcChecks,Math.floor(v?.duration),Math.floor(v?.currentTime/5)*5];
                })()"#).unwrap_or_default();
                if status != previous {
                    println!("{i}: {status}");
                    previous = status.clone();
                }
                let ad = status.starts_with("[true,");
                if ad {
                    saw_ad = true;
                }
                if !ad && i > 46 && !saw_ad {
                    break;
                }
                if ad && b.ratio == 0 && status.starts_with("[true,true,") {
                    // This isolated WebView stays muted independently of the HTML player.
                    b.tab().script("(()=>{const v=document.querySelector('#movie_player video.html5-main-video');v.volume=0.37;v.muted=false})()").unwrap();
                    b.tab()
                        .script(
                            r#"window.gcChecks=0;document.addEventListener('click',e=>{
                        if(e.target.closest('[data-gamecinema-skip]')){
                          window.gcChecks++;
                          const v=document.querySelector('video[data-gamecinema-video]');
                          window.gcEarly=!!v && v.duration-v.currentTime>3;
                        }
                    },true)"#,
                        )
                        .unwrap();
                    b.enter(w).unwrap();
                    assert!(b.draw(w, &mut prefs, None));
                    SetTimer(w, AD_TIMER, 500, None);
                }
                if ad && b.ratio != 0 {
                    let state=b.tab().script("(()=>{const v=document.querySelector('video[data-gamecinema-video]');return !!v && ((!v.muted && Math.abs(v.volume-0.0555)<0.0001) || !v.closest('.ad-showing,.ad-interrupting'))})()").unwrap();
                    assert_eq!(state, "true", "ad volume is not 15% of the original");
                    quiet_samples += 1;
                }
                if saw_ad && status.starts_with("[false,true,false,true,") {
                    early = b.tab().script("window.gcEarly").unwrap() == "true";
                    resumed = sent_at.is_some_and(|t| t.elapsed().as_secs() < 3);
                    pump(450);
                    let audio=b.tab().script("(()=>{const v=document.querySelector('video[data-gamecinema-video]');return [v.muted,v.volume]})()").unwrap();
                    println!(
                        "Ad at 15% in {quiet_samples} samples. Content [muted,volume]: {audio}"
                    );
                    restored = audio == "[false,0.37]";
                    break;
                }
            }
            KillTimer(w, AD_TIMER);
            let kept_focus = fg == GetForegroundWindow();
            ShowWindow(w, SW_HIDE);
            if b.ratio != 0 {
                b.leave().unwrap();
            }
            drop(b);
            DestroyWindow(w);
            CoUninitialize();
            println!(
                "ad observed: {saw_ad}, clicked before end: {early}, playback resumed: {resumed}, focus unchanged: {kept_focus}"
            );
            assert!(
                saw_ad && (sent_at.is_none() || (early && resumed)),
                "no verified ad transition"
            );
            assert!(quiet_samples > 0 && restored, "audio did not return");
        }
    }

    #[test]
    #[ignore = "WebView2 runtime and desktop required"]
    fn webview_playback() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let mut b =
                Browser::new(std::env::current_dir().unwrap().join("target/test-profile")).unwrap();
            SetWindowPos(
                b.hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let w = create(
                VIDEO,
                Some(overlay::proc),
                overlay::STYLE,
                WS_POPUP,
                IDC_ARROW,
            );
            pump(600);
            assert_eq!(b.tab().get(true), "Новая вкладка");
            b.add("").unwrap();
            assert_eq!(b.tabs.len(), 2);
            b.command(CLOSE_TAB, 0).unwrap();
            assert_eq!(b.tabs.len(), 1);
            let html = r#"<title>Local test</title><body style="background:magenta;height:1800px">
            <header style="position:fixed;inset:0;z-index:9999;background:orange">Site controls</header>
            <div id="movie_player"><div id="container"><video id="v" class="html5-main-video" autoplay muted controls></video></div>
            <div class="ytp-caption-window-container">Captions</div></div><script>
            window.addEventListener('resize',()=>{
                v.style.width='210px';v.style.height='118px';v.style.left='48px';v.style.top='12px';
            });
            const c=document.createElement('canvas');c.width=320;c.height=180;
            const g=c.getContext('2d');window.color='rgb(30,185,69)';
            setInterval(()=>{g.fillStyle=window.color;g.fillRect(0,0,320,180)},60);
            v.srcObject=c.captureStream(15);v.play();</script>"#;
            b.tab().local(html).unwrap();
            pump(750);
            println!(
                "video {}",
                b.tab()
                    .script("[v.videoWidth,v.videoHeight,v.paused]")
                    .unwrap()
            );
            let mut prefs = Settings {
                origin: Some((94, 92)),
                width: 320,
                alpha: 100,
            };
            let p = POINT { x: 250, y: 180 };
            let before = WindowFromPoint(p);
            let fg = GetForegroundWindow();
            b.enter(w).unwrap();
            assert!(b.draw(w, &mut prefs, None));
            pump(600);
            println!("player {}",b.tab().script("[v.matches(':popover-open'),v.clientWidth,v.clientHeight,v.paused,document.visibilityState]").unwrap());
            let clean_frame = r#"(() => {
                const r=v.getBoundingClientRect();
                return v.matches(':popover-open') && r.x===0 && r.y===0 &&
                  r.width===innerWidth && r.height===innerHeight &&
                  document.documentElement.clientWidth===innerWidth &&
                  document.elementFromPoint(3,3)===v;
            })()"#;
            assert_eq!(b.tab().script(clean_frame).unwrap(), "true");
            b.tab()
                .script(
                    "v.hidePopover();v.style.cssText='width:120px;height:80px;left:72px;top:15px'",
                )
                .unwrap();
            pump(130);
            assert_eq!(b.tab().script(clean_frame).unwrap(), "true");
            let pixel = || {
                let dc = GetDC(null_mut());
                let color = GetPixel(dc, p.x, p.y);
                ReleaseDC(null_mut(), dc);
                color
            };
            let green = pixel();
            println!("green {green:06x}");
            b.tab().script("window.color='rgb(226,40,44)'").unwrap();
            pump(400);
            let red = pixel();
            println!("red {red:06x}");
            assert_eq!(fg, GetForegroundWindow());
            assert_eq!(before, WindowFromPoint(p));
            assert!(b.media(STATUS).unwrap().position.is_none());
            assert!(b.seek(0.5).is_none());
            assert!(b.media(PAUSE).is_some());
            assert_eq!(b.tab().script("v.paused").unwrap(), "true");
            assert!(b.media(DOWN).is_some());
            assert_eq!(b.tab().script("v.volume").unwrap(), "0.9");
            assert!(b.media(PAUSE).is_some());
            assert!(b.media(MUTE).is_some());
            assert_eq!(b.tab().script("v.muted").unwrap(), "true");
            b.tab().script("v.volume=0.1").unwrap();
            assert_eq!(b.media(DOWN).unwrap().volume, 0);
            let restored = b.media(MUTE).unwrap();
            assert_eq!(restored.volume, 10);
            assert!(!restored.muted);
            ShowWindow(w, SW_HIDE);
            b.leave().unwrap();
            assert_eq!(
                b.tab().script("v.hasAttribute('popover')").unwrap(),
                "false"
            );
            pump(120);
            assert_eq!(b.tab().script("v.clientWidth===210 && v.controls && !v.hasAttribute('data-gamecinema-video') && document.adoptedStyleSheets.length===0").unwrap(),"true");
            // A 25-second solid-colour silent MP4 also exercises the native controls,
            // including seek operations which the live canvas above doesn't support.
            let vod = format!(
                r#"<div id="movie_player" class="ad-showing">
                <video class="html5-main-video" muted preload=auto id="clip" src="data:video/mp4;base64,{}"></video>
                <button id="skip" disabled class="ytp-skip-ad-button">Skip</button>
                <button class="ytp-subtitles-button" id="cc" aria-pressed="false">CC</button>
                <div class="ytp-caption-window-container" style="position:fixed;top:0"><div class="ytp-caption-window-top">
                  <span class="caption-visual-line">Settings</span><svg></svg></div>
                  <span class="caption-visual-line" id="words">Первая реплика</span></div>
                </div><script>
                window.clicks=0;
                cc.onclick=()=>cc.setAttribute('aria-pressed',String(cc.getAttribute('aria-pressed')!=='true'));
                skip.onclick=e=>{{if(!e.isTrusted)return;window.clicks++;if(window.ignoreSkip)return;movie_player.classList.remove("ad-showing");skip.hidden=true;}};
                </script>"#,
                include_str!("test-vod.txt").trim()
            );
            b.tab().local(&vod).unwrap();
            pump(600);
            let panel = create(
                PANEL,
                Some(ui::proc),
                0,
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                IDC_ARROW,
            );
            ui::setup(panel);
            let mut app = App {
                panel,
                window: w,
                picker: null_mut(),
                browser: Some(b),
                video: None,
                prefs,
                picking: false,
                locked: false,
            };
            app.browser_action(GAME, 0);
            assert!(app.game());
            // Simulate the YouTube origin only inside this local fixture.
            let browser = app.browser.as_ref().unwrap();
            assert!(!browser.media(STATUS).unwrap().ad);
            let default_player = format!(
                "((location)=>{})({{protocol:'https:',hostname:'www.youtube.com'}})",
                player_script(Policy::default())
            );
            let test_player = format!(
                "((location)=>{})({{protocol:'https:',hostname:'www.youtube.com'}})",
                player_script(ads_for_test())
            );
            browser.policy.set(Policy::default());
            browser.tab().script(&default_player).unwrap();
            browser
                .tab()
                .script("skip.disabled=false;clip.volume=0.4")
                .unwrap();
            assert!(browser.media(STATUS).unwrap().ad);
            assert!(!browser.skip_ad(false));
            pump(550);
            assert_eq!(
                browser.tab().script("[clicks,clip.volume]").unwrap(),
                "[0,0.4]"
            );
            assert!(browser.skip_ad(true));
            pump(130);
            assert_eq!(browser.tab().script("clicks").unwrap(), "1");
            browser.tab().script("clicks=0;skip.hidden=false;skip.disabled=true;movie_player.classList.add('ad-showing')").unwrap();
            for (percent, expected) in [(0, "0"), (50, "0.2"), (100, "0.4")] {
                let p = Policy {
                    attenuate: true,
                    ad_percent: percent,
                    ..Policy::default()
                };
                let script = format!(
                    "((location)=>{})({{protocol:'https:',hostname:'www.youtube.com'}})",
                    player_script(p)
                );
                browser.tab().script(&script).unwrap();
                assert!(browser.media(STATUS).unwrap().ad);
                assert_eq!(browser.tab().script("clip.volume").unwrap(), expected);
                browser.tab().script(RESTORE).unwrap();
                assert_eq!(browser.tab().script("clip.volume").unwrap(), "0.4");
            }
            browser.tab().script("clip.volume=1").unwrap();
            browser.policy.set(ads_for_test());
            browser.tab().script(&test_player).unwrap();
            let ad = browser.media(STATUS).unwrap();
            assert!(ad.ad && !ad.can_skip && ad.position.is_none());
            assert!(ad.muted && ad.show_cc && !ad.can_caption);
            assert!(browser.seek(0.5).is_none());
            let tab = browser.tab();
            let fg_before_skip = GetForegroundWindow();
            let tick = |ms| {
                pump(ms);
                let clicked = browser.skip_ad(false);
                pump(25);
                clicked
            };
            assert!(!quick::visible());
            tab.script("skip.disabled=false;skip.style.opacity='0'")
                .unwrap();
            tick(110);
            assert_eq!(tab.script("clicks").unwrap(), "0");
            tab.script("skip.style.opacity='';clip.dispatchEvent(new Event('timeupdate'))")
                .unwrap();
            tick(200);
            assert_eq!(tab.script("clicks").unwrap(), "1");
            assert!(!browser.media(STATUS).unwrap().ad);
            pump(170);
            assert_eq!(tab.script("[clip.muted,clip.volume]").unwrap(), "[true,1]");
            tab.script("clip.muted=false;clip.volume=0.4").unwrap();
            assert!(!quick::visible());
            assert_eq!(fg_before_skip, GetForegroundWindow());
            // A pod can keep both the player and the button between ads.
            tab.script(
                "window.ignoreSkip=true;movie_player.classList.add('ad-showing');skip.hidden=false",
            )
            .unwrap();
            tick(110);
            assert_eq!(tab.script("clicks").unwrap(), "2");
            assert_eq!(
                tab.script("[clip.muted,clip.volume]").unwrap(),
                "[false,0.06]"
            );
            tab.script("clip.volume=1;clip.dispatchEvent(new Event('volumechange'))")
                .unwrap();
            assert_eq!(tab.script("clip.volume").unwrap(), "0.06");
            tab.script("window.ignoreSkip=false;clip.dispatchEvent(new Event('loadedmetadata'))")
                .unwrap();
            tick(180);
            assert_eq!(
                tab.script("clicks").unwrap(),
                "3",
                "same skip control reused by second ad"
            );
            assert!(!browser.media(STATUS).unwrap().ad);
            pump(160);
            assert_eq!(
                tab.script("[clip.muted,clip.volume]").unwrap(),
                "[false,0.4]"
            );
            tab.script("clip.volume=1").unwrap();
            // Same media and button again, this time only the ad counter changes.
            tab.script(
                r#"
                window.badge=document.createElement('span');
                badge.className='ytp-ad-position-text';
                badge.textContent='Реклама 1 из 2';
                movie_player.append(badge);
                window.ignoreSkip=true;
                movie_player.classList.add('ad-showing');
                skip.hidden=false;
            "#,
            )
            .unwrap();
            tick(130);
            assert_eq!(tab.script("clicks").unwrap(), "4");
            tab.script("window.ignoreSkip=false;badge.firstChild.data='Реклама 2 из 2'")
                .unwrap();
            tick(200);
            assert_eq!(
                tab.script("clicks").unwrap(),
                "5",
                "counter changed with no media event"
            );
            assert!(!browser.media(STATUS).unwrap().ad);
            // Same stream and no counter. The clock moves back at the boundary.
            tab.script("badge.remove();clip.currentTime=6;window.ignoreSkip=true;movie_player.classList.add('ad-showing');skip.hidden=false").unwrap();
            tick(160);
            assert_eq!(tab.script("clicks").unwrap(), "6");
            tab.script("window.ignoreSkip=false;clip.currentTime=0;clip.dispatchEvent(new Event('timeupdate'))").unwrap();
            tick(180);
            assert_eq!(tab.script("clicks").unwrap(), "7", "ad timeline restarted");
            // A stale control may survive after the next, working one is inserted.
            tab.script(
                r#"
                window.stale=skip.cloneNode(true);
                stale.id='old-skip';
                window.oldClicks=0;
                stale.onclick=()=>window.oldClicks++;
                movie_player.append(stale);
                movie_player.classList.add('ad-showing');
                skip.hidden=stale.hidden=false;
            "#,
            )
            .unwrap();
            tick(80);
            tick(750);
            assert_eq!(tab.script("[oldClicks,clicks]").unwrap(), "[1,8]");
            assert!(!browser.media(STATUS).unwrap().ad);
            tab.script("stale.remove()").unwrap();
            // A separate ad break starts later. Hidden and disabled controls cannot be used.
            tab.script(
                "movie_player.classList.add('ad-showing');skip.disabled=true;skip.hidden=false",
            )
            .unwrap();
            tick(100);
            assert_eq!(tab.script("clicks").unwrap(), "8");
            tab.script("skip.disabled=false").unwrap();
            tick(160);
            assert_eq!(tab.script("clicks").unwrap(), "9");
            // A site can ignore a synthetic click. Do not retry every frame.
            tab.script(
                "window.ignoreSkip=true;movie_player.classList.add('ad-showing');skip.hidden=false",
            )
            .unwrap();
            tick(140);
            tab.script("clip.dispatchEvent(new Event('timeupdate'));skip.classList.add('test')")
                .unwrap();
            tick(120);
            assert_eq!(tab.script("clicks").unwrap(), "10");
            tick(650);
            tick(1500);
            tick(100);
            assert_eq!(
                tab.script("clicks").unwrap(),
                "12",
                "only two retries allowed"
            );
            assert_ne!(IsWindowVisible(w), 0);
            assert_ne!(IsIconic(panel), 0);
            let before_popup = GetForegroundWindow();
            assert!(drag::handle(WM_RBUTTONDOWN, p));
            assert!(!drag::handle(
                WM_MOUSEMOVE,
                POINT {
                    x: p.x + 2,
                    y: p.y - 1
                }
            ));
            assert!(drag::handle(WM_RBUTTONUP, p));
            app.quick_actions();
            assert!(quick::visible());
            assert!(drag::take().is_none());
            assert_eq!(before_popup, GetForegroundWindow());
            let browser = app.browser.as_ref().unwrap();
            let tab = browser.tab();
            let ready = browser.media(STATUS).unwrap();
            assert!(ready.ad && ready.can_skip);
            quick::sync(Some(ready));
            // The button ceased to be available between status and release.
            tab.script("skip.hidden=true").unwrap();
            quick::simulate_click(&mut app, SKIP_AD);
            let browser = app.browser.as_ref().unwrap();
            assert_eq!(browser.tab().script("clicks").unwrap(), "12");
            browser
                .tab()
                .script(
                    r#"
                skip.hidden=false;
                window.fresh=skip.cloneNode(false);
                fresh.id='fresh-skip';
                fresh.innerHTML='<span class="ytp-skip-ad-button__text">Skip</span>';
                fresh.firstChild.onclick=e=>{if(!e.isTrusted)return;
                    clicks++;
                    movie_player.classList.remove('ad-showing');
                    fresh.remove();
                    skip.hidden=true;
                };
                skip.before(fresh);
            "#,
                )
                .unwrap();
            pump(100);
            quick::sync(browser.media(STATUS));
            quick::simulate_click(&mut app, SKIP_AD);
            let browser = app.browser.as_ref().unwrap();
            assert_eq!(browser.tab().script("clicks").unwrap(), "13");
            let resumed = browser.media(STATUS).unwrap();
            assert!(!resumed.ad && !resumed.can_skip && resumed.position.is_some());
            assert!(resumed.can_caption && !resumed.captioned);
            quick::sync(Some(resumed));
            quick::simulate_click(&mut app, CAPTIONS);
            let tab = app.browser.as_ref().unwrap().tab();
            assert_eq!(tab.script("document.querySelector('[data-gamecinema-cc]:popover-open')?.textContent==='Первая реплика'").unwrap(),"true");
            tab.script("words.textContent='Другая строка'").unwrap();
            assert_eq!(tab.script("document.querySelector('[data-gamecinema-cc]:popover-open')?.textContent==='Другая строка'").unwrap(),"true");
            quick::simulate_click(&mut app, CAPTIONS);
            assert_eq!(
                app.browser
                    .as_ref()
                    .unwrap()
                    .tab()
                    .script("!!document.querySelector('[data-gamecinema-cc]')")
                    .unwrap(),
                "false"
            );
            pump(150);
            assert_eq!(before_popup, GetForegroundWindow());
            assert!(!quick::wheel(POINT { x: -10000, y: 1 }, 120));
            assert!(!quick::wheel(p, -60));
            let strip = quick::panel_point();
            assert!(quick::wheel(strip, -60));
            assert!(quick::wheel(strip, -60));
            app.quick_actions();
            assert_eq!(
                app.browser
                    .as_ref()
                    .unwrap()
                    .tab()
                    .script("clip.volume")
                    .unwrap(),
                "0.9"
            );
            for muted in ["true", "false"] {
                quick::simulate_click(&mut app, MUTE);
                assert_eq!(
                    app.browser
                        .as_ref()
                        .unwrap()
                        .tab()
                        .script("clip.muted")
                        .unwrap(),
                    muted
                );
                assert_eq!(
                    app.browser
                        .as_ref()
                        .unwrap()
                        .tab()
                        .script("clip.volume")
                        .unwrap(),
                    "0.9"
                );
            }
            quick::simulate_click(&mut app, PAUSE);
            pump(60);
            assert_eq!(
                app.browser
                    .as_ref()
                    .unwrap()
                    .tab()
                    .script("clip.paused")
                    .unwrap(),
                "false"
            );
            quick::simulate_click(&mut app, PAUSE);
            app.browser
                .as_ref()
                .unwrap()
                .tab()
                .script("clip.currentTime=0")
                .unwrap();
            quick::simulate_click(&mut app, FORWARD);
            pump(150);
            assert_eq!(
                app.browser
                    .as_ref()
                    .unwrap()
                    .tab()
                    .script("clip.currentTime")
                    .unwrap(),
                "10"
            );
            quick::simulate_click(&mut app, REWIND);
            pump(150);
            assert_eq!(
                app.browser
                    .as_ref()
                    .unwrap()
                    .tab()
                    .script("clip.currentTime")
                    .unwrap(),
                "0"
            );
            quick::simulate_click(&mut app, ALPHA);
            assert_eq!(app.prefs.alpha, 85);
            quick::simulate_click(&mut app, LARGE);
            assert_eq!(app.prefs.width, 384);
            assert_eq!(GetForegroundWindow(), before_popup);
            quick::simulate_leave();
            assert_eq!(GetForegroundWindow(), before_popup);
            let controller = app.browser.as_ref().unwrap().tab().controller.clone();
            let mut visible = windows::core::BOOL::default();
            app.action(TOGGLE);
            assert_eq!(IsWindowVisible(w), 0);
            controller.IsVisible(&mut visible).unwrap();
            assert!(!visible.as_bool());
            app.action(TOGGLE);
            assert_ne!(IsWindowVisible(w), 0);
            controller.IsVisible(&mut visible).unwrap();
            assert!(visible.as_bool());
            drop(controller);
            assert_eq!(GetForegroundWindow(), before_popup);
            assert!(drag::handle(WM_RBUTTONDOWN, p));
            assert!(drag::handle(WM_RBUTTONUP, p));
            app.quick_actions();
            let mut last_position = 0.;
            for dragging in [false, true] {
                let fraction = quick::simulate_seek(&mut app, dragging);
                let tab = app.browser.as_ref().unwrap().tab();
                let duration = tab.script("clip.duration").unwrap().parse::<f64>().unwrap();
                last_position = tab
                    .script("clip.currentTime")
                    .unwrap()
                    .parse::<f64>()
                    .unwrap();
                assert!((last_position - duration * fraction).abs() < 0.01);
                assert_eq!(tab.script("clip.paused").unwrap(), "true");
                println!("Seek to {last_position:.3} / {duration:.3}, dragging={dragging}");
            }
            // RUTUBE keeps a hidden TextTrack and changes its button on toggle.
            let browser = app.browser.as_ref().unwrap();
            let tab = browser.tab();
            tab.script(
                r#"
                movie_player.dataset.testid='layout-loader';
                cc.dataset.testid='onSubtitleButton';
                cc.onclick=()=>cc.dataset.testid=cc.dataset.testid==='onSubtitleButton'
                    ? 'offSubtitleButton' : 'onSubtitleButton';
            "#,
            )
            .unwrap();
            tab.script(&test_player.replace("www.youtube.com", "rutube.ru"))
                .unwrap();
            let missing = browser.media(STATUS).unwrap();
            assert!(missing.show_cc && !missing.can_caption && !missing.ad);
            tab.script(
                r#"
                window.ruCC=clip.addTextTrack("captions","Русский","ru");
                ruCC.mode="hidden";
                ruCC.addCue(new VTTCue(0,clip.duration,"<b>Реплика</b>"));
            "#,
            )
            .unwrap();
            pump(80);
            let available = browser.media(STATUS).unwrap();
            assert!(available.can_caption && !available.captioned);
            quick::sync(Some(available));
            quick::simulate_click(&mut app, CAPTIONS);
            let browser = app.browser.as_ref().unwrap();
            assert!(browser.media(STATUS).unwrap().captioned);
            let tab = browser.tab();
            assert_eq!(tab.script("document.querySelector('[data-gamecinema-cc]:popover-open')?.textContent==='Реплика'").unwrap(),"true");
            tab.script("ruCC.removeCue(ruCC.cues[0])").unwrap();
            pump(100);
            assert!(browser.media(STATUS).unwrap().captioned);
            assert_eq!(
                tab.script("!!document.querySelector('[data-gamecinema-cc]')")
                    .unwrap(),
                "false"
            );
            tab.script("ruCC.addCue(new VTTCue(0,clip.duration,'Новый текст'))")
                .unwrap();
            pump(100);
            assert_eq!(tab.script("document.querySelector('[data-gamecinema-cc]:popover-open')?.textContent==='Новый текст'").unwrap(),"true");
            quick::simulate_click(&mut app, CAPTIONS);
            let browser = app.browser.as_ref().unwrap();
            assert!(!browser.media(STATUS).unwrap().captioned);
            assert_eq!(
                browser
                    .tab()
                    .script("!!document.querySelector('[data-gamecinema-cc]')")
                    .unwrap(),
                "false"
            );
            // Two RUTUBE spots, same player and button. An offer to remove ads
            // and the ad destination must never count as a skip action.
            let tab = browser.tab();
            tab.script(r#"
                clip.dataset.testid='video';
                clip.muted=false;clip.volume=0.4;
                window.ruClicks=0;window.wrongClicks=0;
                movie_player.insertAdjacentHTML('beforeend',`
                  <div data-testid="advert" id="ruPod" style="position:fixed;inset:0">
                    <video id="spot" class="raichu-adver-tag" preload="auto" style="width:60px;height:40px"></video>
                    <div id="slot" data-testid="advert-current-time">1 из 2 - 00:10</div>
                    <button data-testid="advert-cta" onclick="wrongClicks++">Перейти</button>
                    <button data-testid="disableAdsButton" onclick="wrongClicks++">Отключить рекламу</button>
                    <button disabled id="ruSkip" data-testid="advert-skip" aria-label="Пропустить рекламу">Пропустить</button>
                  </div>`);
                ruSkip.onclick=e=>{if(e.isTrusted){ruClicks++;ruSkip.disabled=true;}};
                spot.src=clip.src;
            "#).unwrap();
            pump(400);
            tab.script("spot.dispatchEvent(new Event('playing'))")
                .unwrap();
            pump(80);
            let block = browser.media(STATUS).unwrap();
            assert!(block.ad && !block.can_skip && block.volume == 40 && !block.can_caption);
            assert!(!browser.skip_ad(true));
            assert_eq!(tab.script("spot.volume").unwrap(), "0.06");
            tab.script("ruSkip.disabled=false").unwrap();
            assert!(browser.skip_ad(false));
            assert_eq!(tab.script("ruClicks").unwrap(), "1");
            tab.script("slot.textContent='2 из 2 - 00:12';spot.volume=1;ruSkip.disabled=false")
                .unwrap();
            pump(100);
            assert_eq!(tab.script("spot.volume").unwrap(), "0.06");
            assert!(browser.skip_ad(false));
            assert_eq!(tab.script("[ruClicks,wrongClicks]").unwrap(), "[2,0]");
            assert_eq!(browser.media(UP).unwrap().volume, 50);
            assert_eq!(tab.script("spot.volume").unwrap(), "0.075");
            assert!(browser.media(MUTE).unwrap().muted);
            assert_eq!(tab.script("spot.muted").unwrap(), "true");
            tab.script("ruPod.remove();clip.dispatchEvent(new Event('playing'))")
                .unwrap();
            pump(220);
            let main = browser.media(STATUS).unwrap();
            assert!(!main.ad && main.muted && main.volume == 50 && main.can_caption);
            assert_eq!(GetForegroundWindow(), before_popup);
            // The normal document has a playable preview. Only the changing VK
            // shadow tree should receive projection styles and media commands.
            tab.script(
                r#"
                window.makePlayer=()=>{
                    const player=document.createElement("vk-video-player");
                    const container=document.createElement("div");
                    player.append(container);
                    const root=container.attachShadow({mode:"open"});
                    const v=document.createElement("video");
                    v.muted=true;
                    v.src=clip.src;
                    root.append(v);
                    return {player,root,v};
                };
                window.firstVK=makePlayer();
                window.nextVK=makePlayer();
                document.body.prepend(firstVK.player);
            "#,
            )
            .unwrap();
            pump(400);
            tab.script(&test_player.replace("www.youtube.com", "vkvideo.ru"))
                .unwrap();
            pump(120);
            assert_eq!(
                tab.script("firstVK.v.matches(':popover-open') && !clip.hasAttribute('popover')")
                    .unwrap(),
                "true"
            );
            // VK keeps an idle ad video and puts its controls in the shadow tree.
            tab.script(r#"
                firstVK.v.className='player-media';
                firstVK.v.muted=false; firstVK.v.volume=0.4;
                window.vkClicks=0; window.badClicks=0;
                window.slotVK=document.createElement('div');
                slotVK.className='ads-container hidden';
                slotVK.style.cssText='position:fixed;inset:0';
                slotVK.innerHTML=`<div data-testid="ad-container">
                    <video preload="auto" style="width:60px;height:40px"></video>
                    <div data-testid="ad-counter">1 из 2</div>
                    <button class="rb-adman-cta-btn">Перейти</button>
                    <button disabled data-testid="ad-skip-button" id="skipVK" aria-label="Пропустить рекламу">Пропустить</button>
                    <div data-testid="ad-skip-button" id="wideVK">Пропустить рекламу через 3 с</div>
                    <button>Пропустить заставку</button>
                    <button data-testid="ad-skip-button" aria-disabled="true">Пропустить рекламу</button>
                    <button data-testid="ad-skip-button" class="rb-adman-cta-btn">Пропустить рекламу</button>
                    <a href='#offer'><button data-testid="ad-skip-button">Пропустить рекламу</button></a>
                </div>`;
                firstVK.root.append(slotVK);
                window.vkAd=slotVK.querySelector('video');
                window.skipVK=slotVK.querySelector('#skipVK');
                window.wideVK=slotVK.querySelector('#wideVK');
                slotVK.addEventListener('click',e=>{
                    e.preventDefault();
                    if(e.isTrusted && (skipVK.contains(e.target)||wideVK.contains(e.target))){vkClicks++;skipVK.disabled=true;}
                    else badClicks++;
                });
                vkAd.src=clip.src;
            "#).unwrap();
            pump(400);
            assert!(!browser.media(STATUS).unwrap().ad);
            assert!(!browser.skip_ad(false));
            tab.script(
                "slotVK.classList.remove('hidden');vkAd.dispatchEvent(new Event('playing'))",
            )
            .unwrap();
            pump(90);
            let vk_ad = browser.media(STATUS).unwrap();
            assert!(vk_ad.ad && !vk_ad.can_skip && vk_ad.volume == 40 && vk_ad.position.is_none());
            assert!(browser.seek(0.25).is_none());
            assert_eq!(
                tab.script("[vkAd.volume,firstVK.v.volume]").unwrap(),
                "[0.06,0.4]"
            );
            assert!(!browser.skip_ad(true));
            tab.script("skipVK.disabled=false").unwrap();
            assert!(browser.media(STATUS).unwrap().can_skip);
            assert!(browser.skip_ad(false));
            assert_eq!(tab.script("[vkClicks,badClicks]").unwrap(), "[1,0]");
            tab.script("slotVK.querySelector('[data-testid=ad-counter]').textContent='2 из 2';vkAd.volume=1;wideVK.classList.add('skippable')").unwrap();
            pump(120);
            assert_eq!(tab.script("vkAd.volume").unwrap(), "0.06");
            assert!(!browser.skip_ad(true));
            tab.script("wideVK.innerHTML='<div class=skip>Пропустить рекламу</div>'")
                .unwrap();
            assert!(browser.skip_ad(false));
            assert_eq!(tab.script("[vkClicks,badClicks]").unwrap(), "[2,0]");
            assert_eq!(browser.media(UP).unwrap().volume, 50);
            assert_eq!(tab.script("vkAd.volume").unwrap(), "0.075");
            assert!(browser.media(MUTE).unwrap().muted);
            tab.script(
                "slotVK.classList.add('hidden');firstVK.v.dispatchEvent(new Event('playing'))",
            )
            .unwrap();
            pump(230);
            let resumed = browser.media(STATUS).unwrap();
            assert!(
                !resumed.ad && resumed.volume == 50 && resumed.muted && resumed.position.is_some()
            );
            assert_eq!(
                tab.script("[firstVK.v.volume,firstVK.v.muted,vkAd.volume]")
                    .unwrap(),
                "[0.5,true,1]"
            );
            assert_eq!(GetForegroundWindow(), before_popup);
            tab.script("firstVK.player.replaceWith(nextVK.player);nextVK.v.play().catch(()=>{})")
                .unwrap();
            pump(500);
            assert_eq!(tab.script("nextVK.v.matches(':popover-open') && nextVK.v.clientWidth===innerWidth && !firstVK.root.adoptedStyleSheets.length && !clip.hasAttribute('popover')").unwrap(),"true");
            assert!(browser.media(PAUSE).unwrap().paused);
            assert_eq!(tab.script("nextVK.v.paused").unwrap(), "true");
            assert_eq!(GetForegroundWindow(), before_popup);
            // The panel auto-hides while we wait for the test players.
            if !quick::visible() {
                assert!(drag::handle(WM_RBUTTONDOWN, p));
                assert!(drag::handle(WM_RBUTTONUP, p));
                app.quick_actions();
            }
            quick::simulate_click(&mut app, STOP);
            assert!(!app.game());
            assert!(!quick::visible());
            let tab = app.browser.as_ref().unwrap().tab();
            assert_eq!(tab.script("clip.hasAttribute('popover')").unwrap(), "false");
            assert_eq!(
                tab.script(
                    "!nextVK.v.hasAttribute('popover') && !nextVK.root.adoptedStyleSheets.length"
                )
                .unwrap(),
                "true"
            );
            tab.script("nextVK.player.remove()").unwrap();
            let count = tab.script("clicks").unwrap();
            tab.script("movie_player.classList.add('ad-showing');skip.hidden=false")
                .unwrap();
            pump(100);
            assert_eq!(tab.script("clicks").unwrap(), count);
            assert_eq!(
                tab.script("clip.currentTime")
                    .unwrap()
                    .parse::<f64>()
                    .unwrap(),
                last_position
            );
            assert_eq!(IsWindowVisible(w), 0);
            assert_eq!(IsWindowVisible(panel), 0);
            // A full document replacement must leave the overlay even if the
            // original site is still fetching resources when projection starts.
            app.browser_action(GAME, 0);
            assert!(app.game());
            let b = app.browser.as_ref().unwrap();
            let owner = b.hwnd;
            b.tab().local("<title>Replacement page</title>").unwrap();
            let mut msg = MSG::default();
            for _ in 0..100 {
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.hwnd == owner && msg.message == bar::EVENT {
                        app.browser_action(msg.wParam, msg.lParam);
                    } else {
                        DispatchMessageW(&msg);
                    }
                }
                if !app.game() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(!app.game());
            assert_eq!(IsWindowVisible(w), 0);
            quick::shutdown();
            drop(app);
            DestroyWindow(panel);
            DestroyWindow(w);
            CoUninitialize();
            assert!((green >> 8) & 255 > 145 && green & 255 < 80);
            assert!((red & 255) > 165 && (red >> 8) & 255 < 90);
        }
    }
    #[test]
    #[ignore = "Local WebView2 profile tests with synthetic cookies, no account"]
    fn privacy_profiles() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let folder = std::env::current_dir().unwrap().join("target/test-privacy");
            let www = folder.join("fixture");
            std::fs::create_dir_all(&www).unwrap();
            std::fs::write(www.join("index.html"), "<title>Storage test</title>").unwrap();
            let ordinary = Policy::default();
            let private = Policy {
                private: true,
                ..ordinary
            };
            let reopen = std::env::var_os("GAMECINEMA_TEST_REOPEN").is_some();
            if !reopen {
                ordinary.save(&folder).unwrap();
            }
            let mut b = Browser::new(folder.clone()).unwrap();
            let open = |t: &Tab| {
                pump(200);
                t.web
                    .cast::<ICoreWebView2_3>()
                    .unwrap()
                    .SetVirtualHostNameToFolderMapping(
                        PCWSTR(w!("gamecinema.test")),
                        PCWSTR(wide(&www.to_string_lossy()).as_ptr()),
                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
                    )
                    .unwrap();
                t.navigate("https://gamecinema.test/index.html").unwrap();
                for _ in 0..15 {
                    pump(110);
                    if t.get(true) == "Storage test" {
                        break;
                    }
                }
                assert_eq!(t.get(true), "Storage test");
                let p = t
                    .profile()
                    .unwrap()
                    .cast::<ICoreWebView2Profile6>()
                    .unwrap();
                let mut enabled = windows::core::BOOL::default();
                p.IsPasswordAutosaveEnabled(&mut enabled).unwrap();
                assert!(!enabled.as_bool());
                p.IsGeneralAutofillEnabled(&mut enabled).unwrap();
                assert!(!enabled.as_bool());
                let settings = t.web.Settings().unwrap();
                settings.AreHostObjectsAllowed(&mut enabled).unwrap();
                assert!(!enabled.as_bool());
                settings.IsWebMessageEnabled(&mut enabled).unwrap();
                assert!(!enabled.as_bool());
                settings.AreDevToolsEnabled(&mut enabled).unwrap();
                assert!(!enabled.as_bool());
                settings
                    .cast::<ICoreWebView2Settings8>()
                    .unwrap()
                    .IsReputationCheckingRequired(&mut enabled)
                    .unwrap();
                assert!(enabled.as_bool());
            };
            let empty = "document.cookie==='' && localStorage.length===0";
            let retained =
                "document.cookie==='test=ordinary' && localStorage.getItem('scope')==='ordinary'";
            let seed = "document.cookie='test=ordinary;Max-Age=3600;Secure;SameSite=Strict';localStorage.setItem('scope','ordinary')";
            let custom = Policy {
                strict: false,
                forget_history: true,
                no_popups: true,
                auto_skip: true,
                attenuate: true,
                close_promos: true,
                ad_percent: 37,
                ..ordinary
            };
            pump(400);
            if reopen {
                assert_eq!(b.policy.get(), custom);
                open(b.tab());
                assert_eq!(b.tab().script(retained).unwrap(), "true");
                b.erase(Clear::Profile).unwrap();
                b.apply_policy(ordinary).unwrap();
                drop(b);
                CoUninitialize();
                return;
            }
            b.erase(Clear::Profile).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(empty).unwrap(), "true");
            let mut initial_level = COREWEBVIEW2_TRACKING_PREVENTION_LEVEL::default();
            b.tab()
                .profile()
                .unwrap()
                .cast::<ICoreWebView2Profile3>()
                .unwrap()
                .PreferredTrackingPreventionLevel(&mut initial_level)
                .unwrap();
            assert_eq!(initial_level, COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT);
            b.tab().script(seed).unwrap();
            assert_eq!(b.tab().script(retained).unwrap(), "true");
            b.tab().script("navigator.geolocation.getCurrentPosition(()=>window.gcAllowed=true,e=>window.gcAllowed=e.code!==1)").unwrap();
            pump(400);
            assert_eq!(b.tab().script("window.gcAllowed").unwrap(), "false");
            assert!(b.tab().navigate("http://gamecinema.test").is_err());
            b.add("").unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(retained).unwrap(), "true");
            b.erase(Clear::History).unwrap();
            assert_eq!(b.tabs.len(), 1);
            open(b.tab());
            assert_eq!(b.tab().script(retained).unwrap(), "true");
            println!("History cleanup preserved test cookie and local storage");
            b.apply_policy(private).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(empty).unwrap(), "true");
            b.tab().script("document.cookie='test=temporary;Secure';localStorage.setItem('scope','temporary')").unwrap();
            assert_eq!(
                b.tab()
                    .script("document.cookie==='test=temporary'")
                    .unwrap(),
                "true"
            );
            b.apply_policy(ordinary).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(retained).unwrap(), "true");
            b.apply_policy(private).unwrap();
            open(b.tab());
            assert_eq!(
                b.tab().script(empty).unwrap(),
                "true",
                "previous private session survived"
            );
            println!("Ordinary profile isolated, private session ended");
            b.tab().script(seed).unwrap();
            b.erase(Clear::Sites).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(empty).unwrap(), "true");
            b.tab().script(seed).unwrap();
            b.erase(Clear::Profile).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(empty).unwrap(), "true");
            b.apply_policy(ordinary).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(retained).unwrap(), "true");
            b.erase(Clear::Sites).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(empty).unwrap(), "true");
            b.tab().script(seed).unwrap();
            b.erase(Clear::Profile).unwrap();
            open(b.tab());
            assert_eq!(b.tab().script(empty).unwrap(), "true");
            b.apply_policy(custom).unwrap();
            let mut level = COREWEBVIEW2_TRACKING_PREVENTION_LEVEL::default();
            b.tab()
                .profile()
                .unwrap()
                .cast::<ICoreWebView2Profile3>()
                .unwrap()
                .PreferredTrackingPreventionLevel(&mut level)
                .unwrap();
            assert_eq!(level, COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED);
            open(b.tab());
            b.tab().script(seed).unwrap();
            pump(350);
            b.finish().unwrap();
            drop(b);
            CoUninitialize();
            std::thread::sleep(std::time::Duration::from_secs(1));
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["privacy_profiles", "--ignored", "--nocapture"])
                .env("GAMECINEMA_TEST_REOPEN", "1")
                .status()
                .unwrap();
            assert!(child.success());
        }
    }

    #[test]
    fn safe_urls() {
        assert_eq!(url(" rutube.ru ").unwrap(), "https://rutube.ru");
        assert!(url("https://example.org/a?b=1").is_some());
        for v in [
            "file:///c:/",
            "javascript:alert(1)",
            "data:text/plain,x",
            "http://example.org",
            "https://user:pass@example.org",
            "https://x@y",
            "a\nb",
            "https://",
        ] {
            assert!(url(v).is_none())
        }
    }
}
