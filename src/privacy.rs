use super::*;
use std::{fs, io, path::Path};
use windows_sys::Win32::{
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
    UI::Controls::{
        CheckDlgButton, CheckRadioButton, DRAWITEMSTRUCT, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX,
        InitCommonControlsEx, IsDlgButtonChecked, TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGEMAX,
        TBM_SETRANGEMIN,
    },
};

pub const MAX_TABS: u8 = 12;
const APPLY: isize = 1 << 24;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Policy {
    pub private: bool,
    pub strict: bool,
    pub deny: bool,
    pub no_popups: bool,
    pub forget_history: bool,
    pub auto_skip: bool,
    pub attenuate: bool,
    pub close_promos: bool,
    pub ad_percent: u8,
    pub tab_limit: u8,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            private: false,
            strict: true,
            deny: true,
            no_popups: false,
            forget_history: false,
            auto_skip: false,
            attenuate: false,
            close_promos: false,
            ad_percent: 15,
            tab_limit: MAX_TABS,
        }
    }
}
impl Policy {
    fn bits(self) -> u8 {
        self.private as u8
            | (self.strict as u8) << 1
            | (self.deny as u8) << 2
            | (self.no_popups as u8) << 3
            | (self.forget_history as u8) << 4
            | (self.auto_skip as u8) << 5
            | (self.attenuate as u8) << 6
            | (self.close_promos as u8) << 7
    }
    fn parse(n: u8) -> Self {
        Self {
            private: n & 1 != 0,
            strict: n & 2 != 0,
            deny: n & 4 != 0,
            no_popups: n & 8 != 0,
            forget_history: n & 16 != 0,
            auto_skip: n & 32 != 0,
            attenuate: n & 64 != 0,
            close_promos: n & 128 != 0,
            ..Self::default()
        }
    }
    pub fn load(folder: &Path) -> io::Result<Self> {
        match fs::read(folder.join("privacy.dat")) {
            Ok(b) => match b.as_slice() {
                [1, n] if *n < 32 => Ok(Self::parse(*n)),
                [2, n, level] if *level <= 100 => Ok(Self {
                    ad_percent: *level,
                    ..Self::parse(*n)
                }),
                [3, n, level, limit @ 1..=MAX_TABS] if *level <= 100 => Ok(Self {
                    ad_percent: *level,
                    tab_limit: *limit,
                    ..Self::parse(*n)
                }),
                _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }
    pub fn save(self, folder: &Path) -> io::Result<()> {
        let path = folder.join("privacy.dat");
        if self.tab_limit == MAX_TABS {
            // Keep the 0.4.2 format if the optional limit is off.
            replace(&path, &[2, self.bits(), self.ad_percent])
        } else {
            replace(&path, &[3, self.bits(), self.ad_percent, self.tab_limit])
        }
    }
}
fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, path)
}

// DPAPI is scoped to the current Windows user. No key or password in the app.
fn protected(input: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
    let source = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input.len()).map_err(|_| io::ErrorKind::InvalidData)?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut result = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &source,
                w!("GameCinema bookmarks"),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        } else {
            CryptUnprotectData(
                &source,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut result,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let data = if result.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(result.pbData, result.cbData as usize).to_vec()
        };
        LocalFree(result.pbData.cast());
        Ok(data)
    }
}
pub fn save_books(folder: &Path, books: &[String]) -> io::Result<()> {
    let path = folder.join("bookmarks.dat");
    if books.is_empty() {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
    }
    replace(&path, &protected(books.join("\n").as_bytes(), true)?)
}
pub fn load_books(folder: &Path) -> io::Result<String> {
    let path = folder.join("bookmarks.dat");
    let legacy = folder.join("bookmarks.txt");
    let mut text = if path.try_exists()? {
        let data = protected(&fs::read(&path)?, false)?;
        String::from_utf8(data).map_err(|_| io::ErrorKind::InvalidData)?
    } else {
        String::new()
    };
    if !legacy.try_exists()? {
        return Ok(text);
    }
    // A previous version may still have written a legacy file. Also finish
    // an interrupted migration without duplicating already protected URLs.
    for link in fs::read_to_string(&legacy)?.lines() {
        if !link.is_empty() && !text.lines().any(|old| old == link) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(link);
        }
    }
    if !text.is_empty() {
        replace(&path, &protected(text.as_bytes(), true)?)?;
        if protected(&fs::read(path)?, false)? != text.as_bytes() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    fs::remove_file(legacy)?;
    Ok(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clear {
    History,
    Sites,
    Profile,
    Books,
}
pub enum Choice {
    Apply(Policy),
    Erase(Clear),
    Cancel,
}
pub fn confirm(owner: HWND, msg: &str) -> bool {
    unsafe {
        MessageBoxW(
            owner,
            wide(msg).as_ptr(),
            w!("GameCinema  •  Конфиденциальность"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
}
// Trackbar GETPOS = WM_USER, the zero-offset message isn't exported by windows-sys.
fn slider(h: HWND) -> isize {
    unsafe { SendDlgItemMessageW(h, 219, WM_USER, 0, 0).clamp(0, 100) }
}
fn update_slider(h: HWND) {
    unsafe {
        let on = IsDlgButtonChecked(h, 217) == 1;
        EnableWindow(GetDlgItem(h, 219), on.into());
        bar::set(h, 306, &format!("{} %", slider(h)));
    }
}
fn tab_limit(h: HWND) -> u8 {
    unsafe { SendDlgItemMessageW(h, 224, WM_USER, 0, 0).clamp(1, MAX_TABS as isize) as u8 }
}
fn update_limit(h: HWND) {
    let n = tab_limit(h);
    let value = if n == MAX_TABS {
        format!("Все ({n})")
    } else {
        format!("{n} из {MAX_TABS}")
    };
    bar::set(h, 308, &value);
    let explanation = if n == MAX_TABS {
        "Фоновые вкладки засыпают. При возврате страница остаётся открытой."
    } else {
        "Выгружаются только главные страницы без действий. Вкладки с видео могут остаться сверх лимита."
    };
    bar::set(h, 319, explanation);
}
fn init_controls() -> io::Result<()> {
    let c = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    if unsafe { InitCommonControlsEx(&c) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn pack(p: Policy) -> isize {
    p.bits() as isize | ((p.ad_percent as isize) << 8) | ((p.tab_limit as isize) << 16)
}
fn unpack(n: isize) -> Policy {
    Policy {
        tab_limit: (n >> 16) as u8,
        ad_percent: (n >> 8) as u8,
        ..Policy::parse(n as u8)
    }
}
fn read_dialog(h: HWND) -> Policy {
    unsafe {
        let mut bits = IsDlgButtonChecked(h, 211) & 1;
        for id in 212..=218 {
            bits |= (IsDlgButtonChecked(h, id) & 1) << (id - 211);
        }
        Policy {
            ad_percent: slider(h) as u8,
            tab_limit: tab_limit(h),
            ..Policy::parse(bits as u8)
        }
    }
}
pub fn dialog(owner: HWND, current: Policy) -> io::Result<Choice> {
    init_controls()?;
    let choice = unsafe {
        DialogBoxParamW(
            GetModuleHandleW(null()),
            std::ptr::without_provenance(201),
            owner,
            Some(dialog_proc),
            pack(current),
        )
    };
    Ok(match choice {
        -1 => return Err(io::Error::last_os_error()),
        n if n & APPLY != 0 => Choice::Apply(unpack(n & !APPLY)),
        220 => Choice::Erase(Clear::History),
        221 => Choice::Erase(Clear::Sites),
        222 => Choice::Erase(Clear::Profile),
        223 => Choice::Erase(Clear::Books),
        _ => Choice::Cancel,
    })
}
unsafe extern "system" fn dialog_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                let dark = 1i32;
                DwmSetWindowAttribute(h, 20, (&dark as *const i32).cast(), 4);
                CheckRadioButton(h, 210, 211, 210 + (l as i32 & 1));
                for id in 212..=218 {
                    CheckDlgButton(h, id, (l as u32 >> (id - 211)) & 1);
                }
                SendDlgItemMessageW(h, 219, TBM_SETRANGEMAX, 0, 100);
                SendDlgItemMessageW(h, 219, TBM_SETPAGESIZE, 0, 5);
                let current = unpack(l);
                SendDlgItemMessageW(h, 219, TBM_SETPOS, 1, current.ad_percent.into());
                SendDlgItemMessageW(h, 224, TBM_SETRANGEMIN, 0, 1);
                SendDlgItemMessageW(h, 224, TBM_SETRANGEMAX, 0, MAX_TABS.into());
                SendDlgItemMessageW(h, 224, TBM_SETPAGESIZE, 0, 1);
                SendDlgItemMessageW(h, 224, TBM_SETPOS, 1, current.tab_limit.into());
                update_limit(h);
                update_slider(h);
                bar::set(
                    h,
                    303,
                    if l & 1 == 1 {
                        "Очистка   /   Приватный сеанс"
                    } else {
                        "Очистка   /   Обычный профиль"
                    },
                );
                return 1;
            }
            WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let dc = w as HDC;
                let id = GetDlgCtrlID(l as HWND);
                SetTextColor(
                    dc,
                    match id {
                        301..=304 | 306..=308 => 0xc6f66c,
                        311..=319 => 0xcebfbb,
                        _ => 0xfff8f6,
                    },
                );
                SetBkColor(dc, 0x211917);
                SetDCBrushColor(dc, 0x211917);
                return GetStockObject(DC_BRUSH) as isize;
            }
            WM_DRAWITEM if l != 0 => {
                ui::button(&*(l as *const DRAWITEMSTRUCT));
                return 1;
            }
            WM_HSCROLL if l as HWND == GetDlgItem(h, 219) => {
                update_slider(h);
                return 1;
            }
            WM_HSCROLL if l as HWND == GetDlgItem(h, 224) => {
                update_limit(h);
                return 1;
            }
            WM_COMMAND if w == 217 => {
                update_slider(h);
                return 1;
            }
            WM_COMMAND if w >> 16 == 0 => {
                let action = match w & 65535 {
                    1 => APPLY | pack(read_dialog(h)),
                    2 => 0,
                    id @ 220..=223 => id as isize,
                    _ => return 0,
                };
                EndDialog(h, action);
                return 1;
            }
            WM_CLOSE => {
                EndDialog(h, 0);
                return 1;
            }
            _ => (),
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Native settings layout and input"]
    fn privacy_dialog() {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            init_controls().unwrap();
            let h = CreateDialogParamW(
                GetModuleHandleW(null()),
                std::ptr::without_provenance(201),
                null_mut(),
                Some(dialog_proc),
                pack(Policy::default()),
            );
            assert!(!h.is_null());
            assert_eq!(IsDlgButtonChecked(h, 210), 1);
            assert_eq!(IsDlgButtonChecked(h, 211), 0);
            assert_eq!(IsDlgButtonChecked(h, 212), 1);
            assert_eq!(IsDlgButtonChecked(h, 213), 1);
            assert_eq!(IsDlgButtonChecked(h, 214), 0);
            assert_eq!(IsDlgButtonChecked(h, 215), 0);
            assert_eq!(read_dialog(h), Policy::default());
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 219)), 0);
            for id in 216..=218 {
                SendDlgItemMessageW(h, id, BM_CLICK, 0, 0);
            }
            assert_ne!(IsWindowEnabled(GetDlgItem(h, 219)), 0);
            for level in [0, 37, 100] {
                SendDlgItemMessageW(h, 219, TBM_SETPOS, 1, level);
                SendMessageW(h, WM_HSCROLL, 0, GetDlgItem(h, 219) as isize);
                assert_eq!(bar::text(GetDlgItem(h, 306)), format!("{level} %"));
                assert_eq!(
                    read_dialog(h),
                    Policy {
                        auto_skip: true,
                        attenuate: true,
                        close_promos: true,
                        ad_percent: level as u8,
                        ..Policy::default()
                    }
                );
            }
            assert_eq!(bar::text(GetDlgItem(h, 308)), "Все (12)");
            for limit in 1..=MAX_TABS {
                SendDlgItemMessageW(h, 224, TBM_SETPOS, 1, limit.into());
                SendMessageW(h, WM_HSCROLL, 0, GetDlgItem(h, 224) as isize);
                let current = read_dialog(h);
                assert_eq!(current.tab_limit, limit);
                assert_eq!(unpack(pack(current)), current);
                assert_eq!(current.ad_percent, 100);
                assert_eq!(
                    bar::text(GetDlgItem(h, 308)),
                    if limit == MAX_TABS {
                        "Все (12)".into()
                    } else {
                        format!("{limit} из 12")
                    }
                );
            }
            let size = bar::bounds(h);
            for id in [
                210, 211, 212, 213, 214, 215, 216, 217, 218, 219, 220, 221, 222, 223, 224, 307,
                308, 319, 1, 2,
            ] {
                let c = GetDlgItem(h, id);
                assert!(!c.is_null() && (matches!(id, 219 | 224) || !bar::text(c).is_empty()));
                let mut rc = RECT::default();
                GetWindowRect(c, &mut rc);
                MapWindowPoints(null_mut(), h, (&mut rc as *mut RECT).cast(), 2);
                assert!(
                    rc.left >= 0
                        && rc.top >= 0
                        && rc.right <= size.right
                        && rc.bottom <= size.bottom
                );
            }
            SendDlgItemMessageW(h, 211, BM_CLICK, 0, 0);
            assert_eq!(IsDlgButtonChecked(h, 211), 1);
            assert_eq!(IsDlgButtonChecked(h, 210), 0);
            SendDlgItemMessageW(h, 210, BM_CLICK, 0, 0);
            DestroyWindow(h);
        }
    }

    #[test]
    fn settings_and_bookmarks() {
        let folder = std::env::current_dir()
            .unwrap()
            .join(format!("target/test-safe-store-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(Policy::load(&folder).unwrap(), Policy::default());
        for bits in 0..32 {
            fs::write(folder.join("privacy.dat"), [1, bits]).unwrap();
            let legacy = Policy::load(&folder).unwrap();
            assert_eq!(legacy, Policy::parse(bits));
            assert!(!legacy.auto_skip && !legacy.attenuate && !legacy.close_promos);
        }
        for bits in 0..=255 {
            fs::write(folder.join("privacy.dat"), [2, bits, 47]).unwrap();
            let legacy = Policy::load(&folder).unwrap();
            assert_eq!(
                legacy,
                Policy {
                    ad_percent: 47,
                    ..Policy::parse(bits)
                }
            );
            let p = Policy {
                tab_limit: 1 + bits % MAX_TABS,
                ad_percent: bits % 101,
                ..Policy::parse(bits)
            };
            assert_eq!(unpack(pack(p)), p);
            p.save(&folder).unwrap();
            assert_eq!(Policy::load(&folder).unwrap(), p);
        }
        for bad in [
            &[][..],
            &[1],
            &[1, 32],
            &[2, 0],
            &[2, 0, 101],
            &[1, 0, 0],
            &[3, 0, 15, 0],
            &[3, 0, 15, 13],
            &[3, 0, 101, 1],
            &[3, 0, 1],
        ] {
            fs::write(folder.join("privacy.dat"), bad).unwrap();
            assert_eq!(
                Policy::load(&folder).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        let plain = "https://example.org/тест?watch=1";
        fs::write(folder.join("bookmarks.txt"), plain).unwrap();
        assert_eq!(load_books(&folder).unwrap(), plain);
        fs::write(folder.join("bookmarks.txt"), plain).unwrap();
        assert_eq!(load_books(&folder).unwrap(), plain);
        assert!(!folder.join("bookmarks.txt").exists());
        let sealed = fs::read(folder.join("bookmarks.dat")).unwrap();
        assert!(!sealed.windows(8).any(|s| s == b"example."));
        assert_eq!(load_books(&folder).unwrap(), plain);
        save_books(&folder, &[]).unwrap();
        assert!(load_books(&folder).unwrap().is_empty());
        fs::remove_file(folder.join("privacy.dat")).unwrap();
        fs::remove_dir(folder).unwrap();
    }
}
