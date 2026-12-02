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

pub fn find_client_log(user: Option<&Path>) -> Option<PathBuf> {
    find_logs(user).into_iter().next()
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
