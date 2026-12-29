use crate::i18n::{tf, tr};
use crate::updater::{put_back, version_newer, CURRENT_VERSION};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows::{
    core::{Interface, GUID, HSTRING},
    Win32::{System::Com::*, UI::Shell::*},
};
use windows_registry::{Transaction, CURRENT_USER, LOCAL_MACHINE};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Fourify";
/// Windows opens `fourify://` links, invites to a Jam among them, with what is noted here.
const LINKS: &str = r"Software\Classes\fourify";
/// `spotify:` links, as the listener's own. Windows asks these before those of the computer, where
/// the Spotify app notes itself, and takes from there what is not here.
const SPOTIFY_LINKS: &str = r"Software\Classes\spotify";
/// What Fourify added to `SPOTIFY_LINKS` besides the command: the key itself (1), or the value
/// that makes it a link (2), on a computer without Spotify.
const SPOTIFY_MARK: &str = "Fourify";
/// Whether Setup created the folder. One that was there before stays after an uninstall.
const OWN_FOLDER: &str = "CreatedFolder";
/// Must stay exactly 16 bytes; the release workflow appends the same text.
const TRAILER: &[u8; 16] = b"Fourify.Setup.v1";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn is_setup(file: &mut File) -> io::Result<bool> {
    let mut tail = [0; TRAILER.len()];
    if file.metadata()?.len() < tail.len() as u64 {
        return Ok(false);
    }
    file.seek(SeekFrom::End(-(tail.len() as i64)))?;
    file.read_exact(&mut tail)?;
    Ok(&tail == TRAILER)
}

fn copy_payload(source: &Path, dest: &Path) -> Result<()> {
    let mut input = File::open(source)?;
    let mut size = input.metadata()?.len();
    if is_setup(&mut input)? {
        size -= TRAILER.len() as u64;
    }
    input.rewind()?;
    let mut output = File::create_new(dest)?;
    if io::copy(&mut input.take(size), &mut output)? != size {
        return Err(tr("Incomplete installer. Download Fourify again.").into());
    }
    output.sync_all()?;
    Ok(())
}

/// Turns a downloaded Setup into the program, which is the same file without the trailer. Releases
/// have only Setup, so the updater gets the new program this way.
pub fn strip_trailer(path: &Path) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().read(true).write(true).open(path)?;
    if is_setup(&mut file)? {
        let size = file.metadata()?.len();
        file.set_len(size - TRAILER.len() as u64)?;
        file.sync_all()?;
    }
    Ok(())
}

fn folder(id: &GUID) -> Result<PathBuf> {
    unsafe {
        let ptr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = ptr.to_string();
        CoTaskMemFree(Some(ptr.0.cast()));
        Ok(path?.into())
    }
}

pub fn registered() -> Option<PathBuf> {
    let key = CURRENT_USER.open(KEY).ok()?;
    Some(PathBuf::from(key.get_string("InstallLocation").ok()?).join("Fourify.exe"))
}

// Shell links expand DOS short names. The target itself may already have
// been moved aside during uninstall, so resolve only the directory.
pub(crate) fn same_target(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let (Some(left), Some(right)) = (a.file_name(), b.file_name()) else {
        return false;
    };
    left.eq_ignore_ascii_case(right)
        && a.parent()
            .and_then(|p| p.canonicalize().ok())
            .is_some_and(|p| b.parent().and_then(|d| d.canonicalize().ok()) == Some(p))
}

pub fn installed(exe: &Path) -> bool {
    registered().is_some_and(|target| same_target(&target, exe))
}

pub fn downloads_dir() -> Option<PathBuf> {
    folder(&FOLDERID_Downloads).ok()
}

pub fn pictures_dir() -> Option<PathBuf> {
    folder(&FOLDERID_Pictures).ok()
}

pub fn default_dir() -> PathBuf {
    folder(&FOLDERID_LocalAppData)
        .unwrap_or_else(|_| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()))
        .join(r"Programs\Fourify")
}

pub fn sync_version(exe: &Path) -> bool {
    if !installed(exe) {
        return false;
    }
    // Updates do not run Setup, so the installed copy takes the links when it starts.
    let _ = sync_links(LINKS, exe);
    if let Ok(key) = CURRENT_USER.options().read().write().open(KEY) {
        if key.get_string("DisplayVersion").ok().as_deref() != Some(CURRENT_VERSION) {
            let _ = key.set_string("DisplayVersion", CURRENT_VERSION);
            if let Ok(info) = exe.metadata() {
                let _ = key.set_u32("EstimatedSize", info.len().div_ceil(1024) as u32);
            }
        }
    }
    true
}

/// What Windows runs for a link. The link comes last, and the player takes nothing else from such
/// a start, so a link that breaks out of its quotes cannot pass options.
fn link_command(exe: &Path) -> String {
    format!("\"{}\" --link \"%1\"", exe.display())
}

fn link_target_of(key: &str) -> Option<String> {
    CURRENT_USER.open(format!(r"{key}\shell\open\command")).and_then(|k| k.get_string("")).ok()
}

/// Lets `fourify://` links open `exe`.
fn sync_links(key: &str, exe: &Path) -> Result<()> {
    let command = link_command(exe);
    if link_target_of(key).as_deref() == Some(command.as_str()) {
        return Ok(());
    }
    let links = CURRENT_USER.create(key)?;
    links.set_string("", "URL:Fourify")?;
    links.set_string("URL Protocol", "")?;
    links.create("DefaultIcon")?.set_string("", format!("\"{}\",0", exe.display()))?;
    // Last: until it is there, the next start tries again.
    links.create(r"shell\open\command")?.set_string("", command)?;
    Ok(())
}

/// Takes the links back, unless they open another copy by now.
fn clear_links(key: &str, exe: &Path) {
    if link_target_of(key).is_some_and(|c| c == link_command(exe)) {
        let _ = CURRENT_USER.remove_tree(key);
    }
}

/// Lets `spotify:` links open the installed Fourify, or gives them back to the Spotify app. Only
/// the installed copy does: a build for development would take them for itself.
pub fn spotify_links(on: bool) -> Result<()> {
    let exe = std::env::current_exe()?;
    if cfg!(test) || !installed(&exe) {
        return Ok(());
    }
    if on {
        let machine = LOCAL_MACHINE.open(SPOTIFY_LINKS).and_then(|k| k.get_string("URL Protocol")).is_ok();
        take_spotify_links(SPOTIFY_LINKS, machine, &exe)
    } else {
        give_back_spotify_links(SPOTIFY_LINKS, &exe);
        Ok(())
    }
}

/// Only the command is added where the computer knows `spotify:` links already, from the Spotify
/// app. What was there before, the empty keys some versions of it leave, stays as it was.
fn take_spotify_links(key: &str, machine: bool, exe: &Path) -> Result<()> {
    let command = link_command(exe);
    if link_target_of(key).as_deref() == Some(command.as_str()) {
        return Ok(());
    }
    let fresh = CURRENT_USER.open(key).is_err();
    let links = CURRENT_USER.create(key)?;
    if fresh {
        links.set_u32(SPOTIFY_MARK, 1)?;
    }
    if !machine && links.get_string("URL Protocol").is_err() {
        if !fresh {
            links.set_u32(SPOTIFY_MARK, 2)?;
        }
        links.set_string("URL Protocol", "")?;
    }
    links.create(r"shell\open\command")?.set_string("", command)?;
    Ok(())
}

/// Takes back what [`take_spotify_links`] added, unless the links open something else by now.
fn give_back_spotify_links(key: &str, exe: &Path) {
    if link_target_of(key).is_none_or(|c| c != link_command(exe)) {
        return;
    }
    let Ok(links) = CURRENT_USER.create(key) else { return };
    match links.get_u32(SPOTIFY_MARK) {
        Ok(1) => {
            drop(links);
            let _ = CURRENT_USER.remove_tree(key);
        }
        mark => {
            let _ = links.remove_tree(r"shell\open\command");
            if mark.is_ok() {
                for value in ["URL Protocol", SPOTIFY_MARK] {
                    let _ = links.remove_value(value);
                }
            }
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn apartment() -> Result<Apartment> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    Ok(Apartment)
}

fn link_target(path: &Path) -> Result<PathBuf> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
        let mut buf = [0; 32768];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
        let len = buf.iter().position(|&n| n == 0).unwrap_or(buf.len());
        Ok(String::from_utf16(&buf[..len])?.into())
    }
}

/// Takes the shortcut of a copy that is gone out of the way, and returns it for a failed setup.
fn take_dead_link(path: &Path) -> Result<Option<Vec<u8>>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let target = link_target(path)?;
    if target.exists() || !target.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Fourify.exe")) {
        return Ok(None);
    }
    let link = fs::read(path)?;
    fs::remove_file(path)?;
    Ok(Some(link))
}

fn shortcut(path: &Path, exe: &Path, create: bool) -> Result<bool> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        let name = HSTRING::from(path.as_os_str());
        if path.try_exists()? {
            let ours = same_target(&link_target(path)?, exe);
            if create && !ours {
                return Err(
                    tr("A different Fourify shortcut already exists. Rename it first.").into(),
                );
            }
            if !create && ours {
                fs::remove_file(path)?;
            }
            return Ok(false);
        }
        if create {
            let target = HSTRING::from(exe.as_os_str());
            link.SetPath(&target)?;
            link.SetWorkingDirectory(&HSTRING::from(exe.parent().unwrap().as_os_str()))?;
            link.SetIconLocation(&target, 0)?;
            file.Save(&name, true)?;
        }
        Ok(create)
    }
}

/// Deletes programs that an uninstall could not, because something held them for too long.
fn clear_retired(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let id = name.to_str().and_then(|n| n.strip_suffix(".uninstall"));
        if id.is_some_and(|id| uuid::Uuid::try_parse(id).is_ok()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

struct Locations {
    key: String,
    menu: PathBuf,
    desktop: Option<PathBuf>,
}

impl Locations {
    fn user(desktop: bool) -> Result<Self> {
        Ok(Self {
            key: KEY.into(),
            menu: folder(&FOLDERID_Programs)?.join("Fourify.lnk"),
            desktop: desktop
                .then(|| folder(&FOLDERID_Desktop))
                .transpose()?
                .map(|p| p.join("Fourify.lnk")),
        })
    }

    fn install(&self, source: &Path, dir: &Path) -> Result<()> {
        let _apt = apartment()?;
        let exe = dir.join("Fourify.exe");
        let txn = Transaction::new()?;
        let key = CURRENT_USER
            .options()
            .read()
            .write()
            .create()
            .transaction(&txn)
            .open(&self.key)?;
        let registered = key.get_string("InstallLocation").ok();
        // Its drive or folder is gone: nothing there can be replaced or uninstalled.
        let lost = registered.as_ref().is_some_and(|old| Path::new(old) != dir && !Path::new(old).is_dir());
        let previous = registered.filter(|_| !lost);
        if let Some(old) = &previous {
            if Path::new(old) != dir {
                return Err(tr("Uninstall the existing copy before changing folders.").into());
            }
            if key
                .get_string("DisplayVersion")
                .is_ok_and(|v| version_newer(&v, CURRENT_VERSION))
            {
                return Err(tr("A newer version is installed. Download the latest Setup.").into());
            }
        }
        let fresh = !dir.try_exists()?;
        clear_retired(dir);
        if !fresh && previous.is_none() && fs::read_dir(dir)?.next().is_some() {
            return Err(tr("Choose an empty folder or create a new one.").into());
        }
        super::drives::check_space(dir, source.metadata()?.len())?;
        fs::create_dir_all(dir)?;
        let stage = dir.join(format!("{}.tmp", uuid::Uuid::new_v4()));
        let backup = dir.join(format!("Fourify.exe.{}.previous", uuid::Uuid::new_v4()));
        let mut saved = false;
        let mut placed = false;
        let mut created = Vec::new();
        let mut result = (|| -> Result<()> {
            copy_payload(source, &stage)?;
            if previous.is_some() && exe.try_exists()? {
                crate::instance::close_running(Some(&exe))
                    .map_err(|error| io::Error::other(error))?;
                fs::rename(&exe, &backup)?;
                saved = true;
            }
            fs::rename(&stage, &exe)?;
            placed = true;
            for link in std::iter::once(&self.menu).chain(self.desktop.iter()) {
                if let Some(old) = if lost { take_dead_link(link)? } else { None } {
                    created.push((link, Some(old)));
                    shortcut(link, &exe, true)?;
                } else if shortcut(link, &exe, true)? {
                    created.push((link, None));
                }
            }
            key.set_string("DisplayName", "Fourify")?;
            key.set_string("Publisher", "403 Developer Team")?;
            key.set_string("DisplayVersion", CURRENT_VERSION)?;
            key.set_string("InstallLocation", dir.to_string_lossy())?;
            key.set_string("DisplayIcon", format!("\"{}\",0", exe.display()))?;
            key.set_string(
                "UninstallString",
                format!("\"{}\" --uninstall", exe.display()),
            )?;
            key.set_u32("EstimatedSize", exe.metadata()?.len().div_ceil(1024) as u32)?;
            key.set_u32("NoModify", 1)?;
            key.set_u32("NoRepair", 1)?;
            key.set_u32("DesktopShortcut", self.desktop.is_some() as u32)?;
            if previous.is_none() {
                key.set_u32(OWN_FOLDER, fresh as u32)?;
            }
            drop(key);
            txn.commit()?;
            Ok(())
        })();
        if let Err(e) = &result {
            let error = e.to_string();
            for (link, old) in created {
                let _ = match old {
                    Some(old) => fs::write(link, old),
                    None => fs::remove_file(link),
                };
            }
            let _ = fs::remove_file(stage);
            if placed {
                let _ = fs::remove_file(&exe);
            }
            if saved {
                if let Err(lost) = put_back(&backup, &exe) {
                    result = Err(format!("{error}. {lost}").into())
                }
            }
            if fresh {
                let _ = fs::remove_dir(dir);
            }
        } else if saved {
            let _ = fs::remove_file(backup);
        }
        result
    }
}

pub fn desktop_selected() -> bool {
    CURRENT_USER
        .open(KEY)
        .and_then(|k| k.get_u32("DesktopShortcut"))
        .unwrap_or(1)
        != 0
}

pub fn install(dir: &Path, desktop: bool) -> std::result::Result<(), String> {
    if !dir.is_absolute() || dir.file_name().is_none() || dir.to_string_lossy().contains('"') {
        return Err(tr("Enter a full folder path, including the drive.").into());
    }
    let result = (|| -> Result<()> {
        let source = std::env::current_exe()?;
        let dir = std::path::absolute(dir)?;
        let old_link = !desktop && desktop_selected() && registered().is_some();
        Locations::user(desktop)?.install(&source, &dir)?;
        crate::instance::close_running(None).map_err(|error| {
            tf(
                "Fourify is installed. Close the open app and start Fourify again. {error}",
                &[("error", &error.to_string())],
            )
        })?;
        if old_link {
            if let (Ok(_apt), Ok(folder)) = (apartment(), folder(&FOLDERID_Desktop)) {
                let _ = shortcut(&folder.join("Fourify.lnk"), &dir.join("Fourify.exe"), false);
            }
        }
        Ok(())
    })();
    result.map_err(|e| {
        if e.downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
        {
            tr("Access denied. Choose a writable folder in your profile.").into()
        } else {
            e.to_string()
        }
    })
}

pub fn uninstall() -> std::result::Result<(), String> {
    remove_installed().map_err(|e| e.to_string())
}

fn remove_installed() -> Result<()> {
    let _apt = apartment()?;
    let exe = std::env::current_exe()?;
    if !installed(&exe) {
        return Err(tr("This copy is not the installed version.").into());
    }
    // Setup may have failed to remove a shortcut on the desktop that is no longer wanted, so look
    // there in any case. Only one that starts this copy is removed.
    let locations = Locations::user(true).or_else(|_| Locations::user(false))?;
    // Copies installed before this was noted keep the old behavior.
    let own_folder = CURRENT_USER.open(KEY).and_then(|k| k.get_u32(OWN_FOLDER)).unwrap_or(1) != 0;
    let helper = folder(&FOLDERID_System)?.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let retired = exe.with_file_name(format!("{}.uninstall", uuid::Uuid::new_v4()));
    // An open player would keep the file for as long as it runs.
    crate::instance::close_running(Some(&exe)).map_err(io::Error::other)?;
    fs::rename(&exe, &retired)?;
    // The running image stays locked until this window exits. Pass paths as
    // data, and remove only our renamed image and the directory Setup made, if it is empty now.
    let cleanup = Command::new(helper)
        .args(["-NoProfile", "-NonInteractive", "-Command", r#"
            Wait-Process -Id $env:RUSTIFY_PARENT -ErrorAction SilentlyContinue
            for ($i=0; $i -lt 200; $i++) {
                try { [IO.File]::Delete($env:RUSTIFY_RETIRED); break } catch { Start-Sleep -Milliseconds ([Math]::Min(200 + 50 * $i, 3000)) }
            }
            if ($env:RUSTIFY_OWN_FOLDER -eq '1') {
                try { [IO.Directory]::Delete([IO.Path]::GetDirectoryName($env:RUSTIFY_RETIRED), $false) } catch {}
            }
        "#])
        .env("RUSTIFY_PARENT", std::process::id().to_string())
        .env("RUSTIFY_RETIRED", &retired)
        .env("RUSTIFY_OWN_FOLDER", if own_folder { "1" } else { "0" })
        .current_dir(std::env::temp_dir())
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn();
    if let Err(e) = cleanup {
        fs::rename(retired, exe)?;
        return Err(e.into());
    }
    if let Err(e) = CURRENT_USER.remove_tree(KEY) {
        fs::rename(retired, exe)?;
        return Err(e.into());
    }
    // Only now, as nothing is taken back any more. Windows passes over an entry without a program.
    let _ = crate::autostart::clear_for(&exe);
    clear_links(LINKS, &exe);
    give_back_spotify_links(SPOTIFY_LINKS, &exe);
    for path in std::iter::once(&locations.menu).chain(locations.desktop.iter()) {
        let _ = shortcut(path, &exe, false);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_is_setup_without_its_trailer() -> Result<()> {
        let path = std::env::temp_dir().join(format!("Fourify update {}.exe", uuid::Uuid::new_v4()));
        let program = b"MZ the program";
        fs::write(&path, [program.as_slice(), TRAILER].concat())?;
        let result = (|| -> Result<()> {
            strip_trailer(&path)?;
            assert_eq!(fs::read(&path)?, program);
            // Once is enough; the program itself stays as it is.
            strip_trailer(&path)?;
            assert_eq!(fs::read(&path)?, program);
            Ok(())
        })();
        let _ = fs::remove_file(&path);
        result
    }

    #[test]
    fn links_open_the_installed_copy_until_it_is_removed() -> Result<()> {
        // Not under Classes: Windows must not take it for a real link.
        let key = format!(r"Software\RustifyTest-{}\fourify", uuid::Uuid::new_v4());
        let exe = Path::new(r"C:\Users\a\AppData\Local\Programs\Fourify\Fourify.exe");
        let other = Path::new(r"D:\Fourify\Fourify.exe");
        let result = (|| -> Result<()> {
            sync_links(&key, exe)?;
            let links = CURRENT_USER.open(&key)?;
            assert_eq!(links.get_string("")?, "URL:Fourify");
            assert_eq!(links.get_string("URL Protocol")?, "");
            assert_eq!(
                link_target_of(&key).as_deref(),
                Some(r#""C:\Users\a\AppData\Local\Programs\Fourify\Fourify.exe" --link "%1""#)
            );
            drop(links);
            sync_links(&key, exe)?;
            clear_links(&key, other);
            assert!(CURRENT_USER.open(&key).is_ok(), "they open another copy");
            sync_links(&key, other)?;
            assert_eq!(link_target_of(&key), Some(link_command(other)));
            clear_links(&key, other);
            assert!(CURRENT_USER.open(&key).is_err());
            Ok(())
        })();
        let _ = CURRENT_USER.remove_tree(key.trim_end_matches(r"\fourify"));
        result
    }

    #[test]
    fn spotify_links_open_fourify_and_go_back_as_they_were() -> Result<()> {
        // Not under Classes: Windows must not take it for a real link.
        let root = format!(r"Software\RustifyTest-{}", uuid::Uuid::new_v4());
        let key = format!(r"{root}\spotify");
        let exe = Path::new(r"C:\Users\a\AppData\Local\Programs\Fourify\Fourify.exe");
        let other = Path::new(r"D:\Fourify\Fourify.exe");
        let result = (|| -> Result<()> {
            // As on a computer with Spotify, whose app left empty keys among the listener's own.
            CURRENT_USER.create(format!(r"{key}\shell\open"))?;
            take_spotify_links(&key, true, exe)?;
            take_spotify_links(&key, true, exe)?;
            assert_eq!(link_target_of(&key), Some(link_command(exe)));
            let links = CURRENT_USER.open(&key)?;
            assert!(links.get_string("URL Protocol").is_err(), "the computer has that");
            assert!(links.get_u32(SPOTIFY_MARK).is_err());
            give_back_spotify_links(&key, other);
            assert_eq!(link_target_of(&key), Some(link_command(exe)), "another copy has no say");
            give_back_spotify_links(&key, exe);
            assert_eq!(link_target_of(&key), None);
            assert!(CURRENT_USER.open(format!(r"{key}\shell\open")).is_ok(), "the empty keys stay");
            // Without Spotify, the empty key is made a link and taken back to what it was.
            take_spotify_links(&key, false, exe)?;
            assert_eq!(CURRENT_USER.open(&key)?.get_string("URL Protocol")?, "");
            give_back_spotify_links(&key, exe);
            let links = CURRENT_USER.open(&key)?;
            assert!(links.get_string("URL Protocol").is_err() && links.get_u32(SPOTIFY_MARK).is_err());
            drop(links);
            CURRENT_USER.remove_tree(&key)?;
            // Without any key, the key is Fourify's and goes as a whole.
            take_spotify_links(&key, false, exe)?;
            assert_eq!(CURRENT_USER.open(&key)?.get_u32(SPOTIFY_MARK)?, 1);
            give_back_spotify_links(&key, exe);
            assert!(CURRENT_USER.open(&key).is_err());
            // Links the Spotify app took back by now stay its own.
            CURRENT_USER.create(format!(r"{key}\shell\open\command"))?.set_string("", r#""Spotify.exe" --protocol-uri="%1""#)?;
            give_back_spotify_links(&key, exe);
            assert_eq!(link_target_of(&key).as_deref(), Some(r#""Spotify.exe" --protocol-uri="%1""#));
            Ok(())
        })();
        let _ = CURRENT_USER.remove_tree(&root);
        result
    }

    #[test]
    fn setup_repairs_and_rolls_back_without_overwriting_other_files() -> Result<()> {
        let id = uuid::Uuid::new_v4();
        let tmp = std::env::temp_dir().join(format!("Fourify test {id}"));
        let dir = tmp.join("Музыка & Fourify");
        let exe = dir.join("Fourify.exe");
        fs::create_dir_all(&dir)?;
        let setup = tmp.join("Renamed.exe");
        let payload = b"Portable test file, no trailer";
        fs::write(&setup, [payload.as_slice(), TRAILER].concat())?;
        let mut locations = Locations {
            key: format!(r"Software\RustifyTest-{id}"),
            menu: tmp.join("Start.lnk"),
            desktop: None,
        };
        let desktop = tmp.join("Desktop.lnk");
        let result = (|| -> Result<()> {
            fs::write(&exe, "unrelated")?;
            assert!(locations.install(&setup, &dir).is_err());
            assert_eq!(fs::read(&exe)?, b"unrelated");
            fs::remove_file(&exe)?;
            let retired = dir.join(format!("{}.uninstall", uuid::Uuid::new_v4()));
            fs::write(&retired, "left by an uninstall")?;
            locations.install(&setup, &dir)?;
            assert!(!retired.exists());
            assert_eq!(fs::read(&exe)?, payload);
            assert!(locations.menu.is_file() && !desktop.exists());
            let key = CURRENT_USER.open(&locations.key)?;
            assert_eq!(key.get_string("DisplayVersion")?, CURRENT_VERSION);
            assert_eq!(key.get_u32(OWN_FOLDER)?, 0, "the folder was there before");
            assert_eq!(
                key.get_string("UninstallString")?,
                format!("\"{}\" --uninstall", exe.display())
            );
            drop(key);
            locations.desktop = Some(desktop.clone());
            fs::write(&desktop, "foreign shortcut")?;
            fs::write(&exe, "old version")?;
            assert!(locations.install(&setup, &dir).is_err());
            assert_eq!(fs::read(&desktop)?, b"foreign shortcut");
            assert_eq!(fs::read(&exe)?, b"old version");
            fs::remove_file(&desktop)?;
            fs::write(&setup, payload)?;
            locations.install(&setup, &dir)?;
            assert_eq!(fs::read(&exe)?, payload);
            assert_eq!(CURRENT_USER.open(&locations.key)?.get_u32(OWN_FOLDER)?, 0, "a repair does not claim it");
            assert!(desktop.is_file());
            {
                let _apt = apartment()?;
                shortcut(&desktop, &setup, false)?;
                assert!(desktop.exists());
            }

            // Another folder is refused, until the drive with the old copy is gone.
            let moved = tmp.join("Moved");
            assert!(locations.install(&setup, &moved).is_err());
            assert!(!moved.exists());
            fs::rename(&dir, tmp.join("Unplugged"))?;
            let before = fs::read(&locations.menu)?;
            fs::write(&desktop, "foreign shortcut")?;
            assert!(locations.install(&setup, &moved).is_err());
            assert_eq!(fs::read(&locations.menu)?, before, "a failed setup changes nothing");
            assert_eq!(fs::read(&desktop)?, b"foreign shortcut");
            fs::remove_file(&desktop)?;
            locations.install(&setup, &moved)?;
            let exe = moved.join("Fourify.exe");
            assert_eq!(fs::read(&exe)?, payload);
            assert_eq!(CURRENT_USER.open(&locations.key)?.get_u32(OWN_FOLDER)?, 1);
            assert_eq!(fs::read(tmp.join("Unplugged").join("Fourify.exe"))?, payload, "the old copy is left alone");
            let _apt = apartment()?;
            assert!(same_target(&link_target(&locations.menu)?, &exe));
            shortcut(&desktop, &exe, false)?;
            shortcut(&locations.menu, &exe, false)?;
            assert!(!desktop.exists() && !locations.menu.exists());
            Ok(())
        })();
        let _ = CURRENT_USER.remove_tree(&locations.key);
        fs::remove_dir_all(tmp)?;
        result
    }
}
