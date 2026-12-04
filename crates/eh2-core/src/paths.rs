//! Where Client.txt is. Order: user path → default Steam → other Steam libraries
//! (libraryfolders.vdf) → standalone install.
use std::path::{Path, PathBuf};

const GAME_DIR: &str = "Path of Exile 2";
const STEAM: &str = r"C:\Program Files (x86)\Steam";
// UNVERIFIED: standalone default folder. Confirm on a PC with the GGG launcher install.
const STANDALONE: &str = r"C:\Program Files (x86)\Grinding Gear Games\Path of Exile 2";
/// Both exist in PoE 2 (checked 2026/06): Client.txt keeps every session, LatestClient.txt only the last.
pub const LOG_NAMES: [&str; 2] = ["Client.txt", "LatestClient.txt"];

/// Game folders to look in, in order, without duplicates. `user` may be the game folder or the log file.
pub fn game_dirs(user: Option<&Path>) -> Vec<PathBuf> {
    let steam = Path::new(STEAM);
    // a user path that is the log file itself is handled by find_logs
    let mut dirs: Vec<PathBuf> = user.filter(|p| !p.is_file()).map(Path::to_path_buf).into_iter().collect();
    dirs.push(steam.join(r"steamapps\common").join(GAME_DIR));
    if let Ok(vdf) = std::fs::read_to_string(steam.join(r"steamapps\libraryfolders.vdf")) {
        dirs.extend(parse_library_folders(&vdf).into_iter().map(|lib| lib.join(r"steamapps\common").join(GAME_DIR)));
    }
    dirs.push(STANDALONE.into());
    let mut seen = Vec::new();
    dirs.retain(|d| {
        let key = d.to_string_lossy().to_lowercase();
        let new = !seen.contains(&key);
        seen.push(key);
        new
    });
    dirs
}

/// Every existing log, best first. A user path that is itself a file comes first.
pub fn find_logs(user: Option<&Path>) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = user.filter(|p| p.is_file()).map(Path::to_path_buf).into_iter().collect();
    for dir in game_dirs(user) {
        for p in LOG_NAMES.iter().map(|n| dir.join("logs").join(n)) {
            if p.is_file() && !found.contains(&p) {
                found.push(p);
            }
        }
    }
    found
}

/// The user's choice when it holds a log; otherwise the most recently written one, because an old
/// install can leave its logs behind (Steam default folder kept June logs after moving the game to D:).
pub fn find_client_log(user: Option<&Path>) -> Option<PathBuf> {
    if let Some(u) = user {
        let mut own = std::iter::once(u.to_path_buf()).chain(LOG_NAMES.iter().map(|n| u.join("logs").join(n)));
        if let Some(p) = own.find(|p| p.is_file()) {
            return Some(p);
        }
    }
    newest(find_logs(None))
}

/// Latest modification time wins; on a tie the earlier path (Client.txt before LatestClient.txt) stays.
fn newest(logs: Vec<PathBuf>) -> Option<PathBuf> {
    let mtime = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    logs.into_iter().fold(None, |best: Option<PathBuf>, p| match &best {
        Some(b) if mtime(&p) <= mtime(b) => best,
        _ => Some(p),
    })
}

/// The `"path"` values of Steam's libraryfolders.vdf.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| l.trim().strip_prefix("\"path\""))
        .filter_map(|v| v.trim().strip_prefix('"')?.strip_suffix('"').map(|p| PathBuf::from(p.replace(r"\\", r"\"))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_vdf_paths() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t\t\"label\"\t\t\"\"\n\t}\n}";
        assert_eq!(parse_library_folders(vdf), [PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"D:\SteamLibrary")]);
    }

    #[test]
    fn newest_log_wins_and_ties_keep_order() {
        let dir = std::env::temp_dir().join(format!("eh2-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new, twin) = (dir.join("old.txt"), dir.join("new.txt"), dir.join("twin.txt"));
        for p in [&old, &new, &twin] {
            std::fs::write(p, "x").unwrap();
        }
        let t = std::time::SystemTime::now();
        let set = |p: &PathBuf, age: u64| {
            let f = std::fs::File::options().write(true).open(p).unwrap();
            f.set_modified(t - std::time::Duration::from_secs(age)).unwrap();
        };
        set(&old, 3600);
        set(&new, 10);
        set(&twin, 10);
        assert_eq!(newest(vec![old.clone(), new.clone(), twin.clone()]), Some(new.clone()));
        assert_eq!(newest(vec![]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn user_choice_beats_newer_logs() {
        let dir = std::env::temp_dir().join(format!("eh2-user-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let log = dir.join("logs").join("Client.txt");
        std::fs::write(&log, "x").unwrap();
        assert_eq!(find_client_log(Some(&dir)), Some(log.clone()));
        assert_eq!(find_client_log(Some(&log)), Some(log));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn user_dir_first_and_no_duplicates() {
        let dirs = game_dirs(Some(Path::new(r"E:\Games\Path of Exile 2")));
        assert_eq!(dirs[0], PathBuf::from(r"E:\Games\Path of Exile 2"));
        assert_eq!(dirs[1], Path::new(STEAM).join(r"steamapps\common").join(GAME_DIR));
        assert_eq!(dirs.last().unwrap(), Path::new(STANDALONE));
        let mut keys: Vec<_> = dirs.iter().map(|d| d.to_string_lossy().to_lowercase()).collect();
        keys.dedup();
        assert_eq!(keys.len(), dirs.len());
    }
}
