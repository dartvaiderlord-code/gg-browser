//! Saved links use individual files so separate browser windows can add entries independently.
use super::*;
use gg_browser::settings::Shortcut;
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::PathBuf,
};

pub(super) fn profile() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA"))?,
    )
    .join("GG Browser"))
}
pub(super) fn read(folder: &str) -> io::Result<Vec<Shortcut>> {
    let dir = match fs::read_dir(profile()?.join(folder)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut links = Vec::new();
    for entry in dir {
        let path = entry?.path();
        if path.extension().is_some_and(|x| x == "json")
            && let Ok(link) = serde_json::from_slice::<Shortcut>(&fs::read(path)?)
            && url::Url::parse(&link.url)
                .ok()
                .and_then(|u| gg_browser::web_url(u).ok())
                .is_some()
        {
            links.push(link);
        }
    }
    links.sort_by(|a, b| (&a.name, &a.url).cmp(&(&b.name, &b.url)));
    Ok(links)
}
fn path(folder: &str, url: &str) -> io::Result<PathBuf> {
    let mut hash = DefaultHasher::new();
    url.hash(&mut hash);
    Ok(profile()?
        .join(folder)
        .join(format!("{:016x}.json", hash.finish())))
}
pub(super) fn save(folder: &str, link: &Shortcut) -> io::Result<()> {
    let path = path(folder, &link.url)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(link)?)?;
    fs::rename(tmp, path)
}
pub(super) fn remove(folder: &str, url: &str) -> io::Result<()> {
    fs::remove_file(path(folder, url)?)
}

pub(super) unsafe fn choose(frame: HWND, links: &[Shortcut]) -> Option<usize> {
    let menu = CreatePopupMenu();
    for (i, link) in links.iter().enumerate() {
        AppendMenuW(
            menu,
            MF_STRING,
            i + 1,
            wide(&link.name.replace('&', "&&")).as_ptr(),
        );
    }
    let mut r = RECT::default();
    GetWindowRect(frame, &mut r);
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTALIGN,
        r.right - 20,
        r.top + 60,
        0,
        frame,
        null(),
    );
    DestroyMenu(menu);
    (id as usize).checked_sub(1)
}
pub(super) fn restore_enabled() -> bool {
    profile().is_ok_and(|dir| dir.join("restore-web").is_file())
}
pub(super) fn toggle_restore() -> io::Result<()> {
    let dir = profile()?;
    fs::create_dir_all(&dir)?;
    let flag = dir.join("restore-web");
    if flag.exists() {
        fs::remove_file(flag)?;
        let session = dir.join("web-session.json");
        if session.exists() {
            fs::remove_file(session)?;
        }
        Ok(())
    } else {
        fs::write(flag, b"1")
    }
}
