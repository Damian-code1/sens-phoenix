use std::{
    fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, PROPERTYKEY},
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, StructuredStorage::PROPVARIANT},
            Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
            Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RegDeleteTreeW, RegSetKeyValueW},
        },
        UI::Shell::{FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, KF_FLAG_DEFAULT, PropertiesSystem::IPropertyStore, SHGetKnownFolderPath, ShellLink},
    },
    core::{GUID, HSTRING, Interface},
};

use crate::payload;

pub const NAME: &str = "Sen's Phoenix Client";
pub const UNINSTALL_FLAG: &str = "--uninstall";
pub const UPDATE_FLAG: &str = "--update";
const CLOSE_LIMIT_MS: u32 = 15_000;
const FOLDER: &str = r"Programs\Sens Phoenix Client";
const CLIENT: &str = "discord-phoenix.exe";
const UNINSTALLER: &str = "uninstall.exe";
const APP_USER_MODEL_ID: &str = "RoxasYTB.DiscordPhoenix";
const APPS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SensPhoenixClient";
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    Install,
    Uninstall,
    Update { running: Option<u32>, link: Option<String> },
}

impl Task {
    pub fn of(args: impl Iterator<Item = String>) -> Self {
        let args: Vec<String> = args.collect();
        if args.iter().any(|a| a == UNINSTALL_FLAG) {
            return Task::Uninstall;
        }
        match args.iter().position(|a| a == UPDATE_FLAG) {
            Some(at) => Task::Update {
                running: args.get(at + 1).and_then(|p| p.parse().ok()),
                link: args.get(at + 2).filter(|l| l.starts_with("discord://")).cloned(),
            },
            None => Task::Install,
        }
    }
}

pub fn wait_for_exit(pid: u32) {
    // SAFETY: the handle is checked by the call, used only for the wait and closed once.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, CLOSE_LIMIT_MS);
            let _ = CloseHandle(process);
        }
    }
}

#[derive(Debug, Clone)]
pub struct Places {
    pub dir: PathBuf,
    pub desktop: PathBuf,
    pub programs: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Installed {
    pub old_still_running: bool,
}

fn known(id: &GUID) -> io::Result<PathBuf> {
    // SAFETY: the returned string is read before it is released, once, with the allocator the call documents.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = p.to_string().map_err(io::Error::other);
        CoTaskMemFree(Some(p.0 as *const _));
        path.map(PathBuf::from)
    }
}

impl Places {
    pub fn of_user() -> io::Result<Self> {
        Ok(Self { dir: known(&FOLDERID_LocalAppData)?.join(FOLDER), desktop: known(&FOLDERID_Desktop)?, programs: known(&FOLDERID_Programs)? })
    }

    pub fn client(&self) -> PathBuf {
        self.dir.join(CLIENT)
    }

    fn links(&self) -> [PathBuf; 2] {
        [&self.desktop, &self.programs].map(|d| d.join(format!("{NAME}.lnk")))
    }
}

pub fn replace_client(dir: &Path, fresh: &Path) -> io::Result<Installed> {
    let (client, old) = (dir.join(CLIENT), dir.join(format!("{CLIENT}.old")));
    let _ = fs::remove_file(&old);
    if client.exists() {
        fs::rename(&client, &old)?;
    }
    if let Err(e) = fs::rename(fresh, &client) {
        let _ = fs::rename(&old, &client);
        return Err(e);
    }
    Ok(Installed { old_still_running: old.exists() && fs::remove_file(&old).is_err() })
}

fn write_link(path: &Path, client: &Path) -> io::Result<()> {
    // SAFETY: COM is initialised on this thread for the duration of the calls and released after.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let made = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(client.as_os_str()))?;
            if let Some(dir) = client.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
            }
            link.SetDescription(&HSTRING::from(NAME))?;
            link.SetIconLocation(&HSTRING::from(client.as_os_str()), 0)?;
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&PKEY_APP_USER_MODEL_ID, &PROPVARIANT::from(APP_USER_MODEL_ID))?;
            store.Commit()?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(path.as_os_str()), true)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        Ok(made?)
    }
}

fn set_text(name: &str, value: &str) -> io::Result<()> {
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    // SAFETY: the data pointer covers `wide`, terminator included, for the whole call.
    Ok(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(APPS_KEY), &HSTRING::from(name), REG_SZ.0, Some(wide.as_ptr().cast()), (wide.len() * 2) as u32) }.ok()?)
}

fn set_number(name: &str, value: u32) -> io::Result<()> {
    // SAFETY: the data pointer covers the four bytes of `value` for the whole call.
    Ok(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(APPS_KEY), &HSTRING::from(name), REG_DWORD.0, Some((&raw const value).cast()), 4) }.ok()?)
}

fn list_in_apps(p: &Places) -> io::Result<()> {
    let client = p.client();
    let uninstaller = p.dir.join(UNINSTALLER);
    set_text("DisplayName", NAME)?;
    set_text("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
    set_text("Publisher", "Sen")?;
    set_text("DisplayIcon", &client.to_string_lossy())?;
    set_text("InstallLocation", &p.dir.to_string_lossy())?;
    set_text("UninstallString", &format!("\"{}\" {UNINSTALL_FLAG}", uninstaller.display()))?;
    set_number("EstimatedSize", (fs::metadata(&client)?.len() / 1024) as u32)?;
    set_number("NoModify", 1)?;
    set_number("NoRepair", 1)
}

pub fn install(p: &Places, desktop: bool, mut progress: impl FnMut(f32)) -> io::Result<Installed> {
    let me = std::env::current_exe()?;
    fs::create_dir_all(&p.dir)?;
    let fresh = p.dir.join(format!("{CLIENT}.new"));
    if let Err(e) = payload::unpack(&me, &fresh, |v| progress(v * 0.9)) {
        let _ = fs::remove_file(&fresh);
        return Err(e);
    }
    let done = replace_client(&p.dir, &fresh)?;
    payload::copy_without_payload(&me, &p.dir.join(UNINSTALLER))?;
    progress(0.94);
    let [on_desktop, in_start] = p.links();
    write_link(&in_start, &p.client())?;
    if desktop {
        write_link(&on_desktop, &p.client())?;
    }
    progress(0.98);
    list_in_apps(p)?;
    progress(1.);
    Ok(done)
}

pub fn uninstall(p: &Places) -> io::Result<()> {
    for f in [p.client(), p.dir.join(format!("{CLIENT}.old"))].into_iter().chain(p.links()) {
        match fs::remove_file(f) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    // SAFETY: the key path is a valid wide string for the whole call.
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(APPS_KEY)) };
    Ok(())
}

pub fn remove_self_later(p: &Places) {
    let script = format!("ping -n 3 127.0.0.1 >nul & del \"{}\" & rmdir \"{}\"", p.dir.join(UNINSTALLER).display(), p.dir.display());
    let _ = Command::new("cmd").raw_arg(format!("/D /C \"{script}\"")).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW).spawn();
}

pub fn launch(p: &Places, link: Option<&str>) -> io::Result<()> {
    Command::new(p.client()).args(link).current_dir(&p.dir).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("phx-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_client_asks_for_an_update_with_its_process_and_place() {
        let task = |a: &[&str]| Task::of(a.iter().map(|s| s.to_string()));
        assert_eq!(task(&[]), Task::Install);
        assert_eq!(task(&["--uninstall"]), Task::Uninstall);
        assert_eq!(task(&["--update", "42"]), Task::Update { running: Some(42), link: None });
        assert_eq!(task(&["--update", "42", "discord://-/channels/@me/5"]), Task::Update { running: Some(42), link: Some("discord://-/channels/@me/5".into()) });
        assert_eq!(task(&["--update", "42", "calc.exe"]), Task::Update { running: Some(42), link: None });
        wait_for_exit(u32::MAX);
    }

    #[test]
    fn updating_replaces_the_client_and_leaves_nothing_behind() {
        let d = scratch("update");
        fs::write(d.join(CLIENT), "old").unwrap();
        fs::write(d.join("fresh"), "new").unwrap();
        assert!(!replace_client(&d, &d.join("fresh")).unwrap().old_still_running);
        assert_eq!(fs::read_to_string(d.join(CLIENT)).unwrap(), "new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_update_puts_the_old_client_back() {
        let d = scratch("rollback");
        fs::write(d.join(CLIENT), "old").unwrap();
        assert!(replace_client(&d, &d.join("missing")).is_err());
        assert_eq!(fs::read_to_string(d.join(CLIENT)).unwrap(), "old");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn shortcuts_carry_the_name_and_are_real_links() {
        let d = scratch("links");
        let p = Places { dir: d.join("app"), desktop: d.clone(), programs: d.join("start") };
        assert!(p.links().iter().all(|l| l.file_name().unwrap() == "Sen's Phoenix Client.lnk"));
        write_link(&p.links()[0], &std::env::current_exe().unwrap()).unwrap();
        assert_eq!(&fs::read(&p.links()[0]).unwrap()[..4], &[0x4C, 0, 0, 0]);
        let _ = fs::remove_dir_all(&d);
    }
}
