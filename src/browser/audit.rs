//! Test-only observers run after the production handlers. No real accounts.
use super::*;
use tests::pump;
use windows::Win32::System::Com::*;

fn isolated(run: impl FnOnce(&mut Browser)) {
    let dir = std::env::current_dir().unwrap().join(format!(
        "target/audit-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let mut b = Browser::new(dir).unwrap();
        let mut version = PWSTR::null();
        b.env.BrowserVersionString(&mut version).unwrap();
        println!("WebView2 {}", CoTaskMemPWSTR::from(version));
        SetWindowPos(
            b.hwnd,
            HWND_BOTTOM,
            0,
            0,
            810,
            540,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        pump(650);
        assert!(b.tab().get(false).starts_with("about:blank"));
        let mut required = windows::core::BOOL::default();
        b.tab()
            .web
            .Settings()
            .unwrap()
            .cast::<ICoreWebView2Settings8>()
            .unwrap()
            .IsReputationCheckingRequired(&mut required)
            .unwrap();
        println!(
            "IsReputationCheckingRequired={} (requested, not effective OS status)",
            required.as_bool()
        );
        assert!(required.as_bool());
        run(&mut b);
        drop(b);
        pump(350);
        CoUninitialize();
    }
}

#[test]
#[ignore = "Clean profile, home only. See audit.py for NetLog collection"]
fn clean_start() {
    isolated(|b| {
        pump(10000);
        assert_eq!(b.tabs.len(), 1);
        assert_eq!(b.tab().get(false), "about:blank");
    });
}

fn fixture(b: &Browser) {
    let path = b.folder.join("www");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(
        path.join("index.html"),
        "<title>Fixture</title><body>GameCinema test<video id=v muted></video></body>",
    )
    .unwrap();
    unsafe {
        b.tab()
            .web
            .cast::<ICoreWebView2_3>()
            .unwrap()
            .SetVirtualHostNameToFolderMapping(
                PCWSTR(w!("gamecinema.test")),
                PCWSTR(wide(&path.to_string_lossy()).as_ptr()),
                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
            )
            .unwrap();
    }
    b.tab()
        .navigate("https://gamecinema.test/index.html")
        .unwrap();
    for _ in 0..30 {
        pump(75);
        if b.tab().get(true) == "Fixture" {
            return;
        }
    }
    panic!("Fixture did not load");
}

#[test]
#[ignore = "Local synthetic promo controls, no external sites"]
fn promo_switch() {
    isolated(|b| {
        fixture(b);
        assert!(!b.policy.get().close_promos);
        let t = b.tab();
        let start = format!(
            "((location)=>{})({{origin:'https://rutube.ru',pathname:'/video/test/'}})",
            START_PROMOS.trim_end()
        );
        t.script(r#"window.count=0;window.card=()=>{
            const box=document.createElement('section');
            box.setAttribute('role','dialog');
            box.style.cssText='position:fixed;inset:0 auto auto 0;width:360px;background:white';
            box.innerHTML='<button aria-label="Закрыть" style="position:absolute;top:8px;right:8px;width:32px;height:32px">×</button>'+
                '<picture style="display:block;width:100%;height:180px;background:#222"></picture>'+
                '<h2>Премьера</h2><button style="width:92%;height:36px">Смотреть</button>';
            box.firstChild.onclick=()=>{count++;box.remove()};
            document.body.append(box);
        };card()"#).unwrap();
        pump(200);
        assert_eq!(t.script("count").unwrap(), "0");
        t.script(&start).unwrap();
        pump(250);
        assert_eq!(t.script("count").unwrap(), "1");
        t.script("card()").unwrap();
        pump(250);
        assert_eq!(t.script("count").unwrap(), "2");
        t.script(STOP_PROMOS).unwrap();
        t.script("card()").unwrap();
        pump(250);
        assert_eq!(t.script("count").unwrap(), "2");
    });
}

#[test]
#[ignore = "Local synthetic media state"]
fn media_contract() {
    isolated(|b| {
        fixture(b);
        let t = b.tab();
        t.script(
            r#"
            window.values={duration:90,currentTime:45,volume:0.4,videoWidth:320,videoHeight:180,
                readyState:4,seekable:{length:1,start:()=>0,end:()=>90}};
            for(const k in values) Object.defineProperty(v,k,{get:()=>values[k]});
        "#,
        )
        .unwrap();
        assert_eq!(t.script(&player_script(Policy::default())).unwrap(), "1778");
        let s = b.media(STATUS).unwrap();
        assert_eq!(s.volume, 40);
        assert_eq!(s.position, Some(0.5));
        t.script("values.duration=NaN").unwrap();
        assert_eq!(b.media(STATUS).unwrap().position, Some(0.5));
        t.script("values.currentTime=NaN").unwrap();
        assert_eq!(b.media(STATUS).unwrap().position, None);
        t.script("values.currentTime=9999").unwrap();
        assert_eq!(b.media(STATUS).unwrap().position, Some(1.));
        t.script("values.currentTime=-1").unwrap();
        assert_eq!(b.media(STATUS).unwrap().position, Some(0.));
        t.script("values.seekable.end=()=>Infinity").unwrap();
        assert_eq!(b.media(STATUS).unwrap().position, None);
        t.script("values.seekable.end=()=>-1").unwrap();
        assert_eq!(b.media(STATUS).unwrap().position, None);
        t.script("values.volume=NaN").unwrap();
        assert!(b.media(STATUS).is_none());
        t.script("values.volume=1.5").unwrap();
        let reported = b.media(STATUS).unwrap().volume;
        println!("Out-of-range volume 1.5 displayed as {reported}%");
        assert!(reported <= 100);
        // Simulate an active overlay on a generic site. The origin check
        // must reject the request before asking any DOM element for a click.
        t.script("window.queries=0; window[Symbol.for('GameCinema.player')].skipPoint=()=>{queries++;return null}").unwrap();
        b.ratio = 1778;
        assert!(!b.supports_ad_skip());
        assert!(!b.skip_ad(false));
        assert!(!b.skip_ad(true));
        b.ratio = 0;
        assert_eq!(b.tab().script("window.queries").unwrap(), "0");
        println!("Synthetic ranges, nonfinite values, clipping and unsupported site checked");
    });
}

#[test]
#[ignore = "Run with audit.py and test devices only"]
fn runtime_events() {
    let args = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap();
    assert_eq!(args, "--use-fake-device-for-media-stream");
    let port = std::env::var("GC_LOCAL_TLS_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    isolated(|b| unsafe {
        fixture(b);
        let mut token = 0;
        let web = &b.tab().web;
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    let mut state = COREWEBVIEW2_PERMISSION_STATE::default();
                    let mut save = windows::core::BOOL::default();
                    a.PermissionKind(&mut kind)?;
                    a.State(&mut state)?;
                    a.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                        .SavesInProfile(&mut save)?;
                    log.borrow_mut().push((kind, state, save.as_bool()));
                    // End a DEFAULT test request before any dialog or access to a device.
                    if state != COREWEBVIEW2_PERMISSION_STATE_DENY {
                        a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )
        .unwrap();
        let events = Rc::new(Cell::new(0));
        let flag = events.clone();
        web.cast::<ICoreWebView2_4>()
            .unwrap()
            .add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, a| {
                    if let Some(a) = a {
                        let mut value = windows::core::BOOL::default();
                        a.Cancel(&mut value)?;
                        if value.as_bool() {
                            flag.set(flag.get() | 1)
                        } else {
                            a.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )
            .unwrap();
        let flag = events.clone();
        web.cast::<ICoreWebView2_18>()
            .unwrap()
            .add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, a| {
                    if let Some(a) = a {
                        let mut value = windows::core::BOOL::default();
                        a.Cancel(&mut value)?;
                        if value.as_bool() {
                            flag.set(flag.get() | 2)
                        } else {
                            a.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )
            .unwrap();
        let flag = events.clone();
        web.cast::<ICoreWebView2_14>()
            .unwrap()
            .add_ServerCertificateErrorDetected(
                &ServerCertificateErrorDetectedEventHandler::create(Box::new(move |_, a| {
                    if let Some(a) = a {
                        let mut action = COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION::default();
                        a.Action(&mut action)?;
                        if action == COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL {
                            flag.set(flag.get() | 4)
                        } else {
                            a.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )
            .unwrap();
        let w = web.clone();
        CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                Ok(w.CallDevToolsProtocolMethod(
                    PCWSTR(w!("Emulation.setFocusEmulationEnabled")),
                    PCWSTR(w!("{\"enabled\":true}")),
                    &handler,
                )?)
            }),
            Box::new(|status, _| {
                status?;
                Ok(())
            }),
        )
        .unwrap();
        let mut passed = 0;
        let deny = COREWEBVIEW2_PERMISSION_STATE_DENY;
        let geo = "new Promise(resolve=>navigator.geolocation.getCurrentPosition(()=>resolve('granted'),e=>resolve('error:'+e.code)))";
        for (name, kind, request) in [
            (
                "camera",
                COREWEBVIEW2_PERMISSION_KIND_CAMERA,
                "navigator.mediaDevices.getUserMedia({video:true})",
            ),
            (
                "microphone",
                COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
                "navigator.mediaDevices.getUserMedia({audio:true})",
            ),
            ("geolocation", COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, geo),
            (
                "notifications",
                COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
                "Notification.requestPermission()",
            ),
            (
                "clipboard",
                COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
                "navigator.clipboard.readText().then(()=> 'unexpected grant')",
            ),
            ("default-geo", COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION, geo),
        ] {
            let expected = if name == "default-geo" {
                b.policy.set(Policy {
                    deny: false,
                    ..b.policy.get()
                });
                COREWEBVIEW2_PERMISSION_STATE_DEFAULT
            } else {
                deny
            };
            seen.borrow_mut().clear();
            b.tab().script(&format!("window.outcome='waiting';({request}).then(x=>window.outcome=typeof x==='string'?x:'granted',e=>window.outcome=e.name);void 0")).unwrap();
            let mut outcome = String::new();
            for _ in 0..30 {
                pump(60);
                outcome = b.tab().script("window.outcome").unwrap();
                if outcome != "\"waiting\"" {
                    break;
                }
            }
            let good = seen.borrow().contains(&(kind, expected, false))
                && matches!(
                    outcome.as_str(),
                    "\"NotAllowedError\"" | "\"error:1\"" | "\"denied\""
                );
            println!(
                "{name} {:?}, result={outcome}, expected={good}",
                seen.borrow()
            );
            passed += u32::from(good);
        }
        b.policy.set(Policy::default());
        b.tab().script(r#"const link=document.createElement('a'); link.download='gc-empty.txt'; link.href=URL.createObjectURL(new Blob(['test']));document.body.append(link);link.click()"#).unwrap();
        pump(550);
        // A registered, non-mutating Windows scheme. The main frame's HTTPS
        // filter would cancel the navigation before the scheme event fires.
        b.tab().script(r#"const frame=document.createElement('iframe');frame.src='ms-settings:';document.body.append(frame)"#).unwrap();
        pump(550);
        b.tab()
            .navigate(&format!("https://127.0.0.1:{port}/"))
            .unwrap();
        for _ in 0..40 {
            pump(100);
            if events.get() & 4 != 0 {
                break;
            }
        }
        println!(
            "Cancelled by app: download={} external={} certificate={}",
            events.get() & 1 > 0,
            events.get() & 2 > 0,
            events.get() & 4 > 0
        );
        assert_eq!(events.get(), 7);
        assert_eq!(passed, 6);
    });
}
