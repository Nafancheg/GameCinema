use super::*;

// Only these exact front pages can be rebuilt from scratch. Never stash
// arbitrary URLs, query strings, page contents or account data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Landing {
    pub(super) url: &'static str,
    title: &'static str,
}
impl Landing {
    fn for_url(url: &str) -> Option<Self> {
        [
            #[cfg(test)]
            Self {
                url: "https://tabs.test/index.html",
                title: "Test",
            },
            Self {
                url: "https://vkvideo.ru/",
                title: "VK Видео",
            },
            Self {
                url: "https://rutube.ru/",
                title: "RUTUBE",
            },
            Self {
                url: "https://www.youtube.com/",
                title: "YouTube",
            },
        ]
        .into_iter()
        .find(|p| p.url == url)
    }
}

pub(super) enum Slot {
    Live(Tab),
    Parked(Landing),
}
impl Slot {
    pub(super) fn title(&self) -> String {
        match self {
            Self::Live(t) => t.get(true),
            Self::Parked(p) => p.title.to_owned(),
        }
    }
}

#[derive(Default)]
pub(super) struct TabState {
    pub(super) restore: Cell<Option<Landing>>,
    pub(super) idle: Cell<Option<(std::time::Instant, Landing)>>,
    pub(super) background: Cell<bool>,
}

impl Tab {
    fn pause_for_switch(&self) -> Option<Landing> {
        if let Some(page) = self.idle_landing(true) {
            return Some(page);
        }
        self.pause();
        None
    }
    pub(super) fn can_sleep_minimized(&self) -> bool {
        // WM_MOVE and WM_SIZE can both arrive for one minimize. Don't run
        // a script in a page that has already gone to sleep.
        let mut visible = windows::core::BOOL::default();
        if unsafe { self.controller.IsVisible(&mut visible) }.is_err() || !visible.as_bool() {
            return false;
        }
        // Audio can come from an iframe or Web Audio, outside the media
        // elements that the page check below can see.
        let Ok(view) = self.web.cast::<ICoreWebView2_8>() else {
            return false;
        };
        let mut playing = windows::core::BOOL::default();
        unsafe { view.IsDocumentPlayingAudio(&mut playing) }.is_ok()
            && !playing.as_bool()
            && self.idle_landing(false).is_some()
    }
    fn idle_landing(&self, pause_previews: bool) -> Option<Landing> {
        let landing = Landing::for_url(&self.get(false))?;
        if self.local_page.borrow().is_empty() {
            return None;
        }
        let mut back = windows::core::BOOL::default();
        let mut next = windows::core::BOOL::default();
        unsafe {
            self.web.CanGoBack(&mut back).ok()?;
            self.web.CanGoForward(&mut next).ok()?;
        }
        if !back.as_bool() || next.as_bool() {
            return None;
        }
        // Only a tab switch may pause muted previews. On minimize, leave
        // playing media alone. Don't grant a gesture or read form values.
        let expression = concat!(
            r#"{"userGesture":false,"returnByValue":true,"silent":true,"timeout":250,"expression":""#,
            "((pausePreviews)=>{const clean=history.length===2 && scrollX===0 && scrollY===0 && ",
            "navigator.userActivation.hasBeenActive===false && ",
            "document.body!==null && document.activeElement===document.body && ",
            "!document.querySelector('input[type=password],dialog[open],vk-video-player') && ",
            "![...document.querySelectorAll('[role=dialog],[aria-modal=true]')].some(e=>e.getClientRects().length) && ",
            "![...document.querySelectorAll('audio,video')].some(v=>!v.paused && (!pausePreviews || (!v.muted && v.volume>0)));",
            "if(clean && pausePreviews)document.querySelectorAll('video,audio').forEach(v=>v.pause());return clean})(",
        );
        let check = format!(r#"{expression}{pause_previews})"}}"#);
        let web = self.web.clone();
        let (tx, rx) = mpsc::channel();
        CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                Ok(web.CallDevToolsProtocolMethod(
                    PCWSTR(w!("Runtime.evaluate")),
                    PCWSTR(wide(&check).as_ptr()),
                    &handler,
                )?)
            }),
            Box::new(move |status, result| {
                status?;
                let _ = tx.send(result == r#"{"result":{"type":"boolean","value":true}}"#);
                Ok(())
            }),
        )
        .ok()?;
        (rx.recv().ok()? && self.get(false) == landing.url).then_some(landing)
    }
    pub(super) fn pause(&self) {
        let _ = self.script(
            r#"(() => {
            document.querySelectorAll('video,audio').forEach(v=>v.pause());
            for(const e of document.querySelectorAll('vk-video-player, vk-video-player *'))
                e.shadowRoot?.querySelectorAll('video,audio').forEach(v=>v.pause());
        })()"#,
        );
    }
    pub(super) fn sleep(&self) -> Res<()> {
        unsafe {
            self.controller.SetIsVisible(false)?;
        }
        self.state.background.set(true);
        Self::suspend(&self.web);
        Ok(())
    }
    pub(super) fn suspend(web: &ICoreWebView2) {
        unsafe {
            if let Ok(view) = web.cast::<ICoreWebView2_3>() {
                // TrySuspend already requests Low. Showing the controller resumes
                // the page and restores Normal. Keep it even if suspension is denied.
                let _ =
                    view.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            }
        }
    }
}

impl Browser {
    pub(super) fn tab(&self) -> &Tab {
        let Slot::Live(tab) = &self.tabs[self.index] else {
            unreachable!("only inactive tabs may be parked")
        };
        tab
    }
    fn wake(&mut self, i: usize) -> Res<()> {
        if let Slot::Parked(page) = self.tabs[i] {
            let tab = Tab::new(&self.env, self.hwnd, self.pop.clone(), self.policy.clone())?;
            tab.navigate("")?;
            tab.state.restore.set(Some(page));
            self.tabs[i] = Slot::Live(tab);
        }
        Ok(())
    }
    pub(super) fn add(&mut self, s: &str) -> Res<()> {
        if self.tabs.len() >= usize::from(privacy::MAX_TABS) {
            return Err(err("Открыто 12 вкладок. Закройте одну из них."));
        }
        let tab = Tab::new(&self.env, self.hwnd, self.pop.clone(), self.policy.clone())?;
        tab.navigate(s)?;
        self.tabs.push(Slot::Live(tab));
        self.switch(self.tabs.len() - 1)
    }
    pub(super) fn trim_tabs(&mut self) {
        let limit = usize::from(self.policy.get().tab_limit);
        if self.tabs.len() <= limit {
            return;
        }
        let mut live = 0usize;
        let mut candidates = Vec::new();
        for (i, slot) in self.tabs.iter().enumerate() {
            let Slot::Live(tab) = slot else { continue };
            live += 1;
            if i != self.index
                && let Some((since, page)) = tab.state.idle.get()
            {
                candidates.push((since, i, page));
            }
        }
        // This is a soft limit. Never replace a video, form or navigation
        // history to reach the requested count.
        candidates.sort_unstable_by_key(|entry| entry.0);
        for (_, i, page) in candidates {
            if live <= limit {
                break;
            }
            if let Slot::Live(tab) = &self.tabs[i]
                && tab.get(false) == page.url
                && tab.state.idle.get().is_some()
            {
                self.tabs[i] = Slot::Parked(page);
                live -= 1;
            }
        }
    }
    pub(super) fn close_current(&mut self) -> Res<()> {
        let next = if self.index + 1 < self.tabs.len() {
            self.index + 1
        } else {
            self.index - 1
        };
        // Open the replacement before dropping the current controller.
        // On failure the original tab and its profile remain usable.
        self.wake(next)?;
        self.tabs.remove(self.index);
        self.index = self.index.min(self.tabs.len() - 1);
        self.show_current()
    }
    pub(super) fn switch(&mut self, i: usize) -> Res<()> {
        self.wake(i)?;
        if i != self.index {
            let tab = self.tab();
            let landing = tab.pause_for_switch();
            tab.sleep()?;
            tab.state
                .idle
                .set(landing.map(|page| (std::time::Instant::now(), page)));
        }
        self.index = i;
        self.show_current()
    }
    fn show_current(&mut self) -> Res<()> {
        self.tab().state.idle.set(None);
        self.tab().state.background.set(false);
        // Let WebView2 finish suspending before Close. Closing immediately
        // can leave a large renderer resident until its workers exit. A quick
        // switch back should also reuse the page instead of reloading it.
        if self.tabs.len() > usize::from(self.policy.get().tab_limit)
            && self
                .tabs
                .iter()
                .any(|slot| matches!(slot, Slot::Live(t) if t.state.idle.get().is_some()))
            && unsafe { SetTimer(self.hwnd, TRIM_TABS, 1200, None) } == 0
        {
            self.trim_tabs();
        }
        self.last_url.clear();
        bar::set(self.hwnd, ADDRESS, "");
        self.resize()?;
        self.refresh();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::pump;
    use super::*;
    #[test]
    #[ignore = "WebView2 runtime and desktop required"]
    fn tab_sleep() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let folder = std::env::current_dir()
                .unwrap()
                .join("target/test-tab-sleep");
            let mut b = Browser::new(folder).unwrap();
            b.policy.set(Policy {
                tab_limit: 1,
                ..Policy::default()
            });
            SetWindowPos(
                b.hwnd,
                HWND_BOTTOM,
                0,
                0,
                950,
                650,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            pump(250);
            let video = format!(
                r#"<title>Keep this page</title><textarea id="draft"></textarea>
                <video id="clip" muted preload="auto" src="data:video/mp4;base64,{}"></video>"#,
                include_str!("../test-vod.txt").trim()
            );
            b.tab().local(&video).unwrap();
            pump(450);
            b.tab()
                .script("draft.value='test';clip.currentTime=7;clip.play();true")
                .unwrap();
            pump(300);
            let view = b.tab().web.cast::<ICoreWebView2_3>().unwrap();
            let asleep = || {
                let mut suspended = windows::core::BOOL::default();
                view.IsSuspended(&mut suspended).unwrap();
                suspended.as_bool()
            };
            let wait_for_sleep = || {
                for _ in 0..50 {
                    pump(50);
                    if asleep() {
                        return;
                    }
                }
                panic!("the hidden page was not suspended");
            };
            let check_level = |expected| {
                if let Ok(v) = view.cast::<ICoreWebView2_19>() {
                    let mut level = COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL::default();
                    v.MemoryUsageTargetLevel(&mut level).unwrap();
                    assert_eq!(level, expected);
                }
            };
            assert_eq!(
                b.tab()
                    .script("!clip.paused && clip.currentTime>=7")
                    .unwrap(),
                "true"
            );
            b.add("").unwrap();
            wait_for_sleep();
            check_level(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            // Play a different clip, then switch between both with a limit of one.
            b.tab()
                .local(&video.replace("Keep this page", "Guide"))
                .unwrap();
            pump(500);
            b.tab()
                .script("clip.currentTime=16;clip.play();true")
                .unwrap();
            pump(400);
            assert_eq!(
                b.tab()
                    .script("!clip.paused && clip.currentTime>=16")
                    .unwrap(),
                "true"
            );
            b.switch(0).unwrap();
            pump(250);
            check_level(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
            assert_eq!(b.tab().get(true), "Keep this page");
            assert_eq!(b.tab().script("clip.paused && clip.currentTime>=7 && clip.currentTime<10 && draft.value==='test'").unwrap(),"true");
            b.switch(1).unwrap();
            pump(250);
            assert_eq!(b.tab().get(true), "Guide");
            assert_eq!(
                b.tab()
                    .script("clip.paused && clip.currentTime>=16 && clip.currentTime<19")
                    .unwrap(),
                "true"
            );
            b.command(CLOSE_TAB, 0).unwrap();
            pump(250);
            assert!(!asleep());
            assert_eq!(b.tab().script("clip.paused && clip.currentTime>=7 && clip.currentTime<10 && draft.value==='test'").unwrap(), "true");
            b.add("").unwrap();
            for _ in 0..4 {
                b.switch(0).unwrap();
                b.switch(1).unwrap();
            }
            b.switch(0).unwrap();
            pump(250);
            assert!(!asleep());
            assert_eq!(
                b.tab()
                    .script("clip.paused && draft.value==='test'")
                    .unwrap(),
                "true"
            );
            // External capture does not use this WebView. Keep the document,
            // including the draft and the paused playback position, in place.
            b.capture().unwrap();
            wait_for_sleep();
            check_level(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            b.leave().unwrap();
            pump(250);
            assert!(!asleep());
            check_level(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
            assert!(!b.tab().state.background.get());
            assert_eq!(b.tab().script("clip.paused && clip.currentTime>=7 && clip.currentTime<10 && draft.value==='test'").unwrap(), "true");
            drop(view);
            b.erase(Clear::History).unwrap();
            pump(200);
            assert_eq!(b.tabs.len(), 1);
            assert_eq!(b.tab().get(true), "Новая вкладка");
            drop(b);
            CoUninitialize();
        }
    }

    #[test]
    fn only_known_homepages_can_be_parked() {
        for address in [
            "https://vkvideo.ru/",
            "https://rutube.ru/",
            "https://www.youtube.com/",
        ] {
            assert_eq!(Landing::for_url(address).unwrap().url, address);
            for extra in ["watch?v=1", "video/42/", "login", "?q=a", "#playlist"] {
                assert!(Landing::for_url(&format!("{address}{extra}")).is_none());
            }
        }
        for other in [
            "http://rutube.ru/",
            "https://rutube.ru.example/",
            "https://example.com/",
            "https://u@vkvideo.ru/",
        ] {
            assert!(Landing::for_url(other).is_none());
        }
    }

    #[test]
    #[ignore = "Local WebView2 test of parking, restoring and close order"]
    fn tab_restore() {
        use windows::Win32::System::Com::*;
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let folder = std::env::current_dir()
                .unwrap()
                .join("target/test-tab-restore");
            let www = folder.join("www");
            std::fs::create_dir_all(&www).unwrap();
            let index = www.join("index.html");
            std::fs::write(&index, "<title>Local site</title><body>Home</body>").unwrap();
            let map = |t: &Tab| {
                t.web
                    .cast::<ICoreWebView2_3>()
                    .unwrap()
                    .SetVirtualHostNameToFolderMapping(
                        PCWSTR(w!("tabs.test")),
                        PCWSTR(wide(&www.to_string_lossy()).as_ptr()),
                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
                    )
                    .unwrap();
            };
            let wait_title = |t: &Tab, title: &str| {
                for _ in 0..50 {
                    pump(50);
                    if t.get(true) == title {
                        break;
                    }
                }
                assert_eq!(t.get(true), title);
                pump(100);
            };
            let mut b = Browser::new(folder).unwrap();
            SetWindowPos(
                b.hwnd,
                HWND_BOTTOM,
                0,
                0,
                950,
                650,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            wait_title(b.tab(), "Новая вкладка");
            b.policy.set(Policy::default());
            map(b.tab());
            let url = "https://tabs.test/index.html";
            b.tab().navigate(url).unwrap();
            wait_title(b.tab(), "Local site");
            let suspended = |t: &Tab| {
                let mut value = windows::core::BOOL::default();
                t.web
                    .cast::<ICoreWebView2_3>()
                    .unwrap()
                    .IsSuspended(&mut value)
                    .unwrap();
                value.as_bool()
            };
            let minimize = |browser: &Browser| {
                ShowWindow(browser.hwnd, SW_SHOWMINNOACTIVE);
                assert_ne!(IsIconic(browser.hwnd), 0);
                browser.resize().unwrap();
                browser.resize().unwrap();
            };
            let restore = |browser: &Browser| {
                ShowWindow(browser.hwnd, SW_SHOWNOACTIVATE);
                browser.resize().unwrap();
                pump(150);
                assert!(!suspended(browser.tab()));
            };
            minimize(&b);
            for _ in 0..50 {
                pump(50);
                if suspended(b.tab()) {
                    break;
                }
            }
            assert!(suspended(b.tab()));
            restore(&b);
            assert!(b.tab().idle_landing(true).is_some());
            b.add("").unwrap();
            assert!(
                matches!(b.tabs[0], Slot::Live(_)),
                "default must retain pages"
            );
            b.apply_policy(Policy {
                tab_limit: 1,
                ..Policy::default()
            })
            .unwrap();
            assert!(matches!(b.tabs[0], Slot::Parked(_)));
            assert_eq!(b.tabs[0].title(), "Test");
            pump(200);
            b.command(CLOSE_TAB, 0).unwrap();
            map(b.tab());
            wait_title(b.tab(), "Local site");
            assert_eq!(b.tab().get(false), url);
            assert!(b.tab().idle_landing(true).is_some());
            b.command(BACK, 0).unwrap();
            wait_title(b.tab(), "Новая вкладка");
            b.command(NEXT, 0).unwrap();
            wait_title(b.tab(), "Local site");
            b.tab()
                .script("document.body.innerHTML='<textarea>test</textarea>';true")
                .unwrap();
            assert!(b.tab().idle_landing(true).is_none());
            minimize(&b);
            pump(250);
            assert!(!suspended(b.tab()), "leave an edited page running");
            restore(&b);
            b.add("").unwrap();
            assert!(matches!(b.tabs[0], Slot::Live(_)));
            b.switch(0).unwrap();
            pump(200);
            assert_eq!(
                b.tab()
                    .script("document.querySelector('textarea').value")
                    .unwrap(),
                r#""test""#
            );
            b.erase(Clear::History).unwrap();
            b.apply_policy(Policy {
                tab_limit: 2,
                ..Policy::default()
            })
            .unwrap();
            for i in 0..2 {
                if i > 0 {
                    b.add("").unwrap();
                }
                wait_title(b.tab(), "Новая вкладка");
                map(b.tab());
                b.tab().navigate(url).unwrap();
                wait_title(b.tab(), "Local site");
            }
            b.switch(0).unwrap();
            pump(100);
            b.add("").unwrap();
            assert!(
                matches!(b.tabs[1], Slot::Live(_)),
                "short switches should not force a reload"
            );
            let mut msg = MSG::default();
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_secs(3)
                && matches!(b.tabs[1], Slot::Live(_))
            {
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.hwnd == b.hwnd && msg.message == bar::EVENT && msg.wParam == TRIM_TABS {
                        b.command(TRIM_TABS, 0).unwrap();
                    } else {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(matches!(b.tabs[0], Slot::Live(_)));
            assert!(
                matches!(b.tabs[1], Slot::Parked(_)),
                "park the least recently visited page"
            );
            assert!(matches!(b.tabs[2], Slot::Live(_)));
            b.apply_policy(Policy {
                tab_limit: 1,
                ..Policy::default()
            })
            .unwrap();
            assert!(matches!(b.tabs[0], Slot::Parked(_)));
            b.erase(Clear::History).unwrap();
            wait_title(b.tab(), "Новая вкладка");
            for (name, markup) in [
                ("dialog", "<dialog open>Login</dialog>"),
                ("password", "<input type=password>"),
                (
                    "scroll",
                    "<body style='height:2000px'><script>scrollTo(0,200)</script></body>",
                ),
            ] {
                std::fs::write(&index, format!("<title>{name}</title>{markup}")).unwrap();
                map(b.tab());
                b.tab().navigate(url).unwrap();
                wait_title(b.tab(), name);
                assert!(b.tab().idle_landing(true).is_none(), "{name}");
                assert!(b.tab().idle_landing(false).is_none(), "{name}");
                b.erase(Clear::History).unwrap();
                wait_title(b.tab(), "Новая вкладка");
            }
            // Even a muted clip on an untouched homepage should not be
            // paused by minimizing the browser.
            std::fs::write(&index, format!(
                r#"<title>Starting</title><video id="clip" autoplay muted loop onplaying="document.title='Playing'" src="data:video/mp4;base64,{}"></video>"#,
                include_str!("../test-vod.txt").trim()
            )).unwrap();
            map(b.tab());
            b.tab().navigate(url).unwrap();
            wait_title(b.tab(), "Playing");
            assert!(b.tab().idle_landing(false).is_none());
            minimize(&b);
            pump(350);
            assert!(!suspended(b.tab()));
            restore(&b);
            assert_eq!(b.tab().script("clip.paused").unwrap(), "false");
            drop(b);
            CoUninitialize();
        }
    }
}
